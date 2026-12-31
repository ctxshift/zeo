import assert from "node:assert/strict";
import { mkdirSync, copyFileSync, renameSync, readFileSync, readdirSync, realpathSync } from "node:fs";
import { join, dirname, extname } from "node:path";
import {
    read,
    write,
    succeed,
    root,
    listPaths,
    initMinimalApp,
    writeSource,
    type Context,
} from "./support.ts";
import type { Suite } from "./run.ts";

type Workspace = ReturnType<Context["workspace"]>;

function fixtureWrite(path: string, text: string): void {
    if (extname(path) === ".zeo" && text.includes("testing.expect(") && !text.includes("use testing;")) {
        text += "\nuse testing;\n";
    }
    writeSource(path, text);
}

function initTrial(context: Context) {
    const workspace = initMinimalApp(context);
    workspace.write("src/tests/smoke/main.zeo", "fn main() -> i32 { return 0; }\n");
    workspace.write(
        "src/testing/testing.zeo",
        read(join(root, "tests/fixtures/test_layout/src/testing/testing.zeo")),
    );
    return workspace;
}

function addTest(workspace: Workspace, name: string, source: string): void {
    const manifest = workspace.path("package.toml");
    fixtureWrite(
        manifest,
        read(manifest) + `\n[targets.test_${name}]\nkind = 'executable'\nroot-module = 'tests.${name}'\n`,
    );
    fixtureWrite(workspace.path(`src/tests/${name}/main.zeo`), source);
}

function appleTest(
    context: Context,
    workspace: Workspace,
    options: string[],
    selection: string[],
    cpath: string | undefined,
    developer: string | undefined,
) {
    return context.zeo(["test", "--target", "app", ...options, ...selection], {
        cwd: workspace.directory,
        inheritEnv: false,
        env: { CC: "/usr/bin/clang", PATH: "/usr/bin:/bin", CPATH: cpath, DEVELOPER_DIR: developer },
    });
}

function captureImages(workspace: Workspace) {
    const directory = workspace.path("build/tests");
    return readdirSync(directory, { withFileTypes: true })
        .filter((entry) => entry.isFile())
        .map((entry) => [entry.name, readFileSync(join(directory, entry.name))] as const);
}

export const cases: Suite = {
    packages_with_only_integration_targets_still_run_unit_tests(context) {
        const trial = initTrial(context);
        const manifest = trial.path("package.toml");
        const source = read(manifest);
        fixtureWrite(
            manifest,
            source.replaceAll(
                `[targets.app]
kind = "executable"
root-module = "app"

`,
                "",
            ),
        );
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `test "orphan unit" { try testing.expect(true); }
`,
        );
        const result = trial.zeo(["test", "--filter", "orphan unit"]);
        succeed(result);
        assert.ok(result.stdout.includes("1 passed; 0 failed"));
    },
    documented_layout_fixture_builds_and_runs(context) {
        const trial = initTrial(context);
        const fixture = join(root, "tests/fixtures/test_layout");
        for (const relative of [
            "package.toml",
            "src/app/main.zeo",
            "src/app/counter.zeo",
            "src/app/counter_test.zeo",
            "src/tests/api/main.zeo",
        ]) {
            const source = join(fixture, relative);
            const destination = trial.path(relative);
            mkdirSync(dirname(destination), { recursive: true });
            copyFileSync(source, destination);
        }
        const result = trial.zeo(["test"]);
        succeed(result);
        const output = result.stdout;
        assert.ok(output.includes("PASS app::counter::short private case"), `${output}`);
        assert.ok(output.includes("PASS app::counter_test::paired private case"), `${output}`);
        assert.ok(output.includes("PASS verify_api::public package API"), `${output}`);
        assert.ok(output.includes("3 passed; 0 failed"), `${output}`);
    },
    explicit_integration_target_sees_only_public_package_exports(context) {
        const trial = initTrial(context);
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `pub fn public_answer() -> i32 { return 42; }
fn module_answer() -> i32 { return 7; }
private fn private_answer() -> i32 { return 9; }
fn main() -> i32 { return 0; }
`,
        );
        const manifest = trial.path("package.toml");
        let text = read(manifest);
        text += `
[targets.verify_api]
kind = 'executable'
root-module = 'tests.api'
integration-test = true
`;
        fixtureWrite(manifest, text);
        const directory = trial.path("src/tests/api");
        mkdirSync(directory, { recursive: true });
        const integration = join(directory, "main.zeo");
        fixtureWrite(
            integration,
            `use app;
test "public API" { try testing.expect(app.public_answer() == 42); }
`,
        );
        let listed = trial.zeo(["test", "--list", "--target", "verify_api"]);
        succeed(listed);
        assert.ok(listed.stdout.includes("verify_api::public API"));
        const run = trial.zeo(["test", "--target", "verify_api"]);
        succeed(run);
        const app_run = trial.zeo(["run"]);
        succeed(app_run);
        for (const name of ["module_answer", "private_answer"]) {
            fixtureWrite(
                integration,
                `use app;
test "hidden" { try testing.expect(app.${name}() == 42); }
`,
            );
            const checked = trial.zeo(["check", "package.toml", "--target", "verify_api"]);
            assert.equal(checked.status, 1, checked.stderr || checked.stdout);
            const error = checked.stderr;
            assert.ok(error.includes("not visible"), `${error}`);
            assert.ok(error.includes("main.zeo"), `${error}`);
        }
        const dependency = trial.path("dependency");
        mkdirSync(dependency, { recursive: true });
        fixtureWrite(
            join(dependency, "package.toml"),
            `manifest-version = 1
[package]
name = 'dependency'
version = '0.1.0'
source-root = '.'
`,
        );
        fixtureWrite(
            join(dependency, "api.zeo"),
            `pub fn open() -> i32 { return 42; }
fn hidden() -> i32 { return 7; }
pub struct Seed { pub value: i32 }
pub schema Fields = reflect.fields(Seed);
schema HiddenFields = reflect.fields(Seed);
`,
        );
        text += `
[dependencies.dep]
path = 'dependency'
`;
        fixtureWrite(manifest, text);
        const lock = trial.zeo(["lock", "package.toml"]);
        succeed(lock);
        fixtureWrite(
            integration,
            `use dep;
test "dependency API" { try testing.expect(dep.open() == 42); }
`,
        );
        let checked = trial.zeo(["check", "package.toml", "--target", "verify_api"]);
        succeed(checked);
        for (const source of [
            `use dep;
test "hidden dependency" { try testing.expect(dep.hidden() == 7); }
`,
            `use dep;
comptime struct View = reflect.record(dep.HiddenFields);
test "hidden schema" { try testing.expect(true); }
`,
        ]) {
            fixtureWrite(integration, source);
            const checked = trial.zeo(["check", "package.toml", "--target", "verify_api"]);
            assert.equal(checked.status, 1, checked.stderr || checked.stdout);
            const error = checked.stderr;
            assert.ok(
                error.includes("not visible") ||
                    error.includes("not public") ||
                    error.includes("schema needs one visible declaration"),
                `${error}`,
            );
        }
        fixtureWrite(
            integration,
            `use dep;
comptime struct View = reflect.record(dep.Fields);
test "public schema" { const item = View { value: dep.open() }; try testing.expect(item.value == 42); }
`,
        );
        checked = trial.zeo(["check", "package.toml", "--target", "verify_api"]);
        succeed(checked);
        fixtureWrite(manifest, text.replaceAll("root-module = 'tests.api'", "root-module = 'app'"));
        listed = trial.zeo(["test", "--list", "--target", "verify_api"]);
        assert.equal(listed.status, 1, listed.stderr || listed.stdout);
        const error = listed.stderr;
        assert.ok(error.includes("share root-module"), `${error}`);
        assert.ok(error.includes("distinct module"), `${error}`);
    },
    discovers_named_tests_and_reports_source_failures(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "bad",
            `fn main() -> i32 { return 7; }
`,
        );
        const result = trial.zeo(["test", "--profile", "iteration"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        let output = result.stdout;
        assert.ok(output.includes("PASS test_smoke"), `${output}`);
        assert.ok(output.includes("FAIL test_bad"), `${output}`);
        assert.ok(output.includes("runtime exited 7"), `${output}`);
        assert.ok(output.includes("main.zeo:1:4"), `${output}`);
        assert.ok(output.includes("1 passed; 1 failed"), `${output}`);
        const selected = trial.zeo(["test", "--target", "test_smoke"]);
        succeed(selected);
        output = selected.stdout;
        assert.ok(output.includes("1 passed; 0 failed"), `${output}`);
        assert.ok(!output.includes("test_bad"), `${output}`);
    },
    failed_compilation_never_launches_a_stale_test(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "edit",
            `fn main() -> i32 { return 0; }
`,
        );
        assert.ok(trial.zeo(["test", "--target", "test_edit"]).status === 0);
        fixtureWrite(
            trial.path("src/tests/edit/main.zeo"),
            `fn main() -> i32 { return false; }
`,
        );
        const result = trial.zeo(["test", "--target", "test_edit"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        const output = result.stdout;
        assert.ok(output.includes("FAIL test_edit"), `${output}`);
        assert.ok(output.includes("compilation failed"), `${output}`);
        assert.ok(!output.includes("PASS test_edit"), `${output}`);
        assert.ok(output.includes("expected i32, found bool"), `${output}`);
    },
    discovers_filters_and_reports_named_declarations(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "named",
            `test "passes" { try testing.expect(3 == 3); }
test "fails" { try testing.expect(3 == 4); }
`,
        );
        const listed = trial.zeo(["test", "--target", "test_named", "--list"]);
        succeed(listed);
        const listing = listed.stdout;
        assert.ok(listing.includes("test_named::passes"), `${listing}`);
        assert.ok(listing.includes("test_named::fails"), `${listing}`);
        const selected = trial.zeo([
            "test",
            "--target",
            "test_named",
            "--filter",
            "passes",
            "--profile",
            "iteration",
        ]);
        succeed(selected);
        let output = selected.stdout;
        assert.ok(output.includes("PASS test_named::passes"), `${output}`);
        assert.ok(!output.includes("::fails"), `${output}`);
        const all = trial.zeo(["test", "--target", "test_named", "--profile", "iteration"]);
        assert.equal(all.status, 1, all.stderr || all.stdout);
        output = all.stdout;
        assert.ok(output.includes("PASS test_named::passes"), `${output}`);
        assert.ok(output.includes("FAIL test_named::fails"), `${output}`);
        assert.ok(output.includes("propagated Result error"), `${output}`);
        assert.ok(output.includes("main.zeo:2:16"), `${output}`);
        assert.ok(output.includes("try testing.expect(3 == 4)"), `${output}`);
        assert.ok(
            output.includes(`  stderr:
`),
            `${output}`,
        );
        assert.ok(output.includes("1 passed; 1 failed"), `${output}`);
        const missing = trial.zeo(["test", "--filter", "not-here"]);
        assert.equal(missing.status, 1, missing.stderr || missing.stdout);
        assert.ok(missing.stderr.includes("no tests matched filter"));
    },
    module_harnesses_keep_cases_isolated_and_filters_follow_edits(context) {
        const trial = initTrial(context);
        const manifest = trial.path("package.toml");
        const text = read(manifest);
        fixtureWrite(
            manifest,
            text.replaceAll(
                "manifest-version = 1",
                `manifest-version = 1
native-sources = ['src/counter.c']`,
            ),
        );
        trial.write(
            "src/counter.c",
            `static int counter;
int next(void) { return counter++; }
`,
        );
        const source = `extern C fn next() -> i32;
fn value() -> i32 { unsafe { return next(); } }
test "first" { try testing.expect(value() == 0); }
test "second" { try testing.expect(value() == 0); }
`;
        const app = trial.path("src/app/main.zeo");
        fixtureWrite(app, source);
        mkdirSync(trial.path("src/worker"), { recursive: true });
        fixtureWrite(trial.path("src/worker/main.zeo"), source);
        const run = (filter: string | undefined, summary: string, success: boolean) => {
            let args = ["test", "--target", "app", "--jobs", "2"];
            if (filter !== undefined) {
                args.push(...["--filter", filter]);
            }
            const result = trial.zeo(args);
            const output = result.stdout;
            assert.equal(
                result.status,
                success ? 0 : 1,
                `${output}
${result.stderr}`,
            );
            assert.ok(output.includes(summary), `${output}`);
            return output;
        };
        const selected = "app::main::second";
        run(selected, "1 passed; 0 failed", true);
        run(undefined, "4 passed; 0 failed", true);
        run(undefined, "4 passed; 0 failed", true);
        const generated = trial.path("build/tests/.zeo-cache/generated");
        const harnesses = listPaths(generated)
            .map((entry) => read(entry))
            .filter((code) => code.includes("ZEO_TEST_INDEX")).length;
        assert.equal(harnesses, 2);
        let output = run(selected, "1 passed; 0 failed", true);
        assert.ok(output.includes("PASS app::main::second"), `${output}`);
        assert.ok(!output.includes("::first") && !output.includes("worker::"), `${output}`);
        trial.write(
            "src/counter.c",
            `static int counter = 1;
int next(void) { return counter++; }
`,
        );
        output = run(selected, "0 passed; 1 failed", false);
        assert.ok(output.includes("FAIL app::main::second: propagated Result error"), `${output}`);
        fixtureWrite(
            app,
            source
                .replaceAll('"first" { try testing.expect(value() == 0)', '"first" { try testing.expect(1)')
                .replaceAll("value() == 0", "value() == 1"),
        );
        run(selected, "1 passed; 0 failed", true);
    },
    first_filter_respects_apple_developer_layout_with_automatic_and_explicit_selection: {
        unavailable: () =>
            process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const selected = context.exec("/usr/bin/xcode-select", ["-p"], { inheritEnv: false });
            succeed(selected);
            const developer = realpathSync(selected.stdout.trim());
            const app = dirname(dirname(developer));
            const stock =
                developer === "/Library/Developer/CommandLineTools" ||
                (developer.endsWith("/Contents/Developer") &&
                    dirname(app) === "/Applications" &&
                    extname(app) === ".app");
            for (const explicit of [false, true]) {
                const trial = initTrial(context);
                fixtureWrite(
                    trial.path("src/app/main.zeo"),
                    `test "first" { try testing.expect(true); }
test "selected" { try testing.expect(true); }
`,
                );
                const run = (args: string[], summary: string) => {
                    const result = appleTest(
                        context,
                        trial,
                        ["--profile", "debug"],
                        args,
                        undefined,
                        explicit ? developer : undefined,
                    );
                    const stdout = result.stdout;
                    assert.ok(
                        result.status === 0 && stdout.includes(summary),
                        `${stdout}
${result.stderr}`,
                    );
                };
                const images = () => captureImages(trial);
                run([], "2 passed; 0 failed");
                const full = images();
                assert.equal(full.length, 1);
                run(["--filter", "selected"], "1 passed; 0 failed");
                const filtered = images();
                assert.equal(filtered.length, stock ? 1 : 2);
                const filteredImages = new Map(filtered);
                for (const [name, image] of full) {
                    assert.deepEqual(filteredImages.get(name), image, "filter changed the full test image");
                }
                const clean = initTrial(context);
                for (const project of [trial, clean]) {
                    fixtureWrite(project.path("src/app/main.zeo"),
                        'test "first" { try testing.expect(true); }\ntest "selected" { try testing.expect(false); }\n');
                    const changed = appleTest(context, project, ["--profile", "debug"],
                        ["--filter", "selected"], undefined, explicit ? developer : undefined);
                    assert.equal(changed.status, 1, changed.stderr || changed.stdout);
                    assert.match(changed.stdout, /FAIL app::main::selected/);
                    assert.match(changed.stdout, /0 passed; 1 failed/);
                }
            }
        },
    },
    warm_filters_preserve_selection_dependent_native_flags: {
        unavailable: () =>
            process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const trial = initTrial(context);
            const manifest = trial.path("package.toml");
            const text = read(manifest);
            fixtureWrite(
                manifest,
                text.replaceAll(
                    "manifest-version = 1",
                    `manifest-version = 1
native-sources = ['src/probe.c']`,
                ),
            );
            trial.write(
                "src/probe.c",
                `static double mul_add(double a, double b, double c) { return a*b+c; }
int separate_ops(void) {
volatile double a = 0x1.0000002p0, b = 0x1.ffffffcp-1;
return mul_add(a, b, -1.0) == 0.0;
}
`,
            );
            fixtureWrite(
                trial.path("src/app/main.zeo"),
                `extern C fn separate_ops() -> i32;
test "selected native" { unsafe { try testing.expect(separate_ops() == 1); } }
test "selected control" { try testing.expect(true); }
test "other" { try testing.expect(1.0 + 1.0 > 0.0); }
`,
            );
            const run = (filter: string | undefined, counts: string, success: boolean) => {
                const result = appleTest(
                    context,
                    trial,
                    ["--jobs", "8"],
                    filter === undefined ? [] : ["--filter", filter],
                    undefined,
                    process.env["DEVELOPER_DIR"],
                );
                const stdout = result.stdout;
                assert.equal(
                    result.status,
                    success ? 0 : 1,
                    `${stdout}
${result.stderr}`,
                );
                assert.ok(stdout.includes(counts), `${stdout}`);
                if (!success) {
                    assert.ok(
                        stdout.includes("FAIL app::main::selected native: propagated Result error"),
                        `${stdout}`,
                    );
                    assert.ok(!stdout.includes("::other"), `${stdout}`);
                }
            };
            const check_filters = () => {
                run("selected native", "0 passed; 1 failed", false);
                run("selected", "1 passed; 1 failed", false);
            };
            check_filters();
            run(undefined, "3 passed; 0 failed", true);
            check_filters();
        },
    },
    warm_filters_do_not_expose_harness_dispatch_to_native_initializers: {
        unavailable: () =>
            process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const trial = initTrial(context);
            const manifest = trial.path("package.toml");
            const text = read(manifest);
            fixtureWrite(
                manifest,
                text.replaceAll(
                    "manifest-version = 1",
                    `manifest-version = 1
native-sources = ['src/probe.c']`,
                ),
            );
            trial.write(
                "src/probe.c",
                `#include <stdlib.h>
__attribute__((constructor)) static void startup(void) {
if (getenv("ZEO_TEST_INDEX")) _Exit(23);
}
`,
            );
            fixtureWrite(
                trial.path("src/app/main.zeo"),
                `test "selected" { try testing.expect(true); }
test "other" { try testing.expect(true); }
`,
            );
            const run = (args: string[], counts: string, success: boolean) => {
                const result = appleTest(context, trial, [], args, undefined, process.env["DEVELOPER_DIR"]);
                const stdout = result.stdout;
                assert.equal(
                    result.status,
                    success ? 0 : 1,
                    `${stdout}
${result.stderr}`,
                );
                assert.ok(stdout.includes(counts), `${stdout}`);
                if (!success) {
                    assert.ok(stdout.includes("runtime trap; exit 23"), `${stdout}`);
                }
            };
            run(["--filter", "selected"], "1 passed; 0 failed", true);
            run([], "0 passed; 2 failed", false);
            run(["--filter", "selected"], "1 passed; 0 failed", true);
        },
    },
    warm_filters_preserve_standalone_dispatch_with_custom_headers: {
        unavailable: () =>
            process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const trial = initTrial(context);
            trial.write(
                "include/stdlib.h",
                `#pragma clang system_header
#ifndef TEST_CUSTOM_STDLIB_H
#define TEST_CUSTOM_STDLIB_H
#include_next <stdlib.h>
static inline char *test_getenv(const char *key) { (void)key; return NULL; }
#define getenv test_getenv
#endif
`,
            );
            fixtureWrite(
                trial.path("src/app/main.zeo"),
                `test "first" { try testing.expect(true); }
test "selected" { try testing.expect(true); }
`,
            );
            const run = (args: string[], expected: string, success: boolean) => {
                const result = appleTest(
                    context,
                    trial,
                    ["--jobs", "8"],
                    args,
                    trial.path("include"),
                    process.env["DEVELOPER_DIR"],
                );
                const stdout = result.stdout;
                assert.equal(
                    result.status,
                    success ? 0 : 1,
                    `${stdout}
${result.stderr}`,
                );
                assert.ok(stdout.includes(expected), `${stdout}`);
                if (!success) {
                    assert.ok(stdout.includes("missing ZEO_TEST_INDEX"), `${stdout}`);
                }
            };
            run(["--filter", "selected"], "1 passed; 0 failed", true);
            run([], "0 passed; 2 failed", false);
            run(["--filter", "selected"], "1 passed; 0 failed", true);
        },
    },
    legacy_test_expect_remains_a_compatibility_path(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "legacy",
            `test "legacy" { intrinsic.test.expect(false); }
`,
        );
        const result = trial.zeo(["test", "--target", "test_legacy"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        const output = result.stdout;
        assert.ok(output.includes("FAIL test_legacy::legacy: assertion failed"), `${output}`);
        assert.ok(output.includes("intrinsic.test.expect(false)"), `${output}`);
    },
    fallible_named_test_reports_try_site_after_deferred_cleanup(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "fallible",
            `extern C fn putchar(code: i32) -> i32;
fn verify(value: bool) -> Result<void, i32> {
if !value { return Result.Err(7); }
return Result.Ok;
}
test "failure cleans up" {
defer { unsafe { const written = putchar(68); } }
try verify(false);
}
test "success" { try verify(true); }
`,
        );
        const result = trial.zeo(["test", "--target", "test_fallible", "--profile", "iteration"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        const output = result.stdout;
        assert.ok(output.includes("PASS test_fallible::success"), `${output}`);
        assert.ok(output.includes("FAIL test_fallible::failure cleans up"), `${output}`);
        assert.ok(output.includes("propagated Result error"), `${output}`);
        assert.ok(output.includes("main.zeo:8:1"), `${output}`);
        assert.ok(output.includes("Zeo test error code: 7"), `${output}`);
        assert.ok(
            output.includes(`  stdout:
    D`),
            `${output}`,
        );
        assert.ok(output.includes("D"), `${output}`);
    },
    direct_result_error_and_unmarked_runtime_exit_have_distinct_reports(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "reasons",
            `extern C fn exit(code: i32) -> void;
test "result error" { return Result.Err(29); }
test "runtime stop" { unsafe { exit(23); } }
`,
        );
        const result = trial.zeo(["test", "--target", "test_reasons"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        const output = result.stdout;
        assert.ok(output.includes("FAIL test_reasons::result error: propagated Result error"), `${output}`);
        assert.ok(output.includes("Zeo test error code: 29"), `${output}`);
        assert.ok(output.includes("FAIL test_reasons::runtime stop: runtime trap; exit 23"), `${output}`);
        assert.ok(output.includes("0 passed; 2 failed"), `${output}`);
    },
    report_blocks_keep_unicode_crlf_sites_and_captured_expectations(context) {
        const trial = initTrial(context);
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `fn main() -> i32 { return 0; }
`,
        );
        const implementation = trial.path("src/app/café.zeo");
        const sidecar = trial.path("src/app/café_test.zeo");
        fixtureWrite(
            implementation,
            `private fn answer() -> i32 { return 42; }
`,
        );
        fixtureWrite(
            sidecar,
            `extern C fn putchar(code: i32) -> i32;
fn compare(expected: i32, actual: i32) -> Result<void, i32> {
if expected != actual {
unsafe { const e0 = putchar(101); const e1 = putchar(120); const e2 = putchar(112); const e3 = putchar(101); const e4 = putchar(99); const e5 = putchar(116); const e6 = putchar(101); const e7 = putchar(100); const e8 = putchar(61); const want = putchar(48 + expected); const space = putchar(32); const a0 = putchar(97); const a1 = putchar(99); const a2 = putchar(116); const a3 = putchar(117); const a4 = putchar(97); const a5 = putchar(108); const a6 = putchar(61); const got = putchar(48 + actual); const newline = putchar(10); }
return Result.Err(5);
}
return Result.Ok;
}
test "passes" { try testing.expect(answer() == 42); }
test "expected actual" { try compare(2, 3); }
test "asserts" { try testing.expect(false); }
`,
        );
        const listed = trial.zeo(["test", "--list"]);
        succeed(listed);
        const listing = listed.stdout;
        assert.ok(listing.includes("app::café_test::expected actual"), `${listing}`);
        const filtered = trial.zeo(["test", "--filter", "passes"]);
        succeed(filtered);
        const filtered_output = filtered.stdout;
        assert.ok(filtered_output.includes("1 passed; 0 failed"), `${filtered_output}`);
        assert.ok(!filtered_output.includes("expected actual"), `${filtered_output}`);
        const result = trial.zeo(["test", "--filter", "café_test"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        const output = result.stdout;
        const root = realpathSync(trial.directory).replaceAll("\\", "/");
        const normalized = output
            .replaceAll("\\\\?\\", "")
            .replaceAll("\\", "/")
            .replaceAll(root, "<project>");
        const expected =
            `FAIL app::café_test::asserts: propagated Result error
` +
            `  --> <project>/src/app/café_test.zeo:11:18
` +
            `  | test "asserts" { try testing.expect(false); }
` +
            `  |                  ^
` +
            `  stderr:
` +
            `    Zeo test failure at <project>/src/app/café_test.zeo:11:18
` +
            `    Zeo test error code: 1
` +
            `FAIL app::café_test::expected actual: propagated Result error
` +
            `  --> <project>/src/app/café_test.zeo:10:26
` +
            `  | test "expected actual" { try compare(2, 3); }
` +
            `  |                          ^
` +
            `  stdout:
` +
            `    expected=2 actual=3
` +
            `  stderr:
` +
            `    Zeo test failure at <project>/src/app/café_test.zeo:10:26
` +
            `    Zeo test error code: 5
` +
            `PASS app::café_test::passes
` +
            `1 passed; 2 failed
`;
        assert.equal(normalized, expected);
        assert.ok(!output.includes("\u001b"), `${output}`);
    },
    rejects_duplicate_named_tests_before_building(context) {
        const trial = initTrial(context);
        addTest(
            trial,
            "duplicate",
            `test "same" { }
test "same" { }
`,
        );
        const result = trial.zeo(["test", "--target", "test_duplicate"]);
        assert.equal(result.status, 1, result.stderr || result.stdout);
        assert.ok(result.stderr.includes("duplicate named test 'same'"));
    },
    libraries_with_named_tests_still_require_exports(context) {
        const trial = initTrial(context);
        const manifest = trial.path("package.toml");
        const text = read(manifest);
        fixtureWrite(manifest, text.replace('kind = "executable"', 'kind = "static-library"'));
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `fn identity<T>(value: T) -> T { return move value; }
test "valid" {}
`,
        );
        for (const command of ["check", "lint", "build"]) {
            const result = trial.zeo([command, "--target", "app"]);
            const stderr = result.stderr;
            assert.equal(result.status, 1, result.stderr || result.stdout);
            assert.ok(stderr.includes("requires at least one export C function"), `${stderr}`);
        }
    },
    check_and_lint_validate_named_test_targets_and_app_entry_points(context) {
        const trial = initTrial(context);
        const app = trial.path("src/app/main.zeo");
        const smoke = trial.path("src/tests/smoke/main.zeo");
        fixtureWrite(
            app,
            `fn main() -> i32 { return 0; }
`,
        );
        fixtureWrite(
            smoke,
            `fn identity<T>(value: T) -> T { return move value; }
test "smoke" { try testing.expect(identity::<bool>(true)); }
`,
        );
        const fetched = trial.zeo(["fetch"]);
        succeed(fetched);
        const commands = [
            ["check", "--locked"],
            ["lint", "--deny-warnings"],
        ];
        for (const args of commands) {
            const result = trial.zeo(args);
            succeed(result);
        }
        fixtureWrite(
            smoke,
            `fn identity<T>(value: T) -> T { return move value; }
test "bad type" { try testing.expect(identity::<i32>(42)); }
`,
        );
        for (const args of commands) {
            const result = trial.zeo(args);
            const stderr = result.stderr;
            assert.equal(result.status, 1, result.stderr || result.stdout);
            assert.ok(stderr.includes("expected bool, found"), `${stderr}`);
            assert.ok(stderr.includes("main.zeo:2:"), `${stderr}`);
        }
        fixtureWrite(
            smoke,
            `fn main() -> i32 { return 0; }
`,
        );
        fixtureWrite(
            app,
            `test "unit test" { try testing.expect(true); }
`,
        );
        for (const args of commands) {
            const result = trial.zeo(args);
            const stderr = result.stderr;
            assert.equal(result.status, 1, result.stderr || result.stdout);
            assert.ok(stderr.includes("missing entry point"), `${stderr}`);
        }
    },
    discovers_unit_tests_in_implementation_files(context) {
        const trial = initTrial(context);
        mkdirSync(trial.path("tests"), { recursive: true });
        write(trial.path("tests/package.toml"), "invalid manifest");
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `private fn answer() -> i32 { return 42; }
fn main() -> i32 { return answer(); }
test "calls private helper" { try testing.expect(answer() == 42); }
`,
        );
        const listed = trial.zeo(["test", "--list"]);
        succeed(listed);
        const listing = listed.stdout;
        assert.ok(listing.includes("app::main::calls private helper"), `${listing}`);
        const result = trial.zeo(["test", "--filter", "calls private helper"]);
        succeed(result);
        assert.ok(result.stdout.includes("1 passed; 0 failed"));
        const build = trial.zeo(["build", "package.toml", "-o", "build/app", "--target", "app"]);
        succeed(build);
    },
    discovers_tests_in_imported_modules_and_checks_their_bodies(context) {
        const trial = initTrial(context);
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `use app.math as math;
fn main() -> i32 { return math.answer(); }
`,
        );
        const moduleIndex = trial.path("src/app/math/answer.zeo");
        fixtureWrite(
            moduleIndex,
            `pub fn answer() -> i32 { return 42; }
private fn secret() -> i32 { return 7; }
test "private imported module" { try testing.expect(secret() == 7); }
`,
        );
        const listed = trial.zeo(["test", "--list"]);
        succeed(listed);
        assert.ok(listed.stdout.includes("app::math::answer::private imported module"));
        const result = trial.zeo(["test", "--filter", "private imported module"]);
        succeed(result);
        fixtureWrite(
            moduleIndex,
            `pub fn answer() -> i32 { return 42; }
test "bad body" { try testing.expect(42); }
`,
        );
        const checked = trial.zeo(["check", "package.toml", "--target", "app"]);
        assert.equal(checked.status, 1, checked.stderr || checked.stdout);
        assert.ok(checked.stderr.includes("expected bool, found"));
    },
    discovers_paired_sibling_tests_without_building_them_normally(context) {
        const trial = initTrial(context);
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `private fn answer() -> i32 { return 42; }
fn main() -> i32 { return answer(); }
`,
        );
        fixtureWrite(
            trial.path("src/app/main_test.zeo"),
            `test "sibling case" { try testing.expect(answer() == 42); }
`,
        );
        let listed = trial.zeo(["test", "--list"]);
        succeed(listed);
        assert.ok(listed.stdout.includes("app::main_test::sibling case"));
        const result = trial.zeo(["test", "--filter", "sibling case"]);
        succeed(result);
        let build = trial.zeo(["build", "package.toml", "-o", "build/app", "--target", "app"]);
        succeed(build);
        const sidecar = trial.path("src/app/main_test.zeo");
        fixtureWrite(
            sidecar,
            `test "bad body" { try testing.expect(42); }
`,
        );
        const checked = trial.zeo(["check", "package.toml", "--target", "app"]);
        assert.equal(checked.status, 1, checked.stderr || checked.stdout);
        assert.ok(checked.stderr.includes("expected bool, found"));
        build = trial.zeo(["build", "package.toml", "-o", "build/app", "--target", "app"]);
        succeed(build);
        renameSync(sidecar, trial.path("src/app/missing_test.zeo"));
        listed = trial.zeo(["test", "--list"]);
        assert.equal(listed.status, 1, listed.stderr || listed.stdout);
        const error = listed.stderr;
        assert.ok(error.includes("missing_test.zeo"), `${error}`);
        assert.ok(error.includes("missing.zeo"), `${error}`);
    },
    sibling_private_access_stays_with_its_exact_implementation_file(context) {
        const trial = initTrial(context);
        fixtureWrite(
            trial.path("src/app/main.zeo"),
            `private struct Secret { private value: i32 }
private fn secret() -> i32 { return 42; }
fn main() -> i32 { return 0; }
`,
        );
        fixtureWrite(
            trial.path("src/app/other.zeo"),
            `private fn other_secret() -> i32 { return 7; }
`,
        );
        const sidecar = trial.path("src/app/main_test.zeo");
        fixtureWrite(
            sidecar,
            `test "paired private" { const item = Secret { value: secret() }; try testing.expect(item.value == 42); }
`,
        );
        const run = trial.zeo(["test", "--filter", "paired private"]);
        succeed(run);
        fixtureWrite(
            sidecar,
            `test "unpaired private" { try testing.expect(other_secret() == 7); }
`,
        );
        let checked = trial.zeo(["check", "package.toml", "--target", "app"]);
        assert.equal(checked.status, 1, checked.stderr || checked.stdout);
        let error = checked.stderr;
        assert.ok(error.includes("not visible"), `${error}`);
        assert.ok(error.includes("other.zeo"), `${error}`);
        assert.ok(error.includes("paired _test.zeo"), `${error}`);
        fixtureWrite(
            trial.path("src/app/other.zeo"),
            `private struct OtherSecret { pub value: i32 }
`,
        );
        fixtureWrite(
            sidecar,
            `test "unpaired type" { const item = OtherSecret { value: 7 }; try testing.expect(item.value == 7); }
`,
        );
        checked = trial.zeo(["check", "package.toml", "--target", "app"]);
        assert.equal(checked.status, 1, checked.stderr || checked.stdout);
        error = checked.stderr;
        assert.ok(error.includes("not visible"), `${error}`);
        assert.ok(error.includes("other.zeo"), `${error}`);
        fixtureWrite(
            trial.path("src/app/other.zeo"),
            `pub struct OtherSecret { private value: i32 }
fn make_other() -> OtherSecret { return OtherSecret { value: 7 }; }
`,
        );
        fixtureWrite(
            sidecar,
            `test "unpaired field" { const item = make_other(); try testing.expect(item.value == 7); }
`,
        );
        checked = trial.zeo(["check", "package.toml", "--target", "app"]);
        assert.equal(checked.status, 1, checked.stderr || checked.stdout);
        error = checked.stderr;
        assert.ok(error.includes("private field declared here"), `${error}`);
        assert.ok(error.includes("other.zeo"), `${error}`);
        mkdirSync(trial.path("src/app/helper"), { recursive: true });
        fixtureWrite(
            trial.path("src/app/helper/api.zeo"),
            `private fn dependency_secret() -> i32 { return 7; }
`,
        );
        fixtureWrite(
            sidecar,
            `use app.helper as helper;
test "imported private" { try testing.expect(helper.dependency_secret() == 7); }
`,
        );
        checked = trial.zeo(["check", "package.toml", "--target", "app"]);
        assert.equal(checked.status, 1, checked.stderr || checked.stdout);
        error = checked.stderr;
        assert.ok(error.includes("not visible"), `${error}`);
        assert.ok(error.includes("api.zeo"), `${error}`);
    },
};
