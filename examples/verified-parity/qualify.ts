import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
    accessSync, constants, copyFileSync, cpSync, existsSync, mkdirSync, readFileSync,
    readdirSync, realpathSync, statSync, writeFileSync,
} from "node:fs";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";

const example = import.meta.dirname;
const encoder = "src/encode/flag.zeo";
const roundtrip = "src/laws/roundtrip/check.zeo";
const laws = [
    "encode/flag.zeo#inline_bit_is_binary",
    "encode/flag_law.zeo#paired_true_bit",
    "laws.roundtrip/check.zeo#flag_round_trip",
    "laws.wire/check.zeo#flag_wire_codes",
];
const cases = [
    "public flag round trip",
    "returning array takes the true branch",
    "returning array takes the false branch",
];
const checkedApp = ["--target", "app", "--runtime-checks", "on"];
const windows = process.platform === "win32";
type Mode = "laws" | "contracts";
type Selector = { source: string; declaration: string };
type Manifest = {
    configuration: { runtime_checks: boolean };
    laws: { selector: Selector; id: string; theorem: string; witness_theorem: string }[];
    contract_mode: string;
    contracts: { selector: Selector; callee?: Selector; kind: string; theorem: string; proof: string }[];
    translation_validation: { covered: { theorem: string }[]; uncovered: unknown[] };
};
type Report = {
    state: string;
    manifest_sha256: string;
    lean: { version: string };
    dependencies: { lean_commit: string };
    theorem_axioms?: Record<string, unknown>;
    translation_theorem_axioms: Record<string, unknown>;
    used_axioms: unknown;
    failure: { diagnostics: { message: string; primary?: { path: string; line: number; column: number } }[] };
};

function require(condition: unknown, message: string): asserts condition {
    if (!condition) throw Error(message);
}

function sameEntries(actual: string[], expected: string[]) {
    if (actual.length !== expected.length) return false;
    const sorted = [...expected].sort();
    return [...actual].sort().every((value, i) => value === sorted[i]);
}

function load<T>(path: string): T {
    return JSON.parse(readFileSync(path, "utf8"));
}

function replace(path: string, old: string, replacement: string) {
    // Latin-1 preserves the bytes of either checkout format.
    const parts = readFileSync(path, "latin1").split(old);
    require(parts.length === 2, `Expected one edit of ${JSON.stringify(old)} in ${path}`);
    writeFileSync(path, parts.join(replacement), "latin1");
}

function selector(item: Selector) {
    return item.source.split(":").at(-1) + "#" + item.declaration;
}

function inspectExport(manifest: Manifest, mode: Mode) {
    require(manifest.configuration.runtime_checks, "Expected checked semantics");
    const terms = new Map<string, [source: string, destination: string]>();
    if (mode === "laws") {
        require(sameEntries(manifest.laws.map(law => selector(law.selector)), laws),
            "Expected each inline, paired and cross-module law exactly once");
        require(new Set(manifest.laws.map(law => law.id)).size === laws.length, "Duplicate law proof IDs");
        for (const law of manifest.laws) {
            terms.set(law.theorem, [law.selector.declaration + ".lean", `law-${law.id}.lean`]);
            terms.set(law.witness_theorem, [law.selector.declaration + ".witness.lean", `law-${law.id}.witness.lean`]);
        }
        return terms;
    }

    require(manifest.contract_mode === "total" && !manifest.laws.length, "Expected a separate total contract run");
    require(sameEntries(manifest.contracts.map(entry => entry.kind + "#" + selector(entry.selector)), [
        "requires_witness#encode/flag.zeo#next_code",
        "total_correctness#encode/flag.zeo#next_code",
        "caller_precondition#encode/flag.zeo#flag",
    ]), "Expected one requirement witness, total guarantee and call obligation");
    const callee = manifest.contracts.find(entry => entry.kind === "caller_precondition")?.callee;
    require(callee && selector(callee) === "encode/flag.zeo#next_code", "Caller obligation must target next_code");
    for (const entry of manifest.contracts) {
        terms.set(entry.theorem, [`${entry.selector.declaration}.${entry.kind}.lean`, entry.proof]);
    }
    return terms;
}

function checkFailure(report: Report, packageDir: string, file: string, token: string, message: string) {
    const source = readFileSync(join(packageDir, file), "utf8").replaceAll("\r\n", "\n");
    const offset = source.indexOf(token);
    require(offset >= 0, `Missing diagnostic token ${token} in ${file}`);
    const lines = source.slice(0, offset).split("\n");
    const line = lines.length;
    const column = Array.from(lines[line - 1]).length + 1;
    const diagnostics = report.failure.diagnostics.filter(diagnostic => diagnostic.primary);
    require(diagnostics.length === 1, `Expected one source diagnostic, got ${JSON.stringify(diagnostics)}`);
    const diagnostic = diagnostics[0];
    const span = diagnostic.primary!;
    const logical = dirname(file).split("/").slice(1).join(".") + "/" + basename(file);
    require(diagnostic.message.startsWith(message)
        && span.path.startsWith("verified-parity@editable:")
        && span.path.split(":").at(-1) === logical
        && span.line === line && span.column === column,
    `Expected ${JSON.stringify(message)} at ${file}:${line}:${column}, got ${JSON.stringify(diagnostic)}`);
    require(report.used_axioms === null && !Object.keys(report.theorem_axioms ?? {}).length,
        "Failed check published a proof audit");
    console.log(`${file}:${line}:${column} rejected as expected`);
    return diagnostic.message;
}

function leanOnPath(path: string) {
    const extensions = windows ? (process.env.PATHEXT ?? ".COM;.EXE;.BAT;.CMD").split(";") : [""];
    return path.split(delimiter).filter(Boolean).some(directory => extensions.some(extension => {
        const candidate = join(directory.replace(/^"(.*)"$/, "$1"), "lean" + extension);
        try {
            accessSync(candidate, constants.X_OK);
            return statSync(candidate).isFile();
        } catch {
            return false;
        }
    }));
}

function qualify(zeo: string, out: string, leanBin: string | undefined, crlf: boolean) {
    const env = { ...process.env };
    const pathKey = Object.keys(env).find(key => key.toUpperCase() === "PATH") ?? "PATH";
    require(!leanOnPath(env[pathKey] ?? ""), "Start with Lean off PATH and pass its pinned bin directory via --lean-bin");
    require(!existsSync(out), `Evidence directory already exists: ${out}`);
    mkdirSync(dirname(out), { recursive: true });
    mkdirSync(out);
    console.log(`Evidence in ${out}`);

    function run(label: string, packageDir: string, args: string[], expected = 0, executable = zeo) {
        const command = [executable, ...args];
        const result = spawnSync(executable, args, {
            cwd: packageDir, env, encoding: "utf8", timeout: 600_000, maxBuffer: 16 * 1024 * 1024,
        });
        const log = join(out, label + ".json");
        writeFileSync(log, JSON.stringify({
            command, cwd: packageDir, exit_code: result.status, stdout: result.stdout, stderr: result.stderr,
        }, null, 2));
        if (result.error) throw Error(`${result.error.message}. See ${log}`);
        require(result.status === expected, `${label}: expected exit ${expected}, got ${result.status}. See ${log}`);
        return result.stdout;
    }

    function verify(packageDir: string, label: string, mode: Mode, action: "export" | "check", expected = 0, ...args: string[]) {
        const evidence = join(out, label);
        const options = mode === "contracts" ? ["--contracts", "--total"] : [];
        const proofs = action === "check" ? ["--proofs", "proofs"] : [];
        const output = run(label, packageDir, ["verify", action, "package.toml", ...options, ...proofs, ...args, "-o", evidence], expected);
        const manifest = join(evidence, "manifest.json");
        const report = load<Report>(join(evidence, "report.json"));
        const state = expected ? "failed" : action === "check" ? "verified" : "exported";
        require(report.state === state, `${label}: expected ${state} report`);
        if (expected) {
            require(!output.includes("verified:"), `${label}: failed check announced success`);
            return report;
        }
        require(report.manifest_sha256 === createHash("sha256").update(readFileSync(manifest)).digest("hex"),
            `${label}: report does not match its manifest`);
        const inputs = load<Manifest>(manifest);
        const terms = inspectExport(inputs, mode);
        if (action === "export") {
            for (const [source, destination] of terms.values()) {
                const text = readFileSync(join(example, "proofs", source), "utf8").replaceAll("\r\n", "\n");
                writeFileSync(join(packageDir, "proofs", destination), crlf ? text.replaceAll("\n", "\r\n") : text);
            }
        } else {
            require(report.lean.version.startsWith("Lean (version 4.24.0, ")
                && report.dependencies.lean_commit === "797c613eb9b6d4ec95db23e3e00af9ac6657f24b",
            `${label}: expected the pinned Lean installation`);
            const { covered, uncovered } = inputs.translation_validation;
            require(terms.size === (mode === "laws" ? 8 : 3)
                && sameEntries(Object.keys(report.theorem_axioms ?? {}), [...terms.keys()]),
            `${label}: incomplete proof audit`);
            require(covered.length === (mode === "laws" ? 10 : 3) && !uncovered.length
                && sameEntries(Object.keys(report.translation_theorem_axioms), covered.map(row => row.theorem)),
            `${label}: incomplete translation audit`);
            console.log(`${label}: ${terms.size} audited proof theorems, ${covered.length} certified translations`);
        }
        return report;
    }

    const packageDir = join(out, "package");
    cpSync(join(example, "src"), join(packageDir, "src"), { recursive: true });
    mkdirSync(join(packageDir, "proofs"));
    copyFileSync(join(example, "package.toml"), join(packageDir, "package.toml"));
    if (crlf) {
        for (const entry of readdirSync(packageDir, { recursive: true, withFileTypes: true })) {
            if (!entry.isFile()) continue;
            const path = join(entry.parentPath, entry.name);
            const bytes = readFileSync(path, "latin1").replaceAll("\r\n", "\n").replaceAll("\n", "\r\n");
            writeFileSync(path, bytes, "latin1");
        }
    }

    run("format", packageDir, ["fmt", "package.toml", "--check"]);
    const { targets } = JSON.parse(run("graph", packageDir, ["check", "package.toml", "--target", "app", "--emit-graph=json"]));
    require(targets.length === 1 && sameEntries(
        targets[0].modules.map((module: { path: string; files: string[] }) => [module.path, ...module.files].join("#")),
        ["app#src/app/main.zeo", "decode#src/decode/flag.zeo", "encode#" + encoder],
    ), "Unexpected source or dependency in the production target");

    const exe = join(out, windows ? "app.exe" : "app");
    run("build", packageDir, ["build", "package.toml", "-o", exe, ...checkedApp]);
    run("execute", packageDir, [], 0, exe);
    const tests = run("test", packageDir, ["test", "package.toml", "--target", "app"]).split(/\r?\n/);
    require(tests.includes("3 passed; 0 failed") && cases.every(name =>
        tests.filter(line => line.startsWith("PASS ") && line.includes(name)).length === 1),
    "Expected all three native tests to pass exactly once");

    const stripped = join(out, "production-only");
    cpSync(join(packageDir, "src"), join(stripped, "src"), {
        recursive: true,
        filter: path => !basename(path).endsWith("_law.zeo") && !["laws", "wire_spec"].includes(basename(path)),
    });
    const manifest = readFileSync(join(packageDir, "package.toml"), "latin1");
    writeFileSync(join(stripped, "package.toml"), manifest.split("[law-targets.roundtrip]")[0], "latin1");
    const encoderPath = join(stripped, encoder);
    replace(encoderPath, " requires(value <= 1) ensures(result == value + 1)", "");
    writeFileSync(encoderPath, readFileSync(encoderPath, "latin1").split("law inline_bit_is_binary")[0], "latin1");
    const emittedDir = join(out, "emitted");
    const baselineDir = join(out, "stripped");
    run("emitted", packageDir, ["emit-c", "package.toml", "-o", emittedDir, ...checkedApp]);
    run("stripped", stripped, ["emit-c", "package.toml", "-o", baselineDir, ...checkedApp]);
    const emitted = readdirSync(emittedDir);
    require(emitted.length === 3 && sameEntries(emitted, readdirSync(baselineDir)) && emitted.every(file => {
        const unit = readFileSync(join(emittedDir, file));
        return unit.includes("#define ZEO_CHECKED 1") && unit.equals(readFileSync(join(baselineDir, file)));
    }), "Expected three identical checked C units with and without proof sources");
    console.log("Without Lean: build and execution passed, 3 tests passed, 3 C units identical");
    verify(packageDir, "export-laws", "laws", "export");
    verify(packageDir, "export-contracts", "contracts", "export");
    if (!leanBin) return;

    env[pathKey] = leanBin + delimiter + (env[pathKey] ?? "");
    delete env.ZEO_VERIFY_TIMEOUT_MS;
    verify(packageDir, "checked-laws", "laws", "check");
    verify(packageDir, "checked-contracts", "contracts", "check");

    const falseLaw = join(out, "false-law-input");
    const unmet = join(out, "unmet-precondition-input");
    for (const control of [falseLaw, unmet]) {
        cpSync(packageDir, control, {
            recursive: true, filter: path => !["build", ".zeo-cache"].includes(basename(path)),
        });
    }
    replace(join(falseLaw, roundtrip), "== value", "!= value");
    const failedLaw = verify(falseLaw, "false-law", "laws", "check", 1, "--target", "roundtrip");
    checkFailure(failedLaw, falseLaw, roundtrip, "ensures(", 'law "flag_round_trip": unresolved law property');
    replace(join(unmet, encoder), "next_code(bit(value))", "next_code(2)");
    const failedContract = verify(unmet, "unmet-precondition", "contracts", "check", 1);
    const message = checkFailure(failedContract, unmet, encoder, "next_code(2)", "unresolved caller precondition for 'flag' calling '");
    require(message.endsWith(":encode/flag.zeo#next_code'"), "Expected next_code as the callee");
}

try {
    const { values } = parseArgs({ options: {
        zeo: { type: "string" }, out: { type: "string" }, "lean-bin": { type: "string" },
        crlf: { type: "boolean" }, help: { type: "boolean", short: "h" },
    } });
    for (const option of ["zeo", "out", "lean-bin"] as const) {
        require(values[option] !== "", `Expected a nonempty value for --${option}`);
    }
    if (values.help) {
        console.log("Usage: node qualify.ts --zeo ZEO --out PATH [--lean-bin PATH] [--crlf]");
    } else {
        require(values.zeo && values.out, "Expected --zeo ZEO and --out PATH");
        qualify(realpathSync(values.zeo), resolve(values.out),
            values["lean-bin"] === undefined ? undefined : realpathSync(values["lean-bin"]), values.crlf ?? false);
    }
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
