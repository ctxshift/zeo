import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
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
