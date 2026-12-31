import { spawnSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";

const example = import.meta.dirname;
const root = resolve(example, "../..");
const algorithms = join(example, "src/app/algorithms.zeo");
const laws = join(example, "laws.toml");
const proofs = join(example, "proofs");
const controls = join(example, "controls");
const naive = join(controls, "naive.zeo");
const naiveLaw = join(controls, "naive.toml");

function mutate(source: string, destination: string, old: string, replacement: string) {
    const parts = readFileSync(source, "utf8").replaceAll("\r\n", "\n").split(old);
    if (parts.length !== 2) throw Error(`Expected exactly one ${JSON.stringify(old)} in ${source}`);
    writeFileSync(destination, parts.join(replacement));
    return destination;
}

function withControlProof(scratch: string, name: string) {
    const destination = join(scratch, "proofs");
    cpSync(proofs, destination, { recursive: true });
    copyFileSync(join(controls, name), join(destination, name));
    return destination;
}

type Refutation = { file: string; proposition: string };

function check(zeo: string, scratch: string, source: string, laws: string, proofs: string, rejected?: Refutation) {
    const out = join(scratch, "check");
    const args = ["verify", "check", source, "--laws", laws, "--proofs", proofs, "-o", out];
    const run = spawnSync(zeo, args, {
        cwd: root, encoding: "utf8", timeout: 180_000, maxBuffer: 64 * 1024 * 1024,
    });
    const log = join(scratch, "check.log");
    writeFileSync(log, `${JSON.stringify([zeo, ...args])}\nexit ${run.status}\nstdout:\n${run.stdout ?? ""}\nstderr:\n${run.stderr ?? ""}`);
    if (run.error) throw Error(`${run.error.message}. See ${log}`);
    const [expectedExit, expectedState] = rejected ? [1, "failed"] : [0, "verified"];
    const reportPath = join(out, "report.json");
    const report = existsSync(reportPath) ? JSON.parse(readFileSync(reportPath, "utf8")) : {};
    if (run.status !== expectedExit || report.state !== expectedState) {
        throw Error(`${basename(scratch)}: expected exit ${expectedExit} and report ${expectedState}. See ${log}`);
    }
    if (rejected) {
        const diagnostics = report.failure?.diagnostics ?? [];
        const proofFile = RegExp.escape(rejected.file);
        const proposition = RegExp.escape(rejected.proposition);
        const expected = new RegExp(
            String.raw`^Lean Proofs\.lean failed(?: \(exit (?:code|status): 1\))?\s+` +
            String.raw`Proofs\.lean:\d+:\d+: error: ${proofFile}: Type mismatch\s+refutation\s+has type\s+` +
            String.raw`¬\s*${proposition}\s+but is expected to have type\s+${proposition}\s*(?![\s\S])`,
        );
        if (diagnostics.length !== 1 || !expected.test(diagnostics[0].message)) {
            throw Error(`${basename(scratch)}: expected one Lean error with a checked refutation of ${rejected.proposition}. See ${log}`);
        }
    }
    console.log(`${basename(scratch)}: ${expectedState}`);
}

function main() {
    const { values } = parseArgs({ options: {
        zeo: { type: "string", default: "zeo" },
        "output-dir": { type: "string", default: join(root, "target") },
        help: { type: "boolean", short: "h" },
    } });
    for (const option of ["zeo", "output-dir"] as const) {
        if (values[option] === "") throw Error(`Expected a nonempty value for --${option}`);
    }
    if (values.help) {
        console.log("Usage: node examples/verified-integers/check.ts [--zeo ZEO] [--output-dir PATH]");
        return;
    }
    const parent = resolve(values["output-dir"]);
    mkdirSync(parent, { recursive: true });
    const evidence = mkdtempSync(join(parent, "verified-integers-"));
    console.log(`Evidence directory ${evidence}`);
    const scratch = (name: string) => {
        const path = join(evidence, name);
        mkdirSync(path);
        return path;
    };

    check(values.zeo, scratch("total-integers"), algorithms, laws, proofs);
    check(values.zeo, scratch("conditional-naive"), naive, naiveLaw, proofs);

    const overflow = scratch("total-naive");
    const totalLaw = mutate(naiveLaw, join(overflow, "laws.toml"), 'mode = "conditional"', 'mode = "total"');
    check(values.zeo, overflow, naive, totalLaw, withControlProof(overflow, "law-naive.lean"),
        { file: "law-naive.lean", proposition: "ZeoLaws.law_naive.property" });

    const wrong = scratch("wrong-clamp");
    const wrongSource = mutate(algorithms, join(wrong, basename(algorithms)), "if value > upper", "if value > lower");
    check(values.zeo, wrong, wrongSource, laws, withControlProof(wrong, "law-clamp.lean"),
        { file: "law-clamp.lean", proposition: "ZeoLaws.law_clamp.property" });

    const vacuous = scratch("vacuous-average");
    const vacuousLaw = mutate(laws, join(vacuous, "laws.toml"), 'requires = "True"', 'requires = "False"');
    check(values.zeo, vacuous, algorithms, vacuousLaw, withControlProof(vacuous, "law-average.witness.lean"),
        { file: "law-average.witness.lean", proposition: "ZeoLaws.law_average.hasInput" });
}

try {
    main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
