import assert from "node:assert/strict";
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { root } from "../../scripts/cli/runtime.ts";
import { packageDir, requireExit, run } from "./check.ts";

type Run = (label: string, expected: number, ...args: string[]) => ReturnType<typeof run>;

function verified(cwd: string, output: string, commit: string) {
    const result = JSON.parse(readFileSync(join(cwd, output, "report.json"), "utf8"));
    assert.equal(result.state, "verified");
    assert.equal(result.dependencies.lean_commit, commit);
    const audits: string[][] = [result.theorem_axioms, result.translation_theorem_axioms, result.backend_theorem_axioms]
        .flatMap(audit => Object.values(audit ?? {}));
    assert.ok(audits.length > 0, "Expected a live theorem audit");
    assert.deepEqual(result.used_axioms, [...new Set(audits.flat())].sort());
    return result;
}

function rejected(cwd: string, output: string, result: ReturnType<Run>, message: string) {
    assert.ok(result.stderr.includes(message), result.stderr);
    assert.ok(!result.stdout.includes("verified"), result.stdout);
    const report = JSON.parse(readFileSync(join(cwd, output, "report.json"), "utf8"));
    assert.equal(report.state, "failed");
    assert.equal(report.used_axioms, null);
    assert.ok(JSON.stringify(report.failure).includes(message));
}

const cases = new Map<string, (cwd: string, zeo: Run, commit: string) => void>([
    ["checks_shared_library_targets_to_a_directory", (cwd, zeo, commit) => {
        cpSync(join(packageDir, "tests/shared-library"), cwd, { recursive: true });
        const graph = zeo("target", 0, "check", "package.toml", "--target", "lib", "--emit-graph=json");
        const module = JSON.parse(graph.stdout).targets[0].entry;
        assert.equal(typeof module, "string");
        writeFileSync(join(cwd, "laws.toml"), `schema = 1
[[law]]
id = "done"
source = "${module}/input.zeo"
function = "done"
parameters = []
result = "void"
mode = "total"
requires = "True"
ensures = "result = ()"
`);
        zeo("check", 0, "verify", "check", "package.toml", "--laws", "laws.toml",
            "--proofs", "proofs", "--target", "lib", "-o", "out");
        const { inputs } = verified(cwd, "out", commit);
        assert.equal(inputs.target_name, "lib");
        assert.ok(Array.isArray(inputs.proofs), "Expected proof input records");
        assert.equal(inputs.proofs.length, 2);
    }],
    ["paired_laws_check_with_inline_laws_and_reject_a_false_paired_property", (cwd, zeo, commit) => {
        cpSync(join(packageDir, "tests/paired-laws"), cwd, { recursive: true });
        for (const name of ["input.zeo", "input_law.zeo"]) {
            const path = join(cwd, name);
            writeFileSync(path, readFileSync(path, "utf8").replace(/\r?\n/g, "\r\n"));
        }
        const check = (label: string, expected: number, input = "input.zeo") =>
            zeo(label, expected, "verify", "check", input, "--proofs", "proofs", "-o", "out");
        check("check", 0);
        const result = verified(cwd, "out", commit);
        assert.ok(Array.isArray(result.inputs.laws), "Expected law input records");
        assert.equal(result.inputs.laws.length, 2);
        assert.equal(Object.keys(result.theorem_axioms).length, 4);

        writeFileSync(join(cwd, "input_law.zeo"), "law enabled_paired() ensures(!enabled());\r\n");
        const failure = check("false-property", 1);
        rejected(cwd, "out", failure, "unresolved law property");
        assert.match(failure.stderr, /input_law\.zeo:/);
        assert.match(failure.stderr, /enabled_paired/);
        if (existsSync(join(cwd, "Input.zeo"))) {
            rejected(cwd, "out", check("wrong-filename", 1, "Input.zeo"), "use the exact on-disk filename");
        }
    }],
    ["isolates_lean_imports_when_output_contains_a_path_list_separator", (cwd, zeo, commit) => {
        writeFileSync(join(cwd, "input.zeo"), "fn bump(x: i8) -> i8 { return x + 1; }\nfn main() -> i32 { return 0; }");
        const laws = readFileSync(join(packageDir, "tests/law-inputs/demo.toml"), "utf8").split(/\[\[law\]\]/);
        writeFileSync(join(cwd, "laws.toml"), laws.slice(0, 2).join("[[law]]"));
        mkdirSync(join(cwd, "proofs"));
        for (const name of ["law-bump.lean", "law-bump.witness.lean"]) {
            copyFileSync(join(packageDir, "tests/law-inputs", name), join(cwd, "proofs", name));
        }
        mkdirSync(join(cwd, "neighbor/Zeo"), { recursive: true });
        const unrelated = join(cwd, "neighbor/Zeo/Outcome.olean");
        writeFileSync(unrelated, "unrelated file");
        const output = `neighbor${delimiter}work`;
        zeo("check", 0, "verify", "check", "input.zeo", "--laws", "laws.toml", "--proofs", "proofs", "-o", output);
        verified(cwd, output, commit);
        assert.equal(readFileSync(unrelated, "utf8"), "unrelated file");
    }],
]);

export function selectLeanCliCase(name: string) {
    const check = cases.get(name);
    if (!check) throw Error(`Unknown self-hosted Lean CLI case "${name}". Choose from ${[...cases.keys()].join(", ")}`);
    return (compiler: string, env: NodeJS.ProcessEnv, commit: string) => {
        const parent = join(root, "artifacts/lean-cli");
        mkdirSync(parent, { recursive: true });
        const cwd = mkdtempSync(join(parent, "run-"));
        console.log(`Lean CLI evidence for ${name}: ${cwd}`);
        const { ZEO_VERIFY_TIMEOUT_MS: _timeout, ...rest } = env;
        const childEnv = { ZEO_VERIFY_SEMANTICS: packageDir, ...rest };
        const zeo: Run = (label, expected, ...args) => {
            const log = join(cwd, label + ".log");
            const result = run([compiler, ...args], cwd, log, childEnv, 240_000);
            requireExit(result, expected, log);
            return result;
        };
        check(cwd, zeo, commit);
        console.log(`PASS ${name}`);
    };
}
