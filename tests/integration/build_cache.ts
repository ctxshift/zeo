import assert from "node:assert/strict";
import { rmSync, appendFileSync, copyFileSync, renameSync, statSync, readFileSync, realpathSync, utimesSync, existsSync, writeFileSync } from "node:fs";
import { join, basename, extname, delimiter, sep } from "node:path";
import { read, write, succeed, reject, root, lines, suffix, cCompiler, writeSource, listPaths } from "./support.ts";
import { type Context, type Output } from "./support.ts";
import { cacheEntries, count, timing, parseTiming } from "./cache-report.ts";
import type { Suite } from "./run.ts";

const BOUNDS_SOURCE = `fn boom(x: usize) -> i32 {
    const a: [i32; 2] = [10, 20];
    return a[x];
}
fn main() -> i32 { return boom(5); }
`;

type Workspace = ReturnType<Context["workspace"]>;

function bounds_project(workspace: Workspace): void {
    workspace.write("package.toml", "manifest-version = 1\n[package]\nname = 'bounds'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n");
    workspace.write("src/app/main.zeo", BOUNDS_SOURCE);
}

function mac_build(context: Context, workspace: Workspace, profile: string, sdk: string, cache: string, budget: string) {
    return context.zeo(["build", "package.toml", "--profile", profile, "--explain", "--cache-dir", cache, "-o", workspace.executable()], {
        cwd: workspace.directory, inheritEnv: false,
        env: { CC: "/usr/bin/clang", PATH: "/usr/bin:/bin", DEVELOPER_DIR: process.env.DEVELOPER_DIR,
            SDKROOT: sdk, ZEO_CACHE_MAX_ENTRIES: budget },
    });
}

function mac_objects(context: Context, workspace: Workspace): string[] {
    const result = context.exec("/usr/bin/nm", ["-pa", workspace.executable()]);
    succeed(result);
    return lines(result.stdout).flatMap(line => {
        const offset = line.indexOf(" OSO ");
        return offset < 0 ? [] : [line.slice(offset + 5).trim()];
    });
}

function set_modified(path: string, modified: Date | number): void {
    utimesSync(path, statSync(path).atime, modified);
}

function age_observations(cache: string) {
    const receipts = listPaths(join(cache, process.platform === "win32" ? "observed" : "deps"));
    assert.ok(receipts.length, "expected captured observations");
    return receipts.map(path => {
        set_modified(path, 86400);
        return [path, statSync(path).mtimeMs] as const;
    });
}

function append_identity_marker(path: string): void {
    appendFileSync(path, "\nzeo-codegen-neutral-identity-marker\n");
}

function editable_digest(workspace: Workspace): string {
    const lock = read(workspace.path("app/package.lock"));
    const match = /^id\s*=\s*["']dep@editable:([^"']+)["']$/m.exec(lock);
    assert.ok(match, lock);
    return match[1];
}

function msvc_include(directory: string): string {
    return [directory, process.env.INCLUDE ?? ""].join(delimiter);
}

function msvc_header(): string {
    const path = (process.env.INCLUDE ?? "").split(delimiter).filter(Boolean)
        .map(directory => join(directory, "stdint.h")).find(existsSync);
    assert.ok(path, "missing MSVC stdint.h");
    return path;
}

function parseDiagnostic(stderr: string) {
    const report = lines(stderr).find(line => line.startsWith("{") && line.includes('"diagnostics"'));
    assert.ok(report, stderr);
    return JSON.parse(report);
}

function editable_checkout_reuse(context: Context, cImport: boolean): void {
    const workspace = context.workspace();
    const source = cImport
        ? 'c import api from "api.h" { VALUE; }\npub fn value() -> i32 { return api.VALUE; }\n'
        : "\npub fn value() -> i32 { return 20; }\n";
    const dependency = `${source}pub inline fn step(x: i32) -> i32 { return x + 1; }\n`;
    for (const checkout of ["first", "second"]) {
        workspace.write(`${checkout}/package.toml`, "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[dependencies]\nleft = { path = 'left' }\nright = { path = 'right' }\n");
        workspace.write(`${checkout}/src/app/main.zeo`,
            "use left;\nuse right;\nfn main() -> i32 { return left.step(left.value()) + right.step(right.value()); }\n");
        for (const alias of ["left", "right"]) {
            const path = `${checkout}/${alias}`;
            workspace.write(`${path}/package.toml`, "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n");
            workspace.write(`${path}/src/value.zeo`, dependency);
            if (cImport) {
                workspace.write(`${path}/src/api.h`, '#include "value.h"\n');
                workspace.write(`${path}/src/value.h`, "enum { NEGATIVE = -1, VALUE = 20 };\n");
            }
        }
    }
    const run = (action: string, checkout: string, extra: string[]): Output =>
        context.zeo([action, "package.toml", ...extra, "--package-cache", workspace.path("packages")],
            { cwd: workspace.path(checkout) });
    succeed(run("lock", "first", []));
    copyFileSync(workspace.path("first/package.lock"), workspace.path("second/package.lock"));
    const emit = (checkout: string) => {
        const directory = workspace.path(`${checkout}/emitted`);
        succeed(run("emit-c", checkout, ["-o", directory]));
        return new Map(listPaths(directory).map(path => [basename(path), read(path)]));
    };
    const first = emit("first");
    const second = emit("second");
    assert.deepEqual(first, second);
    const caller = [...first.values()].find(code => code.includes("int main("));
    assert.ok(caller);
    const generated = lines(caller);
    const mappings = generated.filter((line, index) =>
        line.startsWith("#line ") && generated[index + 1]?.startsWith("static inline"));
    assert.deepEqual(mappings.sort(), ['#line 3 "workspace/left/src/value.zeo"', '#line 3 "workspace/right/src/value.zeo"']);
    assert.ok(caller.includes('#line 3 "workspace/src/app/main.zeo"'), caller);

    const build = (checkout: string, expected: number) => {
        const executable = workspace.path(`${checkout}/app${suffix}`);
        const result = run("build", checkout, ["-o", executable, "--cache-dir", workspace.path("cache"), "--locked", "--explain"]);
        succeed(result);
        assert.equal(context.run(executable).status, expected);
        return result.stderr;
    };
    const cold = build("first", 42);
    const relocated = build("second", 42);
    if (cImport) {
        const hashes = new Set([...cold.matchAll(/^source .*?:c_([^/]+)\/generated\.zeo: contents changed/gm)].map(match => match[1]));
        assert.equal(hashes.size, 2, cold);
        assert.ok(!relocated.includes("/generated.zeo: contents changed"), relocated);
    }
    const units = first.size;
    assert.ok(relocated.includes(`objects ${units} reused, 0 compiled`), relocated);
    // Inline bodies require fresh emission across snapshots even when the object bytes match.
    assert.ok(relocated.includes(`C 0 reused, ${units} generated`), relocated);
    if (!cImport) {
        const warm = build("second", 42);
        assert.ok(warm.includes(`C ${units} reused, 0 generated`), warm);
        assert.ok(warm.includes(`objects ${units} reused, 0 compiled`), warm);
    }
    if (cImport) {
        workspace.write("second/right/src/value.h", "enum { NEGATIVE = -1, VALUE = 21 };\n");
        const edit = build("second", 43);
        assert.ok(!edit.includes("check: source membership changed"), edit);
        assert.ok(edit.includes(`objects ${units - 1} reused, 1 compiled`), edit);
    }
    workspace.write("second/right/src/value.zeo", dependency.replace("return x + 1;", "return x + 2;"));
    const edit = build("second", cImport ? 44 : 43);
    assert.ok(edit.includes(`objects ${units - 2} reused, 2 compiled`), edit);
    build("first", 42);
}

export const cases: Suite = {
    checked_array_panic_reports_the_debug_source_line(context) {
        const workspace = context.workspace();
        bounds_project(workspace);
        const build_and_run = (profile: string, expected: string[]) => {
            const output = context.zeo(["build", "package.toml", "--profile", profile, "-o", workspace.executable()], { cwd: workspace.directory });
            succeed(output);
            const run = workspace.runExe();
            assert.equal(run.status, 101, `${JSON.stringify(run)}`);
            assert.ok(run.stdout.length === 0, `${JSON.stringify(run)}`);
            const stderr = run.stderr;
            assert.deepEqual(lines(stderr), expected);
        };
        const panic = "Zeo panic: array index out of bounds";
        build_and_run("debug", [panic, "  at src/app/main.zeo:3"]);
        build_and_run("iteration", [panic]);
        build_and_run("shipping", [panic]);
        // The semantic cache may reuse the function body after it moves.
        workspace.write("src/app/main.zeo", `

${BOUNDS_SOURCE}`);
        build_and_run("debug", [panic, "  at src/app/main.zeo:5"]);
    },
    macos_debug_map_objects_survive_scratch_cleanup_and_rebuilds: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires all(target_os = \"macos\", target_arch = \"aarch64\")",
        run(context) {
            const workspace = context.workspace();
            bounds_project(workspace);
            const cache = workspace.path("build cache");
            const sdk = context.exec("/usr/bin/xcrun", ["--show-sdk-path"]);
            succeed(sdk);
            const sdkPath = sdk.stdout.trim();
            const build = (profile: string, budget: string) => {
                const result = mac_build(context, workspace, profile, sdkPath, cache, budget);
                succeed(result);
                return result.stderr;
            };
            const debug_map = () => mac_objects(context, workspace);
            for (const profile of ["debug", "iteration"]) {
                const cold = build(profile, "10000");
                assert.ok(cold.includes("link: linked;"), `${cold}`);
                const objects = debug_map();
                assert.equal(objects.length, 1, `${JSON.stringify(objects)}`);
                const object = objects[0];
                assert.ok(object.startsWith(realpathSync(cache)) && statSync(object).isFile(), `${JSON.stringify(object)}`);
                assert.ok(listPaths(cache).every(entry => !basename(entry).startsWith("work-")));
                const warm = build(profile, "10000");
                assert.ok(warm.includes("link: reused;"), `${warm}`);
                assert.deepEqual(debug_map(), objects);
                // Recreate the same object bytes at a different timestamp, as if the
                // debugger input were restored from a backup.
                const bytes = readFileSync(object);
                rmSync(object);
                writeFileSync(object, bytes);
                set_modified(object, 1);
                const rebuilt = build(profile, "10000");
                assert.ok(rebuilt.includes("objects 1 reused, 0 compiled"), `${rebuilt}`);
                assert.ok(rebuilt.includes("link: linked;"), `${rebuilt}`);
                assert.deepEqual(debug_map(), objects);
                rmSync(object);
                const healed = build(profile, "10000");
                assert.ok(healed.includes("objects 1 reused, 0 compiled"), `${healed}`);
                assert.deepEqual(debug_map(), objects);
                assert.ok(statSync(object).isFile(), `${JSON.stringify(object)}`);
                const small_cache = build(profile, "1");
                assert.ok(small_cache.includes("link: reused;"), `${small_cache}`);
                assert.ok(statSync(object).isFile(), `${JSON.stringify(object)}`);
            }
            build("shipping", "10000");
            assert.ok(debug_map().length === 0);
        },
    },
    reuses_editable_checkout_units(context) {
        editable_checkout_reuse(context, false);
    },
    reuses_editable_checkout_units_with_c_imports(context) {
        editable_checkout_reuse(context, true);
    },
    emits_source_mappings_for_editable_dependencies_outside_the_workspace(context) {
        const workspace = context.workspace();
        const manifest = workspace.write("app/package.toml", `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies.dep]
path = '../dep'
`);
        workspace.write("app/src/value.zeo", `use dep;
fn main() -> i32 { return dep.value(); }
`);
        workspace.write("dep/package.toml", `manifest-version = 1
[package]
name = 'dep'
version = '0.1.0'
source-root = 'src'
`);
        workspace.write("dep/src/value.zeo", `pub inline fn value() -> i32 { return 42; }
`);
        const package_cache = workspace.path("packages");
        const output = workspace.path("emitted");
        for (const args of [["lock", manifest], ["emit-c", manifest, "-o", output]]) {
            const result = context.zeo([...args, "--package-cache", package_cache]);
            succeed(result);
        }
        const digest = editable_digest(workspace);
        const caller = listPaths(output).map(entry => read(entry)).find(code => code.includes("int main("));
        assert.ok(caller, "missing emitted caller unit");
        assert.ok(caller.includes(`#line 1 "packages/${digest}/src/value.zeo"
static inline`));
        assert.ok(caller.includes("#line 2 \"workspace/src/value.zeo\""));
    },
    imported_constant_lengths_invalidate_cached_builds(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "use sizes as count; fn main() -> i32 { const values: [i32; count.SIZE] = [21; count.SIZE]; if count.SIZE == 2 { return values[0] + values[1]; } return 43; }");
        const constant = workspace.write("app/sizes/capacity.zeo", "pub const SIZE: usize = 2;");
        let build = context.zeo(["build", workspace.path("app"), "-o", workspace.executable()]);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
        writeSource(constant, "pub const SIZE: usize = 3;");
        build = context.zeo(["build", workspace.path("app"), "-o", workspace.executable()]);
        succeed(build);
        assert.equal(workspace.runExe().status, 43);
        writeSource(constant, "private const SIZE: usize = 3;");
        build = context.zeo(["build", workspace.path("app"), "-o", workspace.executable()]);
        reject(build);
        assert.ok(build.stderr.includes("compile-time constant"));
    },
    reuses_objects_across_restart_and_rejects_stale_artifacts(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
        workspace.write("app/helper.zeo", "fn answer() -> i32 { return 42; }");
        let cache = workspace.path("cache");
        const build = (cache: string) => {
            const output = context.zeo(["build", workspace.path("app"), "-o", workspace.executable(), "--cache-dir", cache, "--explain"]);
            succeed(output);
            return output.stderr;
        };
        const cold = build(cache);
        assert.ok(cold.includes("object /main.zeo: compiled"), `${cold}`);
        assert.equal(workspace.runExe().status, 42);
        const observations = age_observations(cache);
        const warm = build(cache);
        // Every call launches a fresh compiler process; no in-memory cache survives.
        assert.ok(!(warm.includes("reuse disabled")), `${warm}`);
        // Unvalidated toolchains rebuild conservatively.
        assert.ok(warm.includes("check: reused"), `${warm}`);
        assert.ok(warm.includes("object /main.zeo: reused"), `${warm}`);
        if (warm.includes("final-image cache unavailable")) {
            assert.ok(warm.includes("link: linked"), `${warm}`);
        } else {
            assert.ok(warm.includes("link: reused"), `${warm}`);
        }
        for (const [path, modified] of observations) {
            assert.equal(statSync(path).mtimeMs, modified, `unchanged observation was republished: ${path}`);
        }
        workspace.write("app/helper.zeo", "fn answer() -> i32 { return 43; }");
        const edited = build(cache);
        assert.ok(edited.includes("object /main.zeo: reused"), `${edited}`);
        assert.ok(edited.includes("object /helper.zeo: compiled"), `${edited}`);
        assert.equal(workspace.runExe().status, 43);
        for (const invalid of ["{", "{\"digest\":\"incorrect\",\"program\":\"{}\"}"]) {
            for (const entry of cacheEntries(join(cache, "checked"))) {
                writeSource(entry, invalid);
            }
            const repaired = build(cache);
            assert.ok(repaired.includes("check: checked"), `${repaired}`);
            assert.ok(repaired.includes("object /main.zeo: reused"), `${repaired}`);
            assert.equal(workspace.runExe().status, 43);
        }
        for (const missing of [true, false]) {
            for (const entry of cacheEntries(join(cache, "objects"), ".sha256")) {
                if (missing) {
                    rmSync(entry);
                } else {
                    writeSource(entry, "incorrect");
                }
            }
            const repaired = build(cache);
            assert.ok(repaired.includes("object /main.zeo: compiled"), `${repaired}`);
            assert.equal(workspace.runExe().status, 43);
        }
        for (const entry of cacheEntries(join(cache, "objects"), ".obj")) {
            writeSource(entry, "corrupt");
        }
        const repaired = build(cache);
        assert.ok(repaired.includes("object /main.zeo: compiled"), `${repaired}`);
        assert.equal(workspace.runExe().status, 43);
        const moved = workspace.path("moved cache");
        renameSync(cache, moved);
        cache = moved;
        const relocated = build(cache);
        if (process.platform === "darwin" && process.arch === "arm64") {
            // A changed object timestamp can invalidate the link before the directory check.
            const objects = mac_objects(context, workspace);
            assert.equal(objects.length, 2);
            for (const object of objects) {
                assert.ok(object.startsWith(realpathSync(moved) + sep) && statSync(object).isFile(), object);
            }
        } else {
            assert.ok(relocated.includes("link: debug directory changed"), relocated);
        }
        assert.ok(relocated.includes("link: linked"), `${relocated}`);
        assert.equal(workspace.runExe().status, 43);
        if (process.platform === "win32") {
            for (const entry of cacheEntries(join(cache, "links"), ".pdb")) {
                rmSync(entry);
            }
            const repaired = build(cache);
            assert.ok(repaired.includes("link: PDB missing or failed integrity"), `${repaired}`);
            assert.ok(repaired.includes("object /main.zeo: reused"), `${repaired}`);
            assert.ok(repaired.includes("link: linked"), `${repaired}`);
        }
        workspace.write("app/helper.zeo", "fn answer() -> bool { return true; }");
        const invalid = context.zeo(["build", workspace.path("app"), "-o", workspace.executable(), "--cache-dir", cache]);
        reject(invalid);
        assert.ok(invalid.stderr.includes("expected i32, found bool"));
    },
    source_manifest_skips_parsing_and_invalidates_exact_inputs(context) {
        const workspace = context.workspace();
        const manifest = workspace.write("package.toml", `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[targets.lib]
kind = 'static-library'
root-module = ''
`);
        workspace.write("src/main.zeo", "fn main() -> i32 { return 42; } export C fn answer() -> i32 { return 42; }");
        const cache = workspace.path("cache");
        let run = 0;
        const emit = (target: string, options: string[]) => {
            run += 1;
            const output = context.zeo(["emit-c", manifest, "-o", workspace.path(`c-${run}`), "--cache-dir", cache, "--target", target, "--timings", "--explain", ...options]);
            succeed(output);
            return timing(output);
        };
        const cold = emit("app", []);
        assert.equal(count(cold, "checker_invocations"), 1);
        assert.equal(count(cold, "parsed_source_files"), 1);
        const warm = emit("app", []);
        assert.equal(count(warm, "source_manifest_hits"), 1);
        assert.equal(count(warm, "checker_invocations"), 0);
        assert.equal(count(warm, "parser_invocations"), 0);
        assert.equal(count(warm, "parsed_source_files"), 0);
        workspace.write("src/added.zeo", "private fn unused() -> i32 { return 1; }");
        const added = emit("app", []);
        assert.equal(count(added, "source_manifest_misses"), 1);
        assert.equal(count(added, "parsed_ast_hits"), 1);
        assert.equal(count(added, "parsed_source_files"), 1);
        const trees = cacheEntries(workspace.path("cache/parsed"), ".bin");
        assert.equal(trees.length, 2);
        const original = readFileSync(trees[0]);
        const damaged = Buffer.from(original);
        damaged[damaged.length - 1] ^= 1;
        writeFileSync(trees[0], damaged);
        renameSync(workspace.path("src/added.zeo"), workspace.path("src/renamed.zeo"));
        const renamed = emit("app", []);
        assert.equal(count(renamed, "source_manifest_misses"), 1);
        assert.equal(count(renamed, "parsed_ast_hits"), 1);
        assert.equal(count(renamed, "parsed_source_files"), 1);
        assert.deepEqual(readFileSync(trees[0]), original);
        rmSync(workspace.path("src/renamed.zeo"));
        assert.equal(count(emit("app", []), "source_manifest_misses"), 1);
        workspace.write("src/main.zeo", "fn main() -> i32 { return 41; } export C fn answer() -> i32 { return 41; }");
        assert.equal(count(emit("app", []), "source_manifest_misses"), 1);
        workspace.write("src/alpha/value.zeo", "pub fn value() -> i32 { return 41; }");
        workspace.write("src/beta/value.zeo", "pub fn value() -> i32 { return 41; }");
        workspace.write("src/main.zeo", "use alpha as choice; fn main() -> i32 { return choice.value(); } export C fn answer() -> i32 { return choice.value(); }");
        assert.equal(count(emit("app", []), "source_manifest_misses"), 1);
        workspace.write("src/main.zeo", "use beta as choice; fn main() -> i32 { return choice.value(); } export C fn answer() -> i32 { return choice.value(); }");
        assert.equal(count(emit("app", []), "source_manifest_misses"), 1);
        // Restore the app/default manifest entry, then exercise fail-closed formats.
        const clean = emit("app", []);
        assert.equal(count(clean, "source_manifest_hits"), 1);
        const app_manifest = listPaths(join(cache, "source-manifests")).map(entry => entry)[0];
        for (const invalid of ["{", "{\"schema\":", "{\"schema\":\"unknown\",\"digest\":\"x\",\"payload\":\"{}\"}", "{\"schema\":\"zeo-source-manifest-v1\"}"]) {
            writeSource(app_manifest, invalid);
            const rebuilt = emit("app", []);
            assert.equal(count(rebuilt, "source_manifest_misses"), 1);
            assert.equal(count(rebuilt, "checker_invocations"), 1);
        }
        const settings = emit("app", ["--target-pointer-bits", "32"]);
        assert.equal(count(settings, "source_manifest_misses"), 1);
        const artifact = emit("lib", []);
        assert.equal(count(artifact, "source_manifest_misses"), 1);
        for (const entry of listPaths(join(cache, "checked"))) {
            writeSource(entry, "{\"schema\":\"zeo-checked-artifact-v1\"}");
        }
        const repaired = emit("app", []);
        assert.equal(count(repaired, "source_manifest_hits"), 1);
        assert.equal(count(repaired, "parsed_ast_hits"), 2);
        assert.equal(count(repaired, "parsed_source_files"), 0);
        assert.equal(count(repaired, "checker_invocations"), 1);
    },
    source_manifest_invalidates_dependency_retargeting(context) {
        const workspace = context.workspace();
        const packageText = (dependency: string) => {
            return `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies.dep]
path = '${dependency}'
`;
        };
        const manifest = workspace.write("app/package.toml", packageText("../dep-a"));
        workspace.write("app/src/main.zeo", "use dep as choice; fn main() -> i32 { return choice.value(); }");
        for (const directory of ["dep-a", "dep-b"]) {
            workspace.write(`${directory}/package.toml`, `manifest-version = 1
[package]
name = 'dep'
version = '0.1.0'
source-root = 'src'
`);
            workspace.write(`${directory}/src/value.zeo`, "pub fn value() -> i32 { return 42; }");
        }
        const package_cache = workspace.path("packages");
        const lock = () => {
            const output = context.zeo(["lock", manifest, "--package-cache", package_cache]);
            succeed(output);
        };
        lock();
        const cache = workspace.path("cache");
        let run = 0;
        let emit = () => {
            run += 1;
            const output = context.zeo(["emit-c", manifest, "-o", workspace.path(`dependency-c-${run}`), "--target", "app", "--package-cache", package_cache, "--cache-dir", cache, "--timings"]);
            succeed(output);
            return parseTiming(output.stderr);
        };
        emit();
        const warm = emit();
        assert.equal(warm["counts"]["source_manifest_hits"], 1);
        workspace.write("app/package.toml", packageText("../dep-b"));
        lock();
        const retargeted = emit();
        assert.equal(retargeted["counts"]["source_manifest_misses"], 1);
        assert.equal(retargeted["counts"]["checker_invocations"], 1);
    },
    source_manifest_does_not_rebind_relative_paths_after_cwd_change(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "fn main() -> i32 { return 42; }");
        workspace.write("app/app/main.zeo", "fn main() -> i32 { return 42; }");
        const cache = workspace.path("cache");
        const prime = workspace.path(`prime${suffix}`);
        const stale = workspace.path(`stale${suffix}`);
        const build = (cwd: string, source: string, output: string) => {
            return context.zeo(["build", source, "-o", output, "--cache-dir", cache, "--timings", "--explain"], { cwd: cwd });
        };
        const first = build(workspace.directory, "app/main.zeo", prime);
        succeed(first);
        workspace.write("app/main.zeo", "fn main() -> i32 { return 43; }");
        const restarted = build(workspace.path("app"), "main.zeo", stale);
        succeed(restarted);
        const stderr = restarted.stderr;
        const timing = parseTiming(stderr);
        assert.equal(timing["counts"]["source_manifest_misses"], 1, `${stderr}`);
        assert.equal(timing["counts"]["parser_invocations"], 1, `${stderr}`);
        assert.equal(timing["counts"]["checker_invocations"], 1, `${stderr}`);
        assert.equal(context.run(stale).status, 43);
    },
    source_manifest_preserves_relative_diagnostic_paths_after_restart(context) {
        const workspace = context.workspace();
        workspace.write("diagnostic.zeo", "async fn work() -> i32 { return await work(); } fn main() -> i32 { return 42; }");
        const build = () => {
            return context.zeo(["build", "diagnostic.zeo", "-o", "diagnostic.exe", "--cache-dir", "diagnostic-cache", "--diagnostic-format=json"], { cwd: workspace.directory });
        };
        const cold = build();
        const restarted = build();
        assert.equal(cold.status, 1, cold.stderr);
        assert.equal(restarted.status, 1, restarted.stderr);
        const originalReport = parseDiagnostic(cold.stderr);
        const restartedReport = parseDiagnostic(restarted.stderr);
        assert.deepEqual(restartedReport, originalReport);
        assert.equal(restartedReport.diagnostics[0].primary.path, "diagnostic.zeo");
        const alternatePath = `.${sep}diagnostic.zeo`;
        const respelled = context.zeo(["build", alternatePath, "-o", "diagnostic.exe", "--cache-dir",
            "diagnostic-cache", "--diagnostic-format=json", "--explain"], { cwd: workspace.directory });
        assert.equal(respelled.status, 1, respelled.stderr);
        assert.ok(respelled.stdout.includes("load: reused checked source manifest"), respelled.stdout);
        assert.equal(parseDiagnostic(respelled.stderr).diagnostics[0].primary.path, alternatePath);
        const human = () => {
            return context.zeo(["build", "diagnostic.zeo", "-o", "diagnostic.exe", "--cache-dir", "human-cache"], { cwd: workspace.directory });
        };
        const human_cold = human();
        const human_restarted = human();
        assert.equal(human_cold.stderr, human_restarted.stderr);
        assert.ok(human_restarted.stderr.includes("diagnostic.zeo:1:10"));
    },
    source_manifest_anchors_directory_membership_across_cwd_changes(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "fn main() -> i32 { return 42; }");
        workspace.write("app/app/main.zeo", "fn main() -> i32 { return 42; }");
        const cache = workspace.path("cache");
        const build = (cwd: string, source: string, name: string) => {
            const output = workspace.path(`${name}${suffix}`);
            const result = context.zeo(["build", source, "-o", output, "--cache-dir", cache, "--timings"], { cwd: cwd });
            succeed(result);
            return [output, result] as const;
        };
        build(workspace.directory, "app", "directory-prime");
        workspace.write("app/main.zeo", "fn main() -> i32 { return 43; }");
        const [rebuilt, result] = build(workspace.path("app"), ".", "directory-rebuilt");
        const timing = parseTiming(result.stderr);
        assert.equal(timing["counts"]["source_manifest_misses"], 1);
        assert.equal(timing["counts"]["parser_invocations"], 1);
        assert.equal(timing["counts"]["checker_invocations"], 1);
        assert.equal(context.run(rebuilt).status, 43);
    },
    source_manifest_anchors_package_generated_sources_across_cwd_changes(context) {
        const workspace = context.workspace();
        workspace.write("app/package.toml", `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[build-steps.generate]
tool = 'zeo:template'
inputs = ['template.zeo']
outputs.generated = 'template.zeo'
`);
        workspace.write("app/src/main.zeo", "use generated as value; fn main() -> i32 { return value.answer(); }");
        workspace.write("app/template.zeo", "pub fn answer() -> i32 { return 42; }");
        const cache = workspace.path("cache");
        let run = 0;
        let build = (cwd: string, source: string) => {
            run += 1;
            const output = workspace.path(`generated-${run}${suffix}`);
            const result = context.zeo(["build", source, "-o", output, "--target", "app", "--cache-dir", cache, "--timings"], { cwd: cwd });
            succeed(result);
            return [output, result] as const;
        };
        build(workspace.directory, "app/package.toml");
        const [, warm] = build(workspace.path("app"), "package.toml");
        const warm_timing = parseTiming(warm.stderr);
        assert.equal(warm_timing["counts"]["source_manifest_hits"], 1);
        assert.ok((warm_timing["counts"]["parser_invocations"] == null));
        assert.ok((warm_timing["counts"]["checker_invocations"] == null));
        workspace.write("app/template.zeo", "pub fn answer() -> i32 { return 43; }");
        const [rebuilt, changed] = build(workspace.path("app"), "package.toml");
        const changed_timing = parseTiming(changed.stderr);
        assert.equal(changed_timing["counts"]["source_manifest_misses"], 1);
        assert.equal(changed_timing["counts"]["checker_invocations"], 1);
        assert.equal(context.run(rebuilt).status, 43);
    },
    rechecks_semantics_but_reuses_native_artifacts_across_compiler_revisions(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
        workspace.write("app/helper.zeo", "fn answer() -> i32 { return 42; }");
        const cache = workspace.path("cache");
        const compiler = context.compiler;
        const installed = join(compiler, "../../share/zeo/source");
        const runtime = existsSync(installed) ? installed : root;
        const distinct_compiler = workspace.path(`zeo-distinct${suffix}`);
        copyFileSync(compiler, distinct_compiler);
        append_identity_marker(distinct_compiler);
        const build = (compiler: string) => {
            const output = context.exec(compiler, ["build", workspace.path("app"), "--runtime-root", runtime, "-o", workspace.executable(), "--cache-dir", cache, "--profile", "iteration", "--runtime-checks", "on", "--explain"]);
            succeed(output);
            return output.stderr;
        };
        const cold = build(compiler);
        assert.ok(cold.includes("check: checked"), `${cold}`);
        assert.ok(cold.includes("object /main.zeo: compiled"), `${cold}`);
        assert.equal(workspace.runExe().status, 42);
        const revised = build(distinct_compiler);
        assert.ok(revised.includes("check: compiler changed"), `${revised}`);
        assert.ok(revised.includes("check: checked"), `${revised}`);
        assert.ok(!(revised.includes("reuse disabled")), `${revised}`);
        assert.ok(revised.includes("object /main.zeo: reused"), `${revised}`);
        assert.ok(revised.includes("object /helper.zeo: reused"), `${revised}`);
        if (revised.includes("final-image cache unavailable")) {
            assert.ok(revised.includes("link: linked"), `${revised}`);
        } else {
            assert.ok(revised.includes("link: reused"), `${revised}`);
        }
        assert.equal(workspace.runExe().status, 42);
    },
    invalidates_objects_when_an_observed_c_header_changes: {
        unavailable() {
            if (process.platform !== "win32") return "requires Windows";
            const compiler = cCompiler();
            if (basename(compiler, extname(compiler)).toLowerCase() !== "cl") return "requires the MSVC cl driver";
        },
        run(context) {
            const workspace = context.workspace();
            const source = workspace.source("fn main() -> i32 { return 42; }");
            const stdint = msvc_header();
            const original = `#include "${stdint.replaceAll("\\", "/")}"
`;
            const header_text = `${original}#undef UINT64_C
#define UINT64_C(x) ((x##ULL) == 42 ? 42 : (x##ULL))
`;
            const header = workspace.write("include/stdint.h", header_text);
            const modified = statSync(header).mtime;
            const include = msvc_include(workspace.path("include"));
            const build = () => {
                const result = context.zeo(["build", source, "-o", workspace.executable(), "--explain"], { env: { ["INCLUDE"]: include } });
                succeed(result);
                return result.stderr;
            };
            build();
            assert.equal(workspace.runExe().status, 42);
            // A same-size header edit with its timestamp restored must invalidate objects.
            writeSource(header, header_text.replaceAll("? 42 :", "? 41 :"));
            set_modified(header, modified);
            const changed = build();
            assert.ok(changed.includes("check: reused"), `${changed}`);
            assert.ok(changed.includes("object /input.zeo: compiled"), `${changed}`);
            assert.equal(workspace.runExe().status, 41);
        },
    },
};
