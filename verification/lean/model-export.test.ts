import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { checkLeanVersion, packageDir, requireExit, run, runChecked } from "./check.ts";
import { checkLawModel, demoLawCase } from "./check-laws.ts";
import { exportExitControl, exportWitnesses, stress } from "./export-comparison.ts";
import { fixtureDir, invokeVerifier, modelWorkspace, stageLawInputs } from "./model-export.ts";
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

test("the original stress program exports and agrees with native execution", () => {
    const directory = modelWorkspace("lean-model-test-");
    const source = stress();
    const started = performance.now();
    exportExitControl(compiler, directory, "Stress", source);
    const exportMs = Math.round(performance.now() - started);
    const model = readFileSync(join(directory, "stress", "export", "Model.lean"));
    console.log(`Original stress exported ${model.length} model bytes in ${exportMs} ms`);
    const leanLog = join(directory, "stress-lean.log");
    requireExit(run(["lean", join(directory, "Stress.lean")], packageDir, leanLog), 0, leanLog);
    const native = runChecked(compiler, directory, source, "stress", join(packageDir, "../.."));
    requireExit(native.result, 0, native.log);
});

test("repeated checked updates keep model size bounded and preserve the first failure", () => {
    const nearOverflow = (1n << 127n) - 1n - 500n;
    const models = [20, 1000].map(count => {
        const directory = modelWorkspace("lean-model-test-");
        // An enum parameter exercises the renderer used when linear lowering is unavailable.
        const fixture = `enum Mode { First, Second }
fn update(x: i128, d: i128, mode: Mode) -> i128 {
    var n = x;
    ${"n += 1;\n    ".repeat(count)}n -= 1;
    return match mode {
        Mode.First => { n / d },
        Mode.Second => { n / d + 1 },
    };
}
fn value() -> i128 { return update(42, 1, Mode.First); }
fn overflow() -> i128 { return update(${nearOverflow}, 0, Mode.Second); }
fn division() -> i128 { return update(42, 0, Mode.First); }
`;
        const started = performance.now();
        exportWitnesses(compiler, directory, fixture);
        const exportMs = Math.round(performance.now() - started);
        const leanLog = join(directory, "updates-lean.log");
        const observed = run(["lean", "--run", join(directory, "Witnesses.lean")], packageDir, leanLog);
        requireExit(observed, 0, leanLog);
        assert.equal(observed.stdout.trim().replaceAll("\r\n", "\n"),
            `value\t${41 + count}\noverflow\t${count === 20 ? "division by zero" : "integer overflow"}\ndivision\tdivision by zero`);
        if (count === 1000) {
            const native = runChecked(compiler, directory, fixture, "overflow", join(packageDir, "../.."),
                "_ = overflow(); return 0;");
            requireExit(native.result, 101, native.log);
            assert.equal(native.result.stderr.split(/\r?\n/, 1)[0], "Zeo panic: integer overflow");
        }
        const model = readFileSync(join(directory, "witnesses", "export", "Model.lean"));
        console.log(`${count} checked updates exported ${model.length} model bytes in ${exportMs} ms`);
        return model.length;
    });
    assert.ok(models[1] <= models[0] + 1024, `Model size grew from ${models[0]} to ${models[1]} bytes`);
});

test("linear models share checked updates inside a shadowing block", () => {
    const nearOverflow = (1n << 127n) - 1n - 500n;
    const sizes = [20, 1000].map(count => {
        const directory = modelWorkspace("lean-model-test-");
        const fixture = `fn update(x: i128, d: i128, early: bool) -> i128 {
    const n = x;
    {
        var n = x;
        ${"n += 1;\n        ".repeat(count)}if early { return n; }
    }
    return n / d;
}
fn outer() -> i128 { return update(42, 1, false); }
fn early() -> i128 { return update(42, 0, true); }
fn overflow() -> i128 { return update(${nearOverflow}, 0, false); }
fn division() -> i128 { return update(42, 0, false); }
`;
        exportWitnesses(compiler, directory, fixture);
        const model = readFileSync(join(directory, "witnesses", "export", "Model.lean"), "utf8");
        // The linear renderer puts the fold in a separate continuation definition.
        const fold = /private def ZeoGenerated\.[^\n]+__step\d+[^\n]*\n  Zeo\.Outcome\.bind \(Nat\.foldM \(m := Zeo\.Outcome\) (\d+) /;
        assert.equal(model.match(fold)?.[1], String(count), "Expected a linear continuation with the full update count");
        const leanLog = join(directory, "linear-updates-lean.log");
        const observed = run(["lean", "--run", join(directory, "Witnesses.lean")], packageDir, leanLog);
        requireExit(observed, 0, leanLog);
        const firstFailure = count === 20 ? "division by zero" : "integer overflow";
        assert.equal(observed.stdout.trim().replaceAll("\r\n", "\n"),
            `outer\t42\nearly\t${42 + count}\noverflow\t${firstFailure}\ndivision\tdivision by zero`);
        const bytes = Buffer.byteLength(model);
        console.log(`${count} checked updates exported ${bytes} linear model bytes`);
        return bytes;
    });
    assert.ok(sizes[1] <= sizes[0] + 1024, `Linear model size grew from ${sizes[0]} to ${sizes[1]} bytes`);
});

test("the self-hosted export still rejects model expansion past its limit", () => {
    const directory = modelWorkspace("lean-model-test-");
    const input = "input.zeo";
    const source = `fn main() -> i32 { var n: i32 = 1; ${"n ^= n; ".repeat(24)} return n; }`;
    stageLawInputs(join(directory, "limit"), input, source, `schema = 1
[[law]]
id = "expansion"
source = "${input}"
function = "main"
parameters = []
result = "i32"
mode = "conditional"
requires = "True"
ensures = "True"
`);
    const rejected = invokeVerifier(compiler, join(directory, "limit"), input, "export", 1);
    assert.match(rejected.result.stderr, /checked scalar model exceeds expansion limit \[E9000\]/);
    assert.ok(!existsSync(join(rejected.out, "Model.lean")));
});

test("a match guard can write locals, fall through on the original scrutinee, or return", () => {
    const directory = modelWorkspace("lean-guard-test-");
    const source = `fn guarded(value: i8, select: bool, early: bool) -> i8 {
    var subject = value;
    var total: i8 = 0;
    const selected: i8;
    return match subject {
        1 if (if early { return 17; } else {
            subject = 2;
            total += 3;
            selected = 10;
            select
        }) => { selected + total }
        _ if false => { -9 }
        2 => { selected = -1; selected }
        _ => { subject + total }
    };
}

fn main() -> i32 {
    if guarded(1, true, false) != 13 { return 1; }
    if guarded(1, false, false) != 5 { return 2; }
    if guarded(1, true, true) != 17 { return 3; }
    if guarded(2, false, true) != -1 { return 4; }
    if guarded(3, false, true) != 3 { return 5; }
    return 0;
}
`;
    const input = join(directory, "guard.zeo");
    writeFileSync(input, source);
    const checkLog = join(directory, "check.log");
    requireExit(run([compiler, "check", input], directory, checkLog), 0, checkLog);

    exportExitControl(compiler, directory, "Control", source);
    const leanLog = join(directory, "control-lean.log");
    requireExit(run(["lean", join(directory, "Control.lean")], packageDir, leanLog), 0, leanLog);

    const native = runChecked(compiler, directory, source, "guard-native", join(packageDir, "../.."));
    requireExit(native.result, 0, native.log);
});

test("a later match arm cannot assume an earlier guard initialized an outer local", () => {
    const directory = modelWorkspace("lean-guard-test-");
    const input = join(directory, "uninitialized.zeo");
    writeFileSync(input, `fn choose(subject: i8, early: bool) -> i8 {
    const value: i8;
    return match subject {
        1 if (if early { return 17; } else { value = 2; false }) => { value }
        _ => { value }
    };
}

fn main() -> i32 { return 0; }
`);
    const log = join(directory, "check.log");
    const rejected = run([compiler, "check", input], directory, log);
    requireExit(rejected, 1, log);
    assert.match(rejected.stderr, /uninitialized\.zeo:5:\d+: error: read or borrow of an uninitialized value or field \[E0302\]/);
});

test("a later match arm cannot use a resource moved by a false guard", () => {
    const directory = modelWorkspace("lean-guard-test-");
    const input = join(directory, "moved.zeo");
    writeFileSync(input, `use intrinsic;

resource struct Handle { id: i32 }

fn release(handle: Handle) -> void {
    unsafe { intrinsic.ownership.assume_released(move handle); }
}

fn choose(subject: i8, early: bool) -> i32 {
    const handle = Handle { id: 1 };
    return match subject {
        1 if (if early { release(move handle); return 17; } else { release(move handle); false }) => { 1 }
        _ => { release(move handle); 0 }
    };
}

fn main() -> i32 { return 0; }
`);
    const log = join(directory, "check.log");
    const rejected = run([compiler, "check", input], directory, log);
    requireExit(rejected, 1, log);
    assert.match(rejected.stderr, /moved\.zeo:13:\d+: error: use of a moved value or field \[E0302\]/);
});

test("a match guard cannot invalidate a borrow in the saved scrutinee", () => {
    const directory = modelWorkspace("lean-guard-test-");
    const input = join(directory, "borrowed.zeo");
    writeFileSync(input, `use intrinsic;

fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var alloc = intrinsic.mem.fixed(&mut storage);
    const buffer = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0);
    match Option.Some(intrinsic.mem.slice(&buffer)) {
        Option.Some(_) if (if true { intrinsic.mem.release(move buffer); false } else { false }) => {}
        Option.Some(bytes) => { const _first = bytes[0]; }
        Option.None => {}
    }
    intrinsic.mem.release(move buffer);
    intrinsic.mem.end(move alloc);
    return 0;
}
`);
    const log = join(directory, "check.log");
    const rejected = run([compiler, "check", input], directory, log);
    requireExit(rejected, 1, log);
    assert.match(rejected.stderr, /borrowed\.zeo:8:\d+: error: access conflicts with a live borrow \[E0302\]/);
});

test("a wildcard only receives the remaining variants of a finite match", () => {
    const directory = modelWorkspace("lean-guard-test-");
    const source = `fn choose(subject: Option<i32>, early: bool) -> i32 {
    const value: i32;
    return match subject {
        Option.None => { return 17; }
        Option.Some(item) if (if early { return item; } else { value = item; false }) => { value }
        _ => { value }
    };
}

fn main() -> i32 {
    if choose(Option.None(), false) != 17 { return 1; }
    if choose(Option.Some(42), false) != 42 { return 2; }
    if choose(Option.Some(3), true) != 3 { return 3; }
    return 0;
}
`;
    const native = runChecked(compiler, directory, source, "finite-domain", join(packageDir, "../.."));
    requireExit(native.result, 0, native.log);
});

test("a retested literal receives the false guard state in native and Lean", () => {
    const directory = modelWorkspace("lean-guard-test-");
    mkdirSync(join(directory, "src/app"), { recursive: true });
    const manifest = join(directory, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
[package]
name = "retested-literal"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
`);
    writeFileSync(join(directory, "src/app/main.zeo"), `fn guarded(subject: i8, early: bool) -> i8 {
    const value: i8;
    return match subject {
        1 if (if early { return 17; } else { value = 42; false }) => { value }
        1 => { value }
        _ => { 0 }
    };
}

fn main() -> i32 {
    if guarded(1, false) != 42 || guarded(1, true) != 17 || guarded(2, false) != 0 { return 1; }
    return 0;
}
`);
    writeFileSync(join(directory, "src/app/main_law.zeo"), "law retest_law() ensures(main() == 0);\n");
    const checkLog = join(directory, "check.log");
    requireExit(run([compiler, "check", manifest, "--target", "app"], directory, checkLog), 0, checkLog);
    const out = join(directory, "export");
    const exportLog = join(directory, "export.log");
    requireExit(run([compiler, "verify", "export", manifest, "--target", "app", "-o", out], directory, exportLog,
        { ...process.env, ZEO_VERIFY_SEMANTICS: packageDir }), 0, exportLog);
    const metadata = JSON.parse(readFileSync(join(out, "manifest.json"), "utf8")) as {
        functions: { selector: { declaration: string }; lean_name: string }[];
    };
    const main = metadata.functions.find(entry => entry.selector.declaration === "main");
    assert.ok(main);
    const model = readFileSync(join(out, "Model.lean"), "utf8");
    const observed = join(directory, "Observed.lean");
    writeFileSync(observed, `${model}\n#guard decide (${main.lean_name} = .ok (Zeo.Word.ofInt (Zeo.IntType.i 32) 0))\n`);
    const leanLog = join(directory, "lean.log");
    requireExit(run(["lean", observed], packageDir, leanLog), 0, leanLog);

    const executable = join(directory, process.platform === "win32" ? "retest.exe" : "retest.bin");
    const buildLog = join(directory, "build.log");
    requireExit(run([compiler, "build", manifest, "--target", "app", "-o", executable, "--no-cache",
        "--runtime-root", join(packageDir, "../..")], directory, buildLog), 0, buildLog);
    const nativeLog = join(directory, "native.log");
    requireExit(run([executable], directory, nativeLog), 0, nativeLog);
});

test("short circuit preserves skipped failures, local writes, and early returns", () => {
    const directory = modelWorkspace("lean-short-circuit-test-");
    const source = `struct Settings { skip: bool }

fn condition(settings: Settings, divisor: i8) -> i8 {
    if settings.skip || 1 / divisor > 0 { return 6; }
    return 9;
}

fn guarded(evaluate: bool, early: bool) -> i8 {
    var value: i8 = 2;
    if evaluate && (if early { return 17; } else { value = 7; false }) { return -1; }
    return value;
}

fn main() -> i32 {
    if condition(Settings { skip: true }, 0) != 6 { return 1; }
    if condition(Settings { skip: false }, 1) != 6 { return 2; }
    if condition(Settings { skip: false }, 2) != 9 { return 3; }
    if guarded(false, true) != 2 || guarded(true, false) != 7 || guarded(true, true) != 17 { return 4; }
    return 0;
}
`;
    exportExitControl(compiler, directory, "Control", source);
    const leanLog = join(directory, "control-lean.log");
    requireExit(run(["lean", join(directory, "Control.lean")], packageDir, leanLog), 0, leanLog);
    const native = runChecked(compiler, directory, source, "native", join(packageDir, "../.."));
    requireExit(native.result, 0, native.log);
});

test("self-hosted comparison exports the original control and agrees with all 50 Lean witnesses", () => {
    const directory = modelWorkspace("lean-comparison-test-");
    const control = readFileSync(join(fixtureDir, "export-control.zeo"), "utf8");
    exportExitControl(compiler, directory, "Control", control);
    const controlLog = join(directory, "control-lean.log");
    requireExit(run(["lean", join(directory, "Control.lean")], packageDir, controlLog), 0, controlLog);
    const native = runChecked(compiler, directory, control, "control-native", join(packageDir, "../.."));
    requireExit(native.result, 0, native.log);

    const fixture = readFileSync(join(fixtureDir, "witnesses.zeo"), "utf8");
    exportWitnesses(compiler, directory, fixture);
    const generatedLog = join(directory, "witnesses-lean.log");
    const generated = run(["lean", "-Dlinter.unusedVariables=false", "--run", join(directory, "Witnesses.lean")], packageDir, generatedLog);
    requireExit(generated, 0, generatedLog);
    const oracleLog = join(directory, "oracle-lean.log");
    const oracle = run(["lean", "--run", join(fixtureDir, "Witnesses.lean")], packageDir, oracleLog);
    requireExit(oracle, 0, oracleLog);
    const observations = generated.stdout.trim().split(/\r?\n/).sort();
    assert.equal(observations.length, 50);
    assert.deepEqual(observations, oracle.stdout.trim().split(/\r?\n/).sort());
});

test("folding a decimal to an integer does not make it eligible for integer proofs", () => {
    const directory = join(modelWorkspace("lean-conversion-test-"), "decimal");
    const input = "decimal.zeo";
    stageLawInputs(directory, input, `use intrinsic;
fn decimal() -> i128 { return intrinsic.num.assert_exact(i128, 1.0); }
fn main() -> i32 { return 0; }
`, `schema = 1
[[law]]
id = "decimal"
source = "decimal.zeo"
function = "decimal"
parameters = []
result = "i128"
mode = "conditional"
requires = "True"
ensures = "True"
`);
    const checkLog = join(directory, "check.log");
    requireExit(run([compiler, "check", input], directory, checkLog), 0, checkLog);
    const { result } = invokeVerifier(compiler, directory, input, "export", 1);
    assert.match(result.stderr, /operation is outside checked scalar proof coverage \[E9000\]/);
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
