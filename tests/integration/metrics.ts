import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, existsSync, statSync, readFileSync, utimesSync } from "node:fs";
import { join, delimiter, dirname, extname } from "node:path";
import { write, read, listPaths, succeed, reject, lines, suffix, cCompiler, type Context } from "./support.ts";
import { timing, count, type TimingReport } from "./cache-report.ts";
import type { Suite } from "./run.ts";

type Workspace = ReturnType<Context["workspace"]>;

function timed_emit(context: Context, source: string, output: string, timed: boolean) {
    return context.zeo(["emit-c", source, "-o", output, ...(timed ? ["--timings"] : [])]);
}

function warm_cache_metrics(context: Context, forceUnvalidated: boolean) {
    const workspace = context.workspace();
    const source = workspace.write("main.zeo", "fn main() -> i32 { return 42; }");
    const env: Record<string, string> = {};
    if (forceUnvalidated && process.platform === "win32") {
        env.INCLUDE = [process.env.INCLUDE, workspace.path("missing include directory")].filter(Boolean).join(delimiter);
    }
    if (forceUnvalidated && process.platform !== "win32") {
        const quote = (text: string) => "'" + text.replaceAll("'", "'\\''") + "'";
        env.CC = workspace.write("cc-wrapper.sh", `#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "custom-wrapper 1.0"
  exit 0
fi
exec ${quote(cCompiler())} "$@"
`);
        chmodSync(env.CC, 0o755);
    }
    const build = (name: string, timed: boolean) => {
        const image = workspace.path(`${name}${suffix}`);
        const output = context.zeo(["build", source, "-o", image, "--cache-dir", workspace.path("cache"),
            ...(timed ? ["--timings"] : [])], { env });
        succeed(output);
        return { output, image };
    };
    assert.equal(timing(build("cold", true).output).success, true);
    const timed = build("timed", true);
    const warm = timing(timed.output);
    for (const phase of ["observation_load", "final_image_publish"]) {
        assert.ok(warm.phases_seconds[phase] >= 0, JSON.stringify(warm));
    }
    for (const counter of ["observation_loads", "observation_files", "observation_bytes",
        "final_image_publications", "final_image_files", "final_image_bytes"]) {
        assert.ok(count(warm, counter) > 0, counter);
    }
    assert.equal(count(warm, "final_image_publications"), 1);
    const untimed = build("untimed", false);
    assert.equal(untimed.output.stderr, "");
    for (const image of [timed.image, untimed.image]) {
        assert.equal(context.run(image).status, 42);
    }
    return [warm, readFileSync(timed.image), readFileSync(untimed.image)] as const;
}

function assert_verified_object_hit(warm: TimingReport): void {
    assert.ok(warm.phases_seconds.object_integrity >= 0, JSON.stringify(warm));
    for (const phase of ["generated_c_probe", "link_input_digest"]) {
        assert.equal(warm.phases_seconds[phase], undefined, phase);
    }
    for (const key of ["integrity_checks", "integrity_content_files", "integrity_content_bytes",
        "integrity_sidecar_files", "integrity_sidecar_bytes", "reused_object_digests"]) {
        assert.ok(count(warm, key) > 0, key);
    }
    for (const key of ["generated_c_probes", "generated_c_files", "generated_c_bytes",
        "object_observation_loads", "link_input_files", "link_input_bytes"]) {
        assert.equal(warm.counts[key], undefined, key);
    }
    assert.ok(warm.phases_seconds.native_dependency_validation >= 0);
    if (process.platform === "darwin" && warm.counts.dependency_validations === 1) {
        assert.ok(warm.phases_seconds.native_preprocessor_replay >= 0);
    } else {
        assert.equal(warm.counts.dependency_validations, undefined);
        assert.equal(warm.phases_seconds.native_preprocessor_replay, undefined);
        assert.equal(count(warm, "static_dependency_validations"), 1);
    }
    assert.equal(count(warm, "observation_loads"), 2);
    assert.equal(count(warm, "reused_objects"), 1);
    assert.equal(count(warm, "reused_object_digests"), 1);
}

function assert_unvalidated_toolchain_fallback(warm: TimingReport): void {
    for (const phase of ["generated_c_probe", "link_input_digest", "native_compile"]) {
        assert.ok(warm.phases_seconds[phase] >= 0, JSON.stringify(warm));
    }
    for (const key of ["compiled_objects", "generated_c_probes", "generated_c_files",
        "object_observation_loads", "link_input_files"]) {
        assert.equal(count(warm, key), 1, key);
    }
    for (const key of ["reused_objects", "reused_object_digests", "reused_links"]) {
        assert.equal(warm.counts[key], undefined, key);
    }
    assert.equal(count(warm, "observation_loads"), 3);
}

function apple_search_build(context: Context, workspace: Workspace, variable: string, search: string, expected: number, sdk?: string) {
    const output = context.zeo(["build", "package.toml", "-o", "program", "--explain", "--timings"], {
        cwd: workspace.directory, inheritEnv: false,
        env: { CC: "/usr/bin/clang", PATH: "/usr/bin:/bin", SDKROOT: sdk, DEVELOPER_DIR: process.env.DEVELOPER_DIR, [variable]: search },
    });
    succeed(output);
    assert.equal(workspace.runExe().status, expected, output.stderr);
    return timing(output).counts;
}

function apple_iteration_build(context: Context, workspace: Workspace, manifest: string, cache: string,
    image: string, sdk: string, expected: number) {
    const output = context.zeo(["build", "--profile", "iteration", "--explain", "--timings", manifest,
        "--cache-dir", cache, "-o", image], {
        inheritEnv: false,
        env: { CC: "/usr/bin/clang", PATH: "/usr/bin:/bin", SDKROOT: sdk, DEVELOPER_DIR: process.env.DEVELOPER_DIR },
    });
    succeed(output);
    assert.equal(context.run(image).status, expected, output.stderr);
    return timing(output);
}

function write_apple_search_package(workspace: Workspace, program: string, source: string): void {
    workspace.write("package.toml", "manifest-version = 1\nnative-sources = ['src/answer.c']\n[package]\nname = 'apple-search'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n");
    workspace.write("src/app/main.zeo", program);
    workspace.write("src/answer.c", source);
}

function first_cache_record(cache: string, directory: string): string {
    const entry = listPaths(join(cache, directory)).find(path => path.endsWith(".json"));
    assert.ok(entry, `no JSON cache record under ${directory}`);
    return entry;
}

function read_lookup_targets(cache: string, link: string): string[] {
    const targets = new Set<string>();
    type Closure = { files: { target: string }[]; compile_proof?: Record<string, { source: { target: string } }> };
    const include = (closure: Closure) => {
        for (const file of closure.files) targets.add(file.target);
        if (closure.compile_proof) {
            const proof = Object.values(closure.compile_proof)[0];
            assert.ok(proof);
            targets.add(proof.source.target);
        }
    };
    for (const directory of ["native-objects", "object-closures"]) {
        for (const file of listPaths(join(cache, directory)).filter(path => path.endsWith(".json"))) {
            const value = JSON.parse(read(file));
            include(directory === "native-objects" ? value.closure : value);
        }
    }
    include(JSON.parse(read(link))[1]);
    return [...targets];
}

function set_modified(path: string, modified: Date): void {
    utimesSync(path, statSync(path).atime, modified);
}

function replaceExtension(path: string, extension: string): string {
    return path.slice(0, path.length - extname(path).length) + "." + extension;
}

function clang_drivers(): string[] {
    if (process.platform !== "win32") return ["/usr/bin/clang"].filter(existsSync);
    const path = process.env.LIBCLANG_PATH ?? join(process.env.ProgramFiles ?? "", "LLVM", "bin");
    const directory = existsSync(path) && statSync(path).isFile() ? dirname(path) : path;
    return ["clang.exe", "clang-cl.exe"].map(name => join(directory, name)).filter(existsSync);
}

function dependency_captures(report: TimingReport): number {
    return count(report, "static_dependency_captures") + count(report, "transcript_dependency_captures");
}

export const cases: Suite = {
    reports_success_and_failure_without_changing_artifacts(context) {
        const workspace = context.workspace();
        const source = workspace.write("main.zeo", "fn main() -> i32 { return 42; }");
        for (const timed of [false, true]) {
            const output = timed_emit(context, source, workspace.path(`${timed}.c`), timed);
            succeed(output);
            if (timed) {
                const report = JSON.parse(output.stderr);
                assert.equal(report["kind"], "zeo.timings.v1");
                assert.equal(report["success"], true);
                assert.equal(report["counts"]["source_files"], 1);
                assert.ok(report["phases_seconds"]["check"] >= 0.0);
            } else {
                assert.ok(output.stderr.length === 0);
            }
        }
        assert.deepEqual(readFileSync(workspace.path("false.c")), readFileSync(workspace.path("true.c")));
        write(source, "fn main() -> i32 { return false; }");
        const output = context.zeo(["emit-c", source, "-o", workspace.path("bad.c"), "--timings"]);
        reject(output);
        const stderr = output.stderr;
        const report = JSON.parse(lines(stderr)[0]);
        assert.equal(report["success"], false);
        assert.ok(!existsSync(workspace.path("bad.c")));
    },
    reports_warm_cache_traversal_without_changing_the_image(context) {
        const [warm, timed_image, untimed_image] = warm_cache_metrics(context, false);
        if (warm["counts"]["reused_objects"] === 1) {
            assert_verified_object_hit(warm);
            if (warm["counts"]["reused_links"] === 1) {
                assert.deepEqual(timed_image, untimed_image);
            } else {
                // Some supported MSVC releases accept LINKREPROFULLPATHRSP but
                // report only explicit objects, omitting default libraries. Zeo
                // still reuses the validated object closure, but conservatively
                // relinks instead of claiming an incomplete image closure.
                assert.equal(warm["counts"]["links"], 1);
            }
        } else {
            assert_unvalidated_toolchain_fallback(warm);
        }
    },
    reports_unvalidated_toolchain_fallback(context) {
        const [warm] = warm_cache_metrics(context, true);
        assert_unvalidated_toolchain_fallback(warm);
    },
    apple_native_sdk_headers_reuse_lookup_proof_and_notice_shadowing: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const workspace = context.workspace();
            write_apple_search_package(workspace, `extern C fn answer() -> i32;
fn main() -> i32 { unsafe { return answer(); } }`, `#include <stdint.h>
#if __has_include(<zeo_native_answer.h>)
#include <zeo_native_answer.h>
#else
#define ZEO_ANSWER 42
#endif
int answer(void) { return (int32_t)ZEO_ANSWER; }
`);
            const include = workspace.path("include");
            mkdirSync(include, { recursive: true });
            const build = (expected: number) => apple_search_build(context, workspace, "CPATH", include, expected);
            build(42);
            const warm = build(42);
            assert.equal(warm["native_source_objects_reused"], 1, `${warm}`);
            assert.equal(warm["links"], 0, `${warm}`);
            assert.ok((warm["dependency_validations"] == null), `${warm}`);
            workspace.write("include/zeo_native_answer.h", `#define ZEO_ANSWER 43
`);
            const changed = build(43);
            assert.equal(changed["native_source_objects_compiled"], 1, `${changed}`);
            assert.equal(build(43)["links"], 0);
        },
    },
    apple_native_carriage_return_splices_replay_header_lookups: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const workspace = context.workspace();
            write_apple_search_package(workspace, `extern C fn answer() -> i32;
fn main() -> i32 { unsafe { return answer(); } }`, "#if __has_include(<stdint.h>)\r#endif\r#if __has_inclu\\\rde(\"marker.h\")\rint answer(void) { return 43; }\r#else\rint answer(void) { return 42; }\r#endif\r");
            const include = workspace.path("include");
            mkdirSync(include, { recursive: true });
            const build = (expected: number) => apple_search_build(context, workspace, "CPATH", include, expected);
            build(42);
            const warm = build(42);
            assert.equal(warm["native_source_objects_reused"], 1, `${warm}`);
            assert.ok((warm["dependency_validations"] ?? 0) > 0, `${warm}`);
            workspace.write("include/marker.h", "");
            const changed = build(43);
            assert.equal(changed["native_source_objects_compiled"], 1, `${changed}`);
            assert.equal(build(43)["links"], 0);
        },
    },
    apple_generated_units_share_lookup_validation: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const workspace = context.workspace();
            workspace.write("package.toml", `manifest-version = 1
[package]
name = 'apple-generated-lookups'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`);
            mkdirSync(workspace.path("early"), { recursive: true });
            // Clang's first search root and its trimmed sibling are different directories.
            mkdirSync(workspace.path("early "), { recursive: true });
            const header = (result: number) => {
                return `#pragma clang system_header
#include_next <stdint.h>
#if __has_include(<zeo_optional_lookup.h>)
#undef UINT64_C
#define UINT64_C(x) ((x) == 42 ? ${result}ULL : x##ULL)
#endif
`;
            };
            const late = workspace.write("late/stdint.h", header(43));
            const cpath = [workspace.path("early "), workspace.path("late")].join(delimiter);
            const build = (expected: number) => apple_search_build(context, workspace, "CPATH", cpath, expected);
            const write_units = (count: number) => {
                let imports = "";
                let expression = "42";
                for (let index = 0; index < count; index++) {
                    const name = `unit${index}`;
                    workspace.write(`src/${name}/value.zeo`, "pub fn value() -> i32 { return 0; }");
                    imports += `use ${name};
`;
                    expression += ` + ${name}.value()`;
                }
                workspace.write("src/app/main.zeo", `${imports}fn main() -> i32 { return ${expression}; }`);
            };
            const assert_warm = (counts: TimingReport["counts"], units: number) => {
                assert.equal(counts["c_units"], units, `${counts}`);
                assert.equal(counts["reused_objects"], units, `${counts}`);
                assert.equal(counts["static_dependency_validations"], units, `${counts}`);
                assert.equal(counts["native_toolchain_probe_hits"], 1, `${counts}`);
                assert.equal(counts["links"], 0, `${counts}`);
                assert.equal(counts["reused_links"], 1, `${counts}`);
                assert.ok(counts["compiled_objects"] === undefined, `${counts}`);
                assert.ok(counts["dependency_validations"] === undefined, `${counts}`);
            };
            write_units(1);
            assert.equal(build(42)["links"], 1);
            const small = build(42);
            assert_warm(small, 2);
            write_units(10);
            assert.equal(build(42)["links"], 1);
            const large = build(42);
            assert_warm(large, 11);
            assert.equal(small["native_toolchain_watch_paths"], large["native_toolchain_watch_paths"], `${small}
${large}`);
            // The self-hosted topology snapshot counts each distinct path once.
            // Only the generated source path is new for each additional unit.
            const sharedPaths = (counts: TimingReport["counts"]) =>
                (counts.native_dependency_search_paths ?? 0) - (counts.c_units ?? 0);
            assert.ok(sharedPaths(small) > 0);
            assert.equal(sharedPaths(large), sharedPaths(small));
            // The file was absent during capture. Adding it changes a query without
            // editing any existing file or replacing any include directory.
            workspace.write("early /zeo_optional_lookup.h", "");
            assert.equal(build(43)["compiled_objects"], 11);
            assert_warm(build(43), 11);
            const modified = statSync(late).mtime;
            write(late, header(44));
            set_modified(late, modified);
            assert.equal(build(44)["compiled_objects"], 11);
            assert_warm(build(44), 11);
            workspace.write("early /stdint.h", header(45));
            assert.equal(build(45)["compiled_objects"], 11);
            assert_warm(build(45), 11);
            const computed_query = header(46).replaceAll("#if __has_include(<zeo_optional_lookup.h>)", `#define LOOKUP_HEADER <zeo_optional_lookup.h>
#if __has_include(LOOKUP_HEADER)`);
            workspace.write("early /stdint.h", computed_query);
            assert.equal(build(46)["compiled_objects"], 11);
            const replay = build(46);
            assert.equal(replay["dependency_validations"], 11, `${replay}`);
            assert.equal(replay["links"], 0, `${replay}`);
            assert.ok(replay["compiled_objects"] === undefined, `${replay}`);
        },
    },
    apple_generated_lookup_preserves_literal_framework_suffix_and_rejects_line_delimiters: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            for (const [directory, can_reuse] of [["include (framework directory)", true], ["include\r", false], [`include
`, false]] as const) {
                const workspace = context.workspace();
                workspace.write("package.toml", `manifest-version = 1
[package]
name = 'apple-include-spelling'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`);
                workspace.write("src/app/main.zeo", `fn main() -> i32 { return 42; }
`);
                // Both the literal directory and the misleading stripped spelling exist.
                mkdirSync(workspace.path("include"), { recursive: true });
                const include = workspace.path(directory);
                mkdirSync(include, { recursive: true });
                const build = (expected: number) => apple_search_build(context, workspace, "CPATH", include, expected);
                assert.equal(build(42)["compiled_objects"], 1);
                const warm = build(42);
                if (can_reuse) {
                    assert.equal(warm["native_toolchain_probe_hits"], 1, `${warm}`);
                    assert.equal(warm["static_dependency_validations"], 1, `${warm}`);
                    assert.equal(warm["links"], 0, `${warm}`);
                    assert.ok(warm["compiled_objects"] === undefined, `${warm}`);
                } else {
                    assert.equal(warm["compiled_objects"], 1, `${JSON.stringify(directory)}: ${warm}`);
                    assert.ok(warm["native_toolchain_probe_hits"] === undefined, `${warm}`);
                    assert.ok(warm["static_dependency_validations"] === undefined, `${warm}`);
                }
                write(join(include, "stdint.h"), `#pragma clang system_header
#include_next <stdint.h>
#undef UINT64_C
#define UINT64_C(x) ((x) == 42 ? 43ULL : x##ULL)
`);
                const changed = build(43);
                assert.equal(changed["compiled_objects"], 1, `${JSON.stringify(directory)}: ${changed}`);
                assert.equal(changed["links"], 1, `${JSON.stringify(directory)}: ${changed}`);
                assert.equal((build(43)["compiled_objects"] ?? 0), Number(!can_reuse), `${JSON.stringify(directory)}`);
            }
        },
    },
    apple_framework_header_is_invalidated_by_a_regular_include_shadow: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const workspace = context.workspace();
            write_apple_search_package(workspace, `extern C fn answer() -> i32;
fn main() -> i32 { unsafe { return answer(); } }`, `#include <Security/AuthorizationTags.h>
int answer(void) { return sizeof(kAuthorizationEnvironmentUsername); }
`);
            const build = (expected: number) => apple_search_build(context, workspace, "CPATH", workspace.directory, expected);
            assert.equal(build(9)["links"], 1);
            assert.equal(build(9)["links"], 0);
            workspace.write("Security/AuthorizationTags.h", `#define kAuthorizationEnvironmentUsername "a"
`);
            const shadow = build(2);
            assert.equal(shadow["native_toolchain_probe_hits"], 1, `${shadow}`);
            assert.equal(shadow["native_source_objects_compiled"], 1, `${shadow}`);
            assert.equal(shadow["links"], 1, `${shadow}`);
            assert.equal(build(2)["links"], 0);
        },
    },
    apple_library_search_reuses_probes_and_notices_a_new_earlier_library: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            // The link snapshot checks the ancestors of missing library candidates.
            // Keep this search path away from the temporary directory shared by tests.
            const workspace = context.workspace();
            write_apple_search_package(workspace, `extern C fn cosine() -> f64;
fn main() -> i32 { unsafe { if cosine() == 1.0 { return 40; } return 41; } }`, `#include <math.h>
double cosine(void) { volatile double input = 0.0; return cos(input); }
`);
            const build = (expected: number) => {
                return apple_search_build(context, workspace, "LIBRARY_PATH", workspace.directory, expected);
            };
            const cold = build(40);
            assert.equal(cold["native_toolchain_probes"], 1, `${cold}`);
            assert.equal(cold["links"], 1, `${cold}`);
            workspace.write("unrelated.txt", `An unrelated directory entry.
`);
            for (let _ = 0; _ < 2; _++) {
                const warm = build(40);
                assert.equal(warm["native_toolchain_probe_hits"], 1, `${warm}`);
                assert.equal(warm["links"], 0, `${warm}`);
                assert.ok(warm["compiled_objects"] === undefined, `${warm}`);
            }
            const library = workspace.write("override.c", `double cos(double x) { return x; }
`);
            const output = context.exec("/usr/bin/clang", ["-dynamiclib", "-Xlinker", "-install_name", "-Xlinker", "@loader_path/libm.dylib", library, "-o", workspace.path("libm.dylib")]);
            succeed(output);
            const shadow = build(41);
            assert.equal(shadow["native_toolchain_probe_hits"], 1, `${shadow}`);
            assert.ok(shadow["compiled_objects"] === undefined, `${shadow}`);
            assert.equal(shadow["links"], 1, `${shadow}`);
            assert.equal(build(41)["links"], 0);
        },
    },
    apple_probe_reuses_include_directories_that_contain_build_outputs: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const sdk = context.exec("/usr/bin/xcrun", ["--show-sdk-path"]);
            succeed(sdk);
            const sdkPath = sdk.stdout.trim();
            for (const variable of ["CPATH", "C_INCLUDE_PATH"]) {
                const workspace = context.workspace();
                workspace.write("package.toml", `manifest-version = 1
native-sources = ['src/answer.c']
[package]
name = 'apple-probe-include'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`);
                workspace.write("src/app/main.zeo", `extern C fn answer() -> i32;
fn main() -> i32 { unsafe { return answer(); } }`);
                workspace.write("src/answer.c", `#include <probe_answer.h>
int answer(void) { return ANSWER; }
`);
                workspace.write("fallback/probe_answer.h", `#define ANSWER 41
`);
                const include = [workspace.path("missing"), workspace.directory, workspace.path("fallback")].join(delimiter);
                const build = (status: number) => {
                    return apple_search_build(context, workspace, variable, include, status, sdkPath);
                };
                assert.equal(build(41)["native_toolchain_probes"], 1);
                for (let _ = 0; _ < 2; _++) {
                    const warm = build(41);
                    assert.equal(warm["native_toolchain_probe_hits"], 1, `${variable}: ${warm}`);
                    assert.equal(warm["links"], 0, `${variable}: ${warm}`);
                    assert.ok(!(Object.hasOwn(warm, "compiled_objects")), `${variable}: ${warm}`);
                }
                workspace.write("probe_answer.h", `#define ANSWER 42
`);
                const shadowed = build(42);
                assert.equal(shadowed["native_toolchain_probe_hits"], 1, `${variable}: ${shadowed}`);
                assert.equal(shadowed["native_source_objects_compiled"], 1, `${variable}: ${shadowed}`);
                assert.equal(shadowed["links"], 1, `${variable}: ${shadowed}`);
                assert.equal(build(42)["links"], 0);
                workspace.write("missing/probe_answer.h", `#define ANSWER 43
`);
                const new_root = build(43);
                assert.equal(new_root["native_toolchain_probes"], 1, `${variable}: ${new_root}`);
                assert.equal(new_root["links"], 1, `${variable}: ${new_root}`);
                assert.equal(build(43)["links"], 0);
            }
        },
    },
    apple_iteration_reuses_probes_header_hashes_and_linked_image: {
        unavailable: () => process.platform === "darwin" && process.arch === "arm64" ? undefined : "requires macOS on ARM64",
        run(context) {
            const workspace = context.workspace();
            const manifest = workspace.write("package.toml", `manifest-version = 1
native-sources = ['src/left.c', 'src/right.c']
[package]
name = 'apple-cache'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`);
            workspace.write("src/app/main.zeo", `extern C fn left() -> i32;
extern C fn right() -> i32;
fn main() -> i32 { unsafe { return left() + right(); } }`);
            const header = workspace.write("src/shared.h", `#define ANSWER 21
`);
            const left = workspace.write("src/left.c", `#include "shared.h"
int left(void) { return ANSWER; }
`);
            workspace.write("src/right.c", `#include "shared.h"
int right(void) { return ANSWER; }
`);
            const sdk = context.exec("/usr/bin/xcrun", ["--show-sdk-path"]);
            succeed(sdk);
            const sdkPath = sdk.stdout.trim();
            const cache = workspace.path("cache");
            const image = workspace.executable();
            const build = (status: number) => apple_iteration_build(context, workspace, manifest, cache, image, sdkPath, status);
            const record = (dir: string) => first_cache_record(cache, dir);
            const cold = build(42);
            assert.equal(cold["counts"]["links"], 1, `${cold}`);
            assert.equal(cold["counts"]["native_toolchain_probes"], 1, `${cold}`);
            const warm = build(42);
            assert.equal(warm["counts"]["links"], 0, `${warm}`);
            assert.equal(warm["counts"]["native_toolchain_probe_hits"], 1, `${warm}`);
            assert.ok(warm["counts"]["native_toolchain_probes"] === undefined, `${warm}`);
            assert.equal(warm["counts"]["native_source_objects_reused"], 2, `${warm}`);
            const link_record = record("links");
            const targets = read_lookup_targets(cache, link_record);
            assert.equal(warm["counts"]["fingerprint_files"], targets.length, `${warm}`);
            write(link_record, "[]");
            assert.equal(build(42)["counts"]["links"], 1);
            assert.equal(build(42)["counts"]["links"], 0);
            const cached_image = replaceExtension(link_record, "bin");
            // A valid new sidecar can survive an interruption before its link record is published.
            write(cached_image, "stale image");
            write(replaceExtension(cached_image, "bin.sha256"), createHash("sha256").update(Buffer.from("stale image", "latin1")).digest("hex"));
            assert.equal(build(42)["counts"]["links"], 1);
            assert.equal(build(42)["counts"]["links"], 0);
            const probe_record = record("native-probes");
            write(probe_record, "{}");
            const repaired = build(42);
            assert.equal(repaired["counts"]["native_toolchain_probes"], 1, `${repaired}`);
            const modified = statSync(header).mtime;
            write(header, `#define ANSWER 22
`);
            set_modified(header, modified);
            const changed = build(44);
            assert.equal(changed["counts"]["native_source_objects_compiled"], 2, `${changed}`);
            assert.equal(changed["counts"]["links"], 1, `${changed}`);
            assert.equal(build(44)["counts"]["links"], 0);
            write(left, `#include "shared.h"
int left(void) { return 23    ; }
`);
            assert.equal(build(45)["counts"]["links"], 1);
        },
    },
    reports_dependency_validation_for_reused_objects(context) {
        const workspace = context.workspace();
        workspace.write("math/answer.zeo", `pub fn answer(value: i32) -> i32 { return value + 2; }
`);
        const main = workspace.write("main.zeo", `use math;
fn main() -> i32 { return math.answer(40); }
`);
        const cache = workspace.path("cache");
        const image = workspace.path(`app${suffix}`);
        const build = (cacheDir: string, explain: boolean, expected: number) => {
            const output = context.zeo(["build", main, "-o", image, "--cache-dir", cacheDir,
                "--profile", "iteration", "--timings", ...(explain ? ["--explain"] : [])]);
            succeed(output);
            assert.equal(context.run(image).status, expected);
            return timing(output);
        };
        const cold = build(cache, false, 42);
        const warm = build(cache, false, 42);
        workspace.write("math/answer.zeo", `pub fn answer(value: i32) -> i32 { return value + 1 + 1; }
`);
        const private_edit = build(cache, false, 42);
        workspace.write("math/answer.zeo", "pub fn answer(value: i32) -> i32 { return value + 3; }\n");
        const explained = build(cache, true, 43);
        assert.equal(count(explained, "reused_objects"), 1);
        assert.equal(count(explained, "compiled_objects"), 1);
        assert.equal(count(explained, "static_dependency_validations"), count(private_edit, "static_dependency_validations"));
        const clean = build(workspace.path("clean"), false, 43);
        assert.equal(count(clean, "compiled_objects"), 2);
        assert.equal(warm["counts"]["reused_objects"], 2, `${warm}`);
        assert.equal(private_edit["counts"]["reused_objects"], 1);
        assert.equal(private_edit["counts"]["compiled_objects"], 1);
        if (process.platform === "darwin") {
            assert.equal(dependency_captures(cold), 2);
            assert.equal(dependency_captures(private_edit), 1);
            return;
        }
        for (const report of [cold, warm, private_edit]) {
            assert.ok(report["counts"]["dependency_validations"] === undefined, `unexpected preprocessor replay validation: ${report}`);
            assert.ok(report["phases_seconds"]["native_preprocessor_replay"] === undefined, `unexpected native_preprocessor_replay phase: ${report}`);
        }
        assert.equal(cold["counts"]["static_dependency_captures"], 2);
        assert.equal(cold["counts"]["static_dependency_validations"], 2);
        assert.equal(warm["counts"]["static_dependency_validations"], 2);
        assert.equal(private_edit["counts"]["static_dependency_captures"], 1);
        assert.equal(private_edit["counts"]["static_dependency_validations"], 3);
    },
    reports_depfile_cache_reuse_across_clang_drivers_when_installed(context) {
        assert.ok(clang_drivers().length, "no qualified Clang driver is installed");
        for (const compiler of clang_drivers()) {
            const workspace = context.workspace();
            workspace.write("math/answer.zeo", `pub fn answer(value: i32) -> i32 { return value + 2; }
`);
            const main = workspace.write("main.zeo", `use math;
fn main() -> i32 { return math.answer(40); }
`);
            const cache = workspace.path("cache");
            const image = workspace.path(`app${suffix}`);
            const run_build = () => {
                const output = context.zeo(["build", main, "-o", image, "--cache-dir", cache, "--profile", "iteration", "--timings"], { env: { ["CC"]: compiler } });
                succeed(output);
                return JSON.parse(output.stderr);
            };
            const cold = run_build();
            assert.equal(context.run(image).status, 42);
            const warm = run_build();
            workspace.write("math/answer.zeo", `pub fn answer(value: i32) -> i32 { return value + 1 + 2; }
`);
            const private_edit = run_build();
            assert.equal(context.run(image).status, 43);
            assert.equal(warm["counts"]["reused_objects"], 2);
            assert.equal(private_edit["counts"]["reused_objects"], 1);
            assert.equal(private_edit["counts"]["compiled_objects"], 1);
            if (process.platform === "darwin") {
                // The Darwin SDK can require transcript capture for a unit.
                assert.equal(dependency_captures(cold), 2);
                assert.equal(dependency_captures(private_edit), 1);
            } else {
                for (const report of [cold, warm, private_edit]) {
                    assert.ok(report["counts"]["dependency_validations"] === undefined, `${compiler}: ${report}`);
                }
                assert.equal(cold["counts"]["static_dependency_captures"], 2);
                assert.equal(warm["counts"]["static_dependency_validations"], 2);
                assert.equal(private_edit["counts"]["static_dependency_captures"], 1);
            }
        }
    },
};
