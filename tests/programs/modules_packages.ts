import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, unlinkSync } from "node:fs";
import { basename, extname, join } from "node:path";
import { cCompiler, isMsvc, lines, read, reject, splitOnce, succeed, write, type Suite } from "./support.ts";

export const cases: Suite = {
    resolves_locked_package_namespaces_without_root_sources(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "app/package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies.dep]
path = '../dep'
[dependencies.remote]
registry = 'team'
package = 'codec'
version = '1.0.0'
`,
        );
        const app = workspace.write(
            "app/src/main.zeo",
            "use dep; use remote as external; fn read(value: dep.tools.math.Value) -> i32 { return value.number; } fn main() -> i32 { return read(dep.tools.math.make()) + dep.tools.math.ready(dep.tools.math.State.Ready) + external.tools.offset.get(); } test \"namespace assertion\" { try dep.testing.expect(true); }",
        );
        workspace.write(
            "dep/package.toml",
            `manifest-version = 1
[package]
name = 'dep'
version = '0.1.0'
source-root = 'src'
`,
        );
        workspace.write(
            "dep/src/tools/math/math.zeo",
            "pub struct Value { pub number: i32 } pub enum State { Ready } pub fn ready(value: State) -> i32 { match value { State.Ready => { return 1; } } } pub fn make() -> Value { return Value { number: 42 }; } private fn hidden() -> i32 { return 7; }",
        );
        workspace.write(
            "dep/src/testing/testing.zeo",
            "pub fn expect(condition: bool) -> Result<void, i32> { if !condition { return Result.Err(1); } return Result.Ok; }",
        );
        workspace.write("dep/src/tools/missing/readme.txt", "empty module");
        workspace.write(
            "packages/team/codec/1.0.0/package.toml",
            `manifest-version = 1
[package]
name = 'codec'
version = '1.0.0'
source-root = 'src'
`,
        );
        workspace.write(
            "packages/team/codec/1.0.0/src/tools/offset/offset.zeo",
            "pub fn get() -> i32 { return 0; }",
        );
        const packageCache = workspace.path("packages");
        const run = (command: string) => {
            return context.zeo([command, manifest, "--locked", "--package-cache", packageCache]);
        };
        const lock = context.zeo(["lock", manifest, "--package-cache", packageCache]);
        succeed(lock);
        const check = run("check");
        succeed(check);
        const build = context.zeo(["build", manifest, "-o", workspace.executable(), "--target", "app", "--locked", "--package-cache", packageCache]);
        succeed(build);
        assert.equal(workspace.runExe().status, 43);
        const test = context.zeo(["test", manifest, "--filter", "namespace assertion", "--locked", "--package-cache", packageCache]);
        succeed(test);
        for (const [call, expected] of [
            ["dep.tools.math.hidden()", "not visible"],
            [
                "dep.tools.missing.make()",
                "unknown function 'dep.tools.missing.make'",
            ],
            ["dep.tools.math.absent()", "unknown function"],
        ]) {
            write(
                app,
                `use dep; fn main() -> i32 { return ${call}; }`,
            );
            const check = run("check");
            const stderr = check.stderr;
            assert.ok(check.status !== 0 && stderr.includes(expected), `${call}: ${stderr}`);
            assert.ok(stderr.includes("main.zeo"), `${stderr}`);
        }
    },

    resolves_explicit_self_package_namespace(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'zeo-core'
version = '0.1.0'
source-root = 'src'
namespace = 'core'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        workspace.write(
            "src/app/main.zeo",
            "use core; fn main() -> i32 { const data = b\"X\"; const byte: u8 = 128; if core.text.is_ascii(\"X\") && core.num.trailing_zeros(byte) == 7 && core.mem.cmp(data, data) == 0 { return core.testing.answer(); } return 0; }",
        );
        workspace.write(
            "src/testing/testing.zeo",
            "pub fn answer() -> i32 { return 42; }",
        );
        const output = context.zeo(["lock", manifest]);
        succeed(output);
        const build = context.zeo(["build", manifest, "-o", workspace.executable()]);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    source_files_can_import_aliased_compiler_intrinsics(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            "use intrinsic as primitives; fn main() -> i32 { const data = b\"X\"; if primitives.mem.len(data) == 1 { return 42; } return 0; }",
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    missing_std_explains_the_hosted_and_portable_dependencies(context) {
        const workspace = context.workspace();
        let input = workspace.source("use std as library; fn main() -> i32 { return 0; }");
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        workspace.write(
            "src/app/main.zeo",
            "use std.num; fn main() -> i32 { return 0; }",
        );
        for (const source of [input, manifest]) {
            const check = context.zeo(["check", source]);
            const diagnostic = check.stderr;
            reject(check);
            assert.ok(diagnostic.includes("zeo-std")
                    && diagnostic.includes("zeo-core")
                    && diagnostic.includes("E0204"), `${diagnostic}`);
        }
        input = workspace.source("use intrinsic.unknown; fn main() -> i32 { return 0; }");
        const check = context.zeo(["check", input]);
        reject(check);
        assert.ok(check.stderr.includes("unknown compiler intrinsic family"));
    },

    resolves_library_api_and_intrinsics_through_a_std_dependency_alias(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "app/package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
[dependencies]
std = {path = '../stdlib'}
`,
        );
        workspace.write(
            "stdlib/package.toml",
            `manifest-version = 1
[package]
name = 'zeo-std'
version = '0.1.0'
source-root = 'src'
namespace = 'std'
`,
        );
        workspace.write(
            "stdlib/src/testing/testing.zeo",
            "pub fn answer() -> i32 { return 41; }",
        );
        workspace.write("app/src/app/main.zeo", "use std as lib; fn main() -> i32 { return lib.num.wrapping_add(lib.testing.answer(), 1); }");
        const lock = context.zeo(["lock", manifest]);
        succeed(lock);
        const build = workspace.buildProgram(manifest);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    qualified_intrinsics_ignore_local_namespace_names(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            "use intrinsic; fn main() -> i32 { const text = \"abc\"; const view = intrinsic.text.bytes(text); if intrinsic.mem.len(view) == 3 { return 42; } return 1; }",
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    intrinsic_namespaces_require_an_explicit_import(context) {
        const workspace = context.workspace();
        let source = workspace.path("input.zeo");
        write(
            source,
            "fn main() -> i32 { const data = b\"X\"; if mem.len(data) == 1 { return 42; } return 0; }",
        );
        let build = workspace.buildProgram(source);
        reject(build);
        assert.ok(build.stderr.includes("unqualified intrinsic namespace 'mem'"), build.stderr);

        write(
            source,
            "use intrinsic; fn main() -> i32 { const rounded = intrinsic.num.round(i32, 2.5, num.nearest_even); return 0; }",
        );
        build = workspace.buildProgram(source);
        reject(build);
        assert.ok(build.stderr.includes("unqualified intrinsic namespace 'num'"), build.stderr);

        source = workspace.source(
            "use intrinsic.mem as memory; fn main() -> i32 { const data = b\"X\"; if memory.len(data) == 1 { return 42; } return 0; }",
        );
        build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    rejects_every_unqualified_intrinsic_namespace(context) {
        const workspace = context.workspace();
        const source = workspace.path("input.zeo");
        for (const namespace of [
            "mem",
            "num",
            "arena",
            "region",
            "storage",
            "text",
            "atomic",
            "cell",
            "cpu",
            "thread",
            "cancel",
            "task",
            "view",
            "ffi",
            "ownership",
            "closure",
            "comptime",
            "test",
        ]) {
            write(
                source,
                `fn main() -> i32 { ${namespace}.invalid(); return 0; }`,
            );
            const build = workspace.buildProgram(source);
            const error = build.stderr;
            reject(build);
            assert.ok(error.includes(`unqualified intrinsic namespace '${namespace}'`), `${namespace}: ${error}`);
        }
    },

    package_aliases_named_std_do_not_claim_intrinsics(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "app/package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
std = { path = '../fake' }
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        workspace.write(
            "fake/package.toml",
            `manifest-version = 1
[package]
name = 'fake-std'
version = '0.1.0'
source-root = 'src'
`,
        );
        workspace.write(
            "fake/src/mem/mem.zeo",
            "pub fn len(value: i32) -> i32 { return value + 1; }",
        );
        workspace.write(
            "app/src/app/main.zeo",
            "use std; fn main() -> i32 { return std.mem.len(41); }",
        );
        const lock = context.zeo(["lock", manifest]);
        succeed(lock);
        const build = workspace.buildProgram(manifest);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    builds_locked_versions_and_editable_dependencies(context) {
        const workspace = context.workspace();
        const root = workspace.write("app/package.toml", `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies]
old = { registry = 'team', package = 'codec', version = '1.0.0' }
latest = { registry = 'team', package = 'codec', version = '2.0.0' }
local = { path = '../local' }
`);
        workspace.write("app/src/main.zeo", "use old; use latest; use local; fn main() -> i32 { if old.value() == 1 && latest.value() == 2 { return local.answer(); } return 0; }");
        workspace.write(
            "local/package.toml",
            `manifest-version = 1
[package]
name = 'local'
version = '0.1.0'
source-root = 'src'
`,
        );
        workspace.write(
            "local/src/local.zeo",
            "pub fn answer() -> i32 { return 42; }",
        );
        for (const [version, value] of [["1.0.0", 1], ["2.0.0", 2]]) {
            workspace.write(`packages/team/codec/${version}/package.toml`, `manifest-version = 1
[package]
name = 'codec'
version = '${version}'
source-root = 'src'
`);
            workspace.write(
                `packages/team/codec/${version}/src/codec.zeo`,
                `pub fn value() -> i32 { return ${value}; }`,
            );
        }
        const packageCache = workspace.path("packages");
        workspace.write(
            "packages/team/codec/1.0.0/src/assets.zeo/metadata.txt",
            "data",
        );
        const lock = context.zeo(["lock", root, "--package-cache", packageCache]);
        succeed(lock);
        const lockPath = workspace.path("app/package.lock");
        const locked = readFileSync(lockPath);
        const build = () => {
            return context.zeo(["build", root, "-o", workspace.executable(), "--package-cache", packageCache, "--locked", "--explain"]);
        };
        const first = build();
        succeed(first);
        assert.equal(workspace.runExe().status, 42);
        workspace.write(
            "local/src/local.zeo",
            "pub fn answer() -> i32 { return 43; }",
        );
        const edited = build();
        succeed(edited);
        const reasons = edited.stderr;
        if (!reasons.includes("reuse disabled")) {
            assert.ok(lines(reasons)
                    .some((line) => line.includes("object ") && line.includes("/main.zeo: reused")), `${reasons}`);
        }
        assert.equal(workspace.runExe().status, 43);
        assert.deepEqual(readFileSync(lockPath), locked);
        workspace.write(
            "packages/team/codec/2.0.0/src/codec.zeo",
            "pub fn value() -> i32 { return 99; }",
        );
        const tampered = build();
        reject(tampered);
        assert.ok(tampered.stderr.includes("integrity"));
        assert.deepEqual(readFileSync(lockPath), locked);
        unlinkSync(workspace.path("packages/team/codec/1.0.0/package.toml"));
        const missing = build();
        reject(missing);
        assert.ok(missing.stderr.includes("missing locked package"));
    },

    rejects_package_cycles_and_stale_alias_resolution(context) {
        const workspace = context.workspace();
        const base = `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
`;
        const manifest = workspace.write(
            "app/package.toml",
            `${base}[dependencies]
support = { path = '../support' }
`,
        );
        workspace.write(
            "app/src/main.zeo",
            "use support; fn main() -> i32 { return support.answer(); }",
        );
        const support = `manifest-version = 1
[package]
name = 'support'
version = '0.1.0'
source-root = 'src'
`;
        workspace.write(
            "support/package.toml",
            `${support}[dependencies]
app = { path = '../app' }
`,
        );
        workspace.write(
            "support/src/support.zeo",
            "use app; pub fn answer() -> i32 { return 42; }",
        );
        const lock = () => {
            return context.zeo(["lock", manifest]);
        };
        const cycle = lock();
        reject(cycle);
        assert.ok(cycle.stderr.includes("cross-package dependency/import cycle"));
        assert.ok(!existsSync(workspace.path("app/package.lock")));
        workspace.write("support/package.toml", support);
        workspace.write(
            "support/src/support.zeo",
            "pub fn answer() -> i32 { return 42; }",
        );
        const result = lock();
        succeed(result);
        const original = readFileSync(workspace.path("app/package.lock"));
        workspace.write(
            "app/package.toml",
            `${base}[dependencies]
renamed = { path = '../support' }
`,
        );
        const stale = workspace.buildProgram(manifest);
        reject(stale);
        assert.ok(stale.stderr.includes("differs from the lockfile"));
        assert.deepEqual(readFileSync(workspace.path("app/package.lock")), original);
        unlinkSync(workspace.path("app/package.lock"));
        const missing = workspace.buildProgram(manifest);
        reject(missing);
        assert.ok(missing.stderr.includes("missing lockfile"));
    },

    builds_manifest_profiles_and_preserves_safety(context) {
        const workspace = context.workspace();
        const manifest = workspace.write("package.toml", `manifest-version = 1
[package]
name = 'sample'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`);
        workspace.write(
            "src/app/main.zeo",
            "use math; fn main() -> i32 { return math.answer(); }",
        );
        workspace.write("src/math/math.zeo", "pub fn answer() -> i32 { return 42; }");
        for (const profile of ["debug", "iteration", "shipping"]) {
            const result = context.zeo(["build", manifest, "-o", workspace.executable(), "--target", "app", "--profile", profile, "--explain"]);
            succeed(result);
            const reason = result.stderr;
            assert.ok(reason.includes(`profile: ${profile}`), `${reason}`);
            if (profile !== "debug") {
                assert.ok(reason.includes("profile changed"), `${reason}`);
            }
            assert.equal(workspace.runExe().status, 42);
        }
        workspace.write(
            "src/math/math.zeo",
            "pub fn answer() -> i32 { return true; }",
        );
        for (const profile of ["debug", "iteration", "shipping"]) {
            const result = context.zeo(["build", manifest, "-o", workspace.executable(), "--target", "app", "--profile", profile], { env: { "PATH": "" } });
            const diagnostic = result.stderr;
            reject(result);
            assert.ok(diagnostic.includes("math.zeo:1:") && diagnostic.includes("expected i32, found bool"), `${diagnostic}`);
        }
        workspace.write("package.toml", `manifest-version = 99
[package]
name = 'sample'
version = '0.1.0'
source-root = 'src'
`);
        const invalid = workspace.buildProgram(manifest);
        reject(invalid);
        assert.ok(invalid.stderr.includes("unsupported manifest-version"));
    },

    rejects_unsupported_or_conflicting_build_configuration(context) {
        const workspace = context.workspace();
        const base = `manifest-version = 1
[package]
name = 'sample'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`;
        for (const [extra, expected] of [
            [`[profiles.iteration]
lto = 'auto'
`, "lto must be 'off'"],
            [
                `[profiles.iteration]
cross-unit-inlining = 'allowed'
`,
                "requires cross-unit-inlining",
            ],
            [`[profiles.debug]
safety = false
`, "unknown field"],
            ["[profiles.turbo]\n", "unknown profile"],
            [`[targets.app]
kind = 'executable'
`, "duplicate key"],
        ]) {
            const manifest = workspace.write("package.toml", `${base}${extra}`);
            const output = workspace.buildProgram(manifest);
            const error = output.stderr;
            reject(output);
            assert.ok(error.includes(expected), `${error}`);
            assert.ok(error.includes("package.toml"), `${error}`);
        }
    },

    builds_directory_modules_with_mutual_references_and_public_imports(context) {
        const workspace = context.workspace();
        workspace.write("app/notes.txt", "This is not a Zeo source file.");
        workspace.write("app/main.zeo", "use math as calc; fn main() -> i32 { return first(calc.enabled()); } fn second() -> i32 { return 42; }");
        workspace.write("app/helpers.zeo", "fn first(ok: bool) -> i32 { if ok { return second(); } return hidden(); } private fn hidden() -> i32 { return 1; }");
        workspace.write(
            "app/math/flags.zeo",
            "pub fn enabled() -> bool { return true; }",
        );
        const build = workspace.buildProgram(workspace.path("app"));
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    rejects_module_visibility_violations_and_import_cycles(context) {
        const cases = [
            [
                "fn main() -> i32 { return secret(); }",
                "private fn secret() -> i32 { return 42; }",
                "",
                "not visible",
            ],
            [
                "use lib; fn main() -> i32 { return lib.secret(); }",
                "",
                "fn secret() -> i32 { return 42; }",
                "not visible",
            ],
            [
                "use lib; fn main() -> i32 { return lib.secret(); }",
                "",
                "private fn secret() -> i32 { return 42; }",
                "not visible",
            ],
            [
                "use lib; fn main() -> i32 { return 0; }",
                "",
                "use other; pub fn secret() -> i32 { return 42; }",
                "module import cycle",
            ],
            [
                "fn main() -> i32 { return 0; }",
                "fn main() -> i32 { return 1; }",
                "",
                "duplicate function",
            ],
            [
                "use lib; use lib; fn main() -> i32 { return 0; }",
                "",
                "pub fn secret() -> i32 { return 42; }",
                "duplicate import alias",
            ],
        ];
        for (const [main, helper, lib, expected] of cases) {
            const workspace = context.workspace();
            workspace.write("app/main.zeo", main);
            workspace.write("app/helper.zeo", helper);
            workspace.write("app/lib/lib.zeo", lib);
            workspace.write("app/other/other.zeo", "use lib; fn ignored() -> void {}");
            const result = context.zeo(["build", workspace.path("app"), "-o", workspace.executable()], { env: { "CC": workspace.path("missing-compiler") } });
            reject(result);
            const diagnostic = result.stderr;
            assert.ok(diagnostic.includes(expected), `${diagnostic}`);
            assert.ok(diagnostic.includes(".zeo:1:"), `${diagnostic}`);
            if (expected === "not visible" || expected === "duplicate function") {
                assert.ok(diagnostic.includes("declared here"), `${diagnostic}`);
                const related = lib === "" ? "helper.zeo:1:" : "lib.zeo:1:";
                assert.ok(diagnostic.includes(related), `${diagnostic}`);
            }
        }
    },

    emits_stable_separate_c_units_for_directory_modules(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
        workspace.write("app/helper.zeo", "fn answer() -> i32 { return 42; }");
        const emit = (output: string) => {
            const directory = workspace.path(output);
            const result = context.zeo(["emit-c", workspace.path("app"), "-o", directory], { env: { "CC": "" } });
            succeed(result);
            return readdirSync(directory).sort().map(name => join(directory, name));
        };
        const before = emit("before");
        assert.equal(before.length, 2);
        const caller = before.find(path => read(path).includes("int main(void)"));
        assert.ok(caller, "emit-c produced no main translation unit");
        const callerCode = read(caller);
        // Every generated body line must refer to a real source line. These inputs
        // each contain one line; the synthetic C entry wrapper has separate blame.
        let mappedLine = 0;
        let mappedSource = "";
        for (const line of lines(callerCode)) {
            if (line.startsWith("#line ")) {
                const [number, source] = splitOnce(line.slice("#line ".length), " ");
                mappedLine = Number(number);
                assert.ok(Number.isSafeInteger(mappedLine) && mappedLine >= 0, line);
                mappedSource = source;
            } else if (mappedLine !== 0) {
                if (line.startsWith("int main(") || line.startsWith("int zeo_process_argc = ")) {
                    assert.ok(mappedSource.includes("<zeo-generated>"));
                } else {
                    assert.equal(mappedLine, 1, `generated code blames a nonexistent Zeo line: ${line}`);
                    assert.ok(mappedSource.includes("main.zeo"));
                }
                mappedLine += 1;
            }
        }
        workspace.write(
            "app/helper.zeo",
            "private fn unrelated() -> void {} fn answer() -> i32 { return 43; }",
        );
        const after = emit("after");
        assert.equal(read(join(workspace.path("after"), basename(caller))), callerCode);
        // Independently compile every unit, then link; this cannot pass with an
        // amalgamation or declarations that depend on another unit's include order.
        const compiler = cCompiler();
        const msvc = isMsvc(compiler);
        const objects = [];
        for (const path of after) {
            const object = path.slice(0, -extname(path).length) + ".obj";
            const args = msvc
                ? ["/nologo", "/std:c17", "/TC", "/c", `/Fo${object}`]
                : ["-std=c17", "-pedantic-errors", "-c", "-o", object];
            succeed(context.exec(compiler, [...args, path], { cwd: workspace.directory }));
            objects.push(object);
        }
        const link = msvc ? ["/nologo", `/Fe${workspace.executable()}`] : ["-o", workspace.executable()];
        succeed(context.exec(compiler, [...link, ...objects], { cwd: workspace.directory }));
        assert.equal(workspace.runExe().status, 43);
    },

    explicit_cross_unit_inlining_emits_static_inline_and_preserves_private_reuse(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
`,
        );
        const mathSource = (innerVal: number, inlineKw: string, stepBias: number, privVal: number) => `static OFFSET: i32 = 1;
pub struct Vec2 { pub x: i32, pub y: i32 }
impl Vec2 {
pub inline fn dot(self: &Self, ox: i32, oy: i32) -> i32 {
return self.x * ox + self.y * oy;
}
}
private inline fn inner_bias(v: i32) -> i32 {
return v + ${innerVal};
}
private fn helper_scale(v: i32) -> i32 {
return v * 2;
}
pub ${inlineKw}fn fma_step(acc: i32, x: i32, y: i32) -> i32 {
return acc + helper_scale(inner_bias(x + y) + ${stepBias}) + OFFSET;
}
private fn unrelated_private() -> i32 {
return ${privVal};
}
pub fn non_inline_val() -> i32 {
return unrelated_private();
}
`;
        workspace.write("src/math/math.zeo", mathSource(1, "inline ", 0, 10));
        workspace.write(
            "src/other/other.zeo",
            "pub fn value() -> i32 { return 7; }\n",
        );
        workspace.write(
            "src/main.zeo",
            `use math;
use other;
fn main() -> i32 {
const v = math.Vec2 { x: 2, y: 3 };
return math.fma_step(v.dot(4, 5), 1, 2) + math.non_inline_val() - other.value();
}
`,
        );
        // Initial check:
        // dot = 2*4 + 3*5 = 23
        // inner_bias(1+2) = 4, helper_scale(4 + 0) = 8, fma_step = 23 + 8 + 1 = 32
        // + 10 - 7 = 35
        const cOut = workspace.path("emitted");
        const emit = context.zeo(["emit-c", manifest, "-o", cOut, "--profile", "iteration"]);
        succeed(emit);
        let mainC = "";
        for (const entry of readdirSync(cOut)) {
            const path = join(cOut, entry);
            const text = read(path);
            if (text.includes("int main(")) {
                mainC = text;
                break;
            }
        }
        assert.ok(mainC.includes("static inline"), `${mainC}`);
        assert.ok(mainC.includes("__inline("), `${mainC}`);

        const cache = workspace.path("cache");
        const exe = workspace.executable();
        const runBuild = () => {
            return context.zeo(["build", manifest, "-o", exe, "--cache-dir", cache, "--profile", "iteration", "--explain"]);
        };
        const cold = runBuild();
        succeed(cold);
        assert.equal(workspace.runExe().status, 35);

        const warm = runBuild();
        succeed(warm);
        const warmLog = warm.stderr;
        assert.ok(warmLog.includes(":/main.zeo: reused"), `${warmLog}`);
        assert.ok(warmLog.includes("math/math.zeo: reused"), `${warmLog}`);
        assert.ok(warmLog.includes("other/other.zeo: reused"), `${warmLog}`);

        // Ordinary non-inline private body edit below inline fns preserves caller reuse.
        workspace.write("src/math/math.zeo", mathSource(1, "inline ", 0, 17));
        const privEdit = runBuild();
        succeed(privEdit);
        const privLog = privEdit.stderr;
        assert.ok(privLog.includes("math/math.zeo: compiled;"), `${privLog}`);
        assert.ok(privLog.includes(":/main.zeo: reused"), `${privLog}`);
        assert.ok(privLog.includes("other/other.zeo: reused"), `${privLog}`);
        assert.equal(workspace.runExe().status, 42);

        // Editing direct inline callee body invalidates and recompiles affected caller.
        workspace.write("src/math/math.zeo", mathSource(1, "inline ", 2, 17));
        const inlineEdit = runBuild();
        succeed(inlineEdit);
        const inlineLog = inlineEdit.stderr;
        assert.ok(inlineLog.includes("math/math.zeo: compiled;"), `${inlineLog}`);
        assert.ok(inlineLog.includes(":/main.zeo: compiled;"), `${inlineLog}`);
        assert.ok(inlineLog.includes("other/other.zeo: reused"), `${inlineLog}`);
        assert.equal(workspace.runExe().status, 46);

        // Editing transitive private inline callee body also invalidates caller.
        workspace.write("src/math/math.zeo", mathSource(3, "inline ", 2, 17));
        const transitiveEdit = runBuild();
        succeed(transitiveEdit);
        const transLog = transitiveEdit.stderr;
        assert.ok(transLog.includes(":/main.zeo: compiled;"), `${transLog}`);
        assert.ok(transLog.includes("other/other.zeo: reused"), `${transLog}`);
        assert.equal(workspace.runExe().status, 50);

        // Removing `inline` drops `__inline` emission and still builds and runs cleanly.
        workspace.write("src/math/math.zeo", mathSource(3, "", 2, 17));
        const removed = runBuild();
        succeed(removed);
        const remLog = removed.stderr;
        assert.ok(remLog.includes(":/main.zeo: compiled;"), `${remLog}`);
        assert.equal(workspace.runExe().status, 50);
    },

    explicit_inlining_supports_generic_specializations_across_separate_units(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
`,
        );
        const genSource = (bias: number) => `pub struct Boxed<T> { pub value: T }
impl<T> Boxed<T> {
pub inline fn bump(self: &Self, delta: i32) -> i32 {
return delta + ${bias};
}
}
pub inline fn mix_generic<T>(x: &Boxed<T>, d: i32) -> i32 {
return x.bump(d) * 2;
}
pub fn plain_generic<T>(unused: &Boxed<T>, v: i32) -> i32 {
return v + 4;
}
`;
        workspace.write("src/gen/gen.zeo", genSource(5));
        workspace.write(
            "src/other/other.zeo",
            `use gen;
pub fn compute() -> i32 { const b = gen.Boxed::<u32> { value: 9 }; return gen.plain_generic::<u32>(&b, 6); }
`,
        );
        workspace.write(
            "src/main.zeo",
            `use gen;
use other;
fn main() -> i32 { const b = gen.Boxed::<i32> { value: 1 }; return gen.mix_generic::<i32>(&b, 11) + other.compute(); }
`,
        );
        // mix_generic(b, 11) = (11 + 5) * 2 = 32; other.compute() = 6 + 4 = 10 -> 42
        const cOut = workspace.path("emitted");
        const emit = context.zeo(["emit-c", manifest, "-o", cOut, "--profile", "iteration"]);
        succeed(emit);
        let mainC = "";
        let otherC = "";
        for (const entry of readdirSync(cOut)) {
            const path = join(cOut, entry);
            const text = read(path);
            if (text.includes("int main(")) {
                mainC = text;
            } else if (entry.includes("other")) {
                otherC = text;
            }
        }
        assert.ok(mainC.includes("static inline"), `${mainC}`);
        assert.ok(mainC.includes("__inline("), `${mainC}`);
        assert.ok(!otherC.includes("static inline"), `${otherC}`);

        const cache = workspace.path("cache");
        const exe = workspace.executable();
        const runBuild = () => {
            return context.zeo(["build", manifest, "-o", exe, "--cache-dir", cache, "--profile", "iteration", "--explain"]);
        };
        const cold = runBuild();
        succeed(cold);
        assert.equal(workspace.runExe().status, 42);

        const warm = runBuild();
        succeed(warm);
        const warmLog = warm.stderr;
        assert.ok(warmLog.includes(":/main.zeo: reused"), `${warmLog}`);
        assert.ok(warmLog.includes("other/other.zeo: reused"), `${warmLog}`);

        workspace.write("src/gen/gen.zeo", genSource(7));
        const edited = runBuild();
        succeed(edited);
        const editLog = edited.stderr;
        assert.ok(editLog.includes(":/main.zeo: compiled;"), `${editLog}`);
        assert.ok(editLog.includes("other/other.zeo: reused"), `${editLog}`);
        assert.equal(workspace.runExe().status, 46);
    },

    explicit_inlining_handles_function_pointers_recursion_tail_return_and_identifier(context) {
        const workspace = context.workspace();
        const manifest = workspace.write(
            "package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
`,
        );
        workspace.write(
            "src/ops/ops.zeo",
            `pub interface Adjust {
fn adjust(self: &Self, x: i32) -> i32;
}
pub struct Adder { pub k: i32 }
impl Adjust for Adder {
inline fn adjust(self: &Self, x: i32) -> i32 {
return self.k + x;
}
}
pub inline fn add_k(x: i32) -> i32 {
return x + 10;
}
pub inline fn rec_sum(n: i32) -> i32 {
if n <= 0 { return 0; }
return n + rec_sum(n - 1);
}
pub inline fn via_tail(x: i32) -> i32 {
tail return add_k(x);
}
`,
        );
        workspace.write(
            "src/main.zeo",
            `use ops;
use intrinsic;
fn tail_caller(x: i32) -> i32 {
tail return ops.add_k(x);
}
fn apply_view(v: View<ops.Adjust>, x: i32) -> i32 {
return v.adjust(x);
}
fn main() -> i32 {
const inline: i32 = 2;
const a = ops.add_k(1);
const b = ops.rec_sum(4);
const c = tail_caller(2);
const d = ops.via_tail(0);
const adder = ops.Adder { k: 3 };
const e = apply_view(dyn ops.Adjust(&adder), 2);
const cl = closure [] ops.add_k;
const f = intrinsic.closure.call(cl, 0);
// 2 + 11 + 10 + 12 + 10 + 5 + 10 = 60; 60 - 18 = 42
return inline + a + b + c + d + e + f - 18;
}
`,
        );
        const exe = workspace.executable();
        const ok = context.zeo(["build", manifest, "-o", exe, "--profile", "iteration"]);
        succeed(ok);
        assert.equal(workspace.runExe().status, 42);
    },

    rejects_invalid_inline_combinations(context) {
        const workspace = context.workspace();
        const invalid = [
            [
                "extern C inline fn bad_extern() -> i32; fn main() -> i32 { return 0; }",
                "inline cannot be used on extern C declarations",
            ],
            [
                "export C inline fn bad_export() -> i32 { return 1; } fn main() -> i32 { return 0; }",
                "inline cannot be used on export C declarations",
            ],
            [
                "inline async fn bad_async() -> i32 { return 1; } fn main() -> i32 { return 0; }",
                "inline cannot be used on async functions",
            ],
            [
                "interface BadIface { inline fn req(self: &Self) -> i32; } fn main() -> i32 { return 0; }",
                "inline requires a function body",
            ],
        ];
        for (const [idx, [code, expected]] of invalid.entries()) {
            const src = workspace.write(`bad_${idx}.zeo`, code);
            const out = context.zeo(["check", src]);
            const stderr = out.stderr;
            assert.ok(out.status !== 0 && stderr.includes(expected), `case ${idx}: ${stderr}`);
        }
    },
};
