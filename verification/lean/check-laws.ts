import { mkdirSync, mkdtempSync } from "node:fs";
import { delimiter, join } from "node:path";
import { parseArgs } from "node:util";
import { checkLeanVersion, packageDir, requireExit, run, target } from "./check.ts";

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
};

function main() {
    const { values } = parseArgs({ options: { help: { type: "boolean", short: "h" } } });
    if (values.help) {
        console.log("Usage: lake env node check-laws.ts");
        return;
    }
    const fixtures = join(target, "lean-law-tests");
    const evidence = mkdtempSync(join(target, "lean-law-evidence-"));
    console.log(`Evidence directory ${evidence}`);
    checkLeanVersion(evidence);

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
        if (name === "total-failure") {
            const refutation = join(packageDir, "tests/law-inputs/RefuteTotal.lean");
            const log = join(output, "RefuteTotal.log");
            requireExit(run(["lean", refutation], packageDir, log, env), 0, log);
        }
        console.log(`${name}: ${failure ? "rejected in " + failure : "checked"}`);
    }
}

try {
    main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
