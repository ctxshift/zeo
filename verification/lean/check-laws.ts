import assert from "node:assert/strict";
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { parseArgs } from "node:util";
import { checkLeanVersion, packageDir, requireExit, run, target } from "./check.ts";
import { entryPoint, exportModel, fixtureDir, invokeVerifier, modelWorkspace, stageLawInputs } from "./model-export.ts";

const cases = {
    true: null,
    false: ["Proofs", "ZeoLaws.law_bump.post"],
    changed: ["Proofs", "unsolved goals"],
    vacuous: ["Proofs", "ZeoLaws.law_done.hasInput"],
    "total-failure": ["Proofs", "ZeoLaws.law_fails.run"],
    "ill-typed": ["Obligations", "Type mismatch"],
    capture: ["Obligations", "Unknown identifier `args`"],
    "clause-trailing": ["Obligations", "expected end of input"],
    "proof-trailing": ["Proofs", "expected end of input"],
} as const;

type LawCase = keyof typeof cases;
const inputs = join(fixtureDir, "law-inputs");
const demoRoots = ["bump", "choose", "done", "divide"];
const demoLaws = ["bump", "choice", "done", "fails"];

function sourceMutation(text: string, from: string, to: string) {
    assert.ok(text.includes(from), `Missing fixture mutation anchor ${JSON.stringify(from)}`);
    return text.replaceAll(from, to);
}

export function demoLawCase(name: LawCase) {
    let source = readFileSync(join(inputs, "input.zeo"), "utf8") + entryPoint;
    let laws = readFileSync(join(inputs, "demo.toml"), "utf8");
    switch (name) {
    case "false": laws = sourceMutation(laws, "result = toInt x + 1", "result = toInt x + 2"); break;
    case "changed": source = sourceMutation(source, "x + 1", "x + 2"); break;
    case "vacuous": laws = sourceMutation(laws, 'requires = "True"', 'requires = "False"'); break;
    case "total-failure": laws = sourceMutation(laws, 'mode = "conditional"', 'mode = "total"'); break;
    case "ill-typed": laws = sourceMutation(laws, 'requires = "True"', 'requires = "()"'); break;
    case "capture": laws = sourceMutation(laws, 'requires = "True"', 'requires = "args = ()"'); break;
    case "clause-trailing":
        laws = sourceMutation(laws, 'requires = "True"', "requires = '''True\naxiom extra : False'''");
        break;
    }
    return { source, laws };
}

function proofInputs(name: LawCase, ids: string[], directory: string) {
    const proofs = join(directory, "proofs");
    mkdirSync(proofs);
    for (const id of ids) {
        for (const extension of ["lean", "witness.lean"]) {
            const file = `law-${id}.${extension}`;
            let text = readFileSync(join(inputs, file), "utf8");
            if (id === "done" && extension === "lean") {
                if (name === "vacuous") text = "by intro _ allowed; cases allowed";
                if (name === "proof-trailing") text += "\naxiom extra : False\n";
            }
            writeFileSync(join(proofs, file), text);
        }
    }
}

function refuteTotal(directory: string, env: NodeJS.ProcessEnv) {
    const log = join(directory, "RefuteTotal.log");
    requireExit(run(["lean", join(inputs, "RefuteTotal.lean")], packageDir, log, env), 0, log);
}

export function checkLawModel(
    zeo: string, directory: string, name: LawCase, fixture: { source: string; laws: string }, roots: string[], ids: string[],
) {
    const source = "input.zeo";
    const [phase, diagnostic] = cases[name] ?? [];
    stageLawInputs(directory, source, fixture.source, fixture.laws);
    proofInputs(name, ids, directory);
    const model = exportModel(zeo, directory, source, roots);
    const { result, log, out } = invokeVerifier(zeo, directory, source, "check", Number(Boolean(phase)));
    const report = JSON.parse(readFileSync(join(out, "report.json"), "utf8"));
    if (phase) {
        assert.equal(report.state, "failed");
        assert.equal(report.used_axioms, null);
        assert.ok(result.stderr.includes(`Lean ${phase}.lean failed`) && result.stderr.includes(diagnostic),
            `${name}: expected ${JSON.stringify(diagnostic)} in ${phase}.lean. See ${log}`);
        assert.ok(!result.stdout.includes("verified:"), `${name}: failed check published success`);
    } else {
        assert.equal(report.state, "verified");
        assert.deepEqual(report.inputs.laws.map((law: { id: string }) => law.id).sort(), [...ids].sort());
        assert.equal(Object.keys(report.theorem_axioms).length, 2 * ids.length);
    }
    if (name === "total-failure") {
        const output = join(directory, "refutation");
        mkdirSync(output);
        const env = { ...process.env, LEAN_PATH: [output, process.env.LEAN_PATH ?? ""].join(delimiter) };
        for (const module of ["Model", "Obligations"]) {
            const log = join(output, module + ".log");
            const args = ["lean", `--root=${model.out}`, "-o", join(output, module + ".olean"),
                join(model.out, module + ".lean")];
            requireExit(run(args, packageDir, log, env), 0, log);
        }
        refuteTotal(output, env);
    }
    console.log(`${name}: ${phase ? "rejected in " + phase : "checked"}`);
}

function checkReference(evidence: string) {
    const fixtures = join(target, "lean-law-tests");
    for (const [name, rejection] of Object.entries(cases)) {
        const [failure, diagnostic] = rejection ?? [];
        const sources = join(fixtures, name);
        const output = join(evidence, name);
        mkdirSync(output);
        const env = { ...process.env, LEAN_PATH: [output, process.env.LEAN_PATH ?? ""].join(delimiter) };
        for (const module of ["Model", "Obligations", "Proofs"]) {
            const log = join(output, module + ".log");
            const result = run(["lean", `--root=${sources}`, "-o", join(output, module + ".olean"),
                join(sources, module + ".lean")], packageDir, log, env);
            requireExit(result, Number(module === failure), log);
            if (module === failure) {
                if (!(result.stdout + result.stderr).includes(diagnostic)) {
                    throw Error(`${name}: expected ${JSON.stringify(diagnostic)}. See ${log}`);
                }
                break;
            }
        }
        if (name === "total-failure") refuteTotal(output, env);
        console.log(`${name}: ${failure ? "rejected in " + failure : "checked"}`);
    }
}

function main() {
    const { values } = parseArgs({ options: { zeo: { type: "string" }, help: { type: "boolean", short: "h" } } });
    if (values.help) {
        console.log("Usage: lake env node check-laws.ts [--zeo PATH]");
        return;
    }
    if (values.zeo === "") throw Error("Expected a nonempty value for --zeo");
    const zeo = values.zeo === undefined ? undefined : realpathSync(values.zeo);
    const evidence = modelWorkspace("lean-law-evidence-");
    checkLeanVersion(evidence);
    if (!zeo) return checkReference(evidence);
    const failures: string[] = [];
    for (const name of Object.keys(cases) as LawCase[]) {
        try {
            checkLawModel(zeo, join(evidence, name), name, demoLawCase(name), demoRoots, demoLaws);
        } catch (error) {
            failures.push(`${name}: ${error instanceof Error ? error.message : error}`);
        }
    }
    if (failures.length) throw Error(failures.join("\n"));
}

if (import.meta.main) {
    try {
        main();
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}
