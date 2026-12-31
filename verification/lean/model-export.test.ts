import assert from "node:assert/strict";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { checkLeanVersion, packageDir, requireExit, run, runChecked } from "./check.ts";
import { checkLawModel, demoLawCase } from "./check-laws.ts";
import { exportExitControl, exportWitnesses } from "./export-comparison.ts";
import { modelWorkspace } from "./model-export.ts";
import "./unit-enum.test.ts";

const zeo = process.env.ZEO_TEST_COMPILER;
if (!zeo) throw Error("Set ZEO_TEST_COMPILER to the self-hosted Zeo executable");
const compiler = realpathSync(zeo);

test("exported Zeo comparison model evaluates a value and a checked failure", () => {
    const directory = modelWorkspace("lean-model-test-");
    checkLeanVersion(directory);
    const fixture = `fn divide(x: i128) -> i128 { return 1 / x; }
fn value() -> i128 { return 42; }
fn failure() -> i128 { return divide(0); }
`;
    exportWitnesses(compiler, directory, fixture);
    exportExitControl(compiler, directory, "Control", "fn main() -> i32 { return 0; }\n");
    const controlLog = join(directory, "control-lean.log");
    requireExit(run(["lean", join(directory, "Control.lean")], packageDir, controlLog), 0, controlLog);
    const witnessesLog = join(directory, "witnesses-lean.log");
    const witnesses = run(["lean", "--run", join(directory, "Witnesses.lean")], packageDir, witnessesLog);
    requireExit(witnesses, 0, witnessesLog);
    assert.equal(witnesses.stdout.trim().replaceAll("\r\n", "\n"), "value\t42\nfailure\tdivision by zero");
    const runtimeRoot = join(packageDir, "../..");
    const value = runChecked(compiler, directory, fixture, "value", runtimeRoot, "if value() == 42 { return 0; } return 1;");
    requireExit(value.result, 0, value.log);
    const failure = runChecked(compiler, directory, fixture, "failure", runtimeRoot, "_ = failure(); return 0;");
    requireExit(failure.result, 101, failure.log);
    assert.equal(failure.result.stderr.split(/\r?\n/, 1)[0], "Zeo panic: division by zero");
});

function scalarLaw(name: "true" | "total-failure", id: "bump" | "fails", root: "bump" | "divide") {
    const { source, laws } = demoLawCase(name);
    const [header, ...blocks] = laws.split("[[law]]");
    const law = blocks.find(block => block.includes(`id = "${id}"`));
    assert.ok(law);
    const directory = modelWorkspace("lean-model-test-");
    checkLawModel(compiler, join(directory, name), name, { source, laws: header + "[[law]]" + law }, [root], [id]);
}

test("self-hosted law check proves the scalar increment demo law", () => scalarLaw("true", "bump", "bump"));
test("self-hosted law check rejects total division and Lean verifies its refutation", () =>
    scalarLaw("total-failure", "fails", "divide"));

test("unit enum laws preserve constructor order and reject payload variants", () => {
    const directory = modelWorkspace("lean-model-test-");
    const fixture = join(packageDir, "tests", "enum-signature");
    const env = { ...process.env, ZEO_VERIFY_SEMANTICS: packageDir };
    const log = join(directory, "identity.log");
    const checked = run([compiler, "verify", "check", "input.zeo", "--laws", "laws.toml",
        "--proofs", "proofs", "-o", join(directory, "identity")], fixture, log, env);
    requireExit(checked, 0, log);
    const manifest = JSON.parse(readFileSync(join(directory, "identity", "manifest.json"), "utf8"));
    assert.deepEqual(manifest.types[0].shape, {
        kind: "enum",
        variants: [
            { name: "Up", lean_name: "variant_0", payload: null },
            { name: "Down", lean_name: "variant_1", payload: null },
        ],
    });
    const payloadLog = join(directory, "payload.log");
    const rejected = run([compiler, "verify", "export", "payload.zeo", "--laws", "payload.toml",
        "-o", join(directory, "payload")], fixture, payloadLog, env);
    requireExit(rejected, 1, payloadLog);
    assert.match(rejected.stderr, /type is outside checked scalar proof coverage/);
    assert.ok(!existsSync(join(directory, "payload", "Model.lean")));
});
