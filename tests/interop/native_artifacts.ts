import assert from "node:assert/strict";
import { chmodSync } from "node:fs";
import { copyFileSync, existsSync, linkSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, symlinkSync, unlinkSync, utimesSync, writeFileSync } from "node:fs";
import { basename, delimiter, dirname, extname, join } from "node:path";
import { lines } from "../cli/support.ts";
import { exeSuffix, exitCode, extension, macos, readDirectory, readText, success, timingCounts, UnavailableCase, windows, writeSource, type Context, type Suite } from "./support.ts";

const appleArm = macos && process.arch === "arm64";
const dllExtension = windows ? "dll" : macos ? "dylib" : "so";
const pdbSignature = Buffer.from("Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0", "latin1");
const sleepCell = new Int32Array(new SharedArrayBuffer(4));

function nativeOverlay(): string | undefined {
    if (appleArm) return "macos-arm64";
    if (windows || process.platform === "linux") {
        const host = windows ? "windows" : "linux";
        if (process.arch === "x64" || process.arch === "arm64") return `${host}-${process.arch}`;
    }
}

function appleCompilerEnv() {
    // The installed SDK cache probe requires Apple's implicit SDK and search paths.
    return { CC: "/usr/bin/clang", PATH: "/usr/bin:/bin", DEVELOPER_DIR: process.env.DEVELOPER_DIR };
}

function isFile(path: string): boolean {
    return statSync(path, { throwIfNoEntry: false })?.isFile() ?? false;
}

function isDir(path: string): boolean {
    return statSync(path, { throwIfNoEntry: false })?.isDirectory() ?? false;
}

function withExtension(path: string, suffix: string): string {
    return join(dirname(path), `${basename(path, extname(path))}.${suffix}`);
}

function setMtime(path: string, millis: number): void {
    utimesSync(path, statSync(path).atime, millis / 1000);
}

function objectMtimes(directory: string): Map<string, bigint> {
    return new Map(readDirectory(directory).filter(path => extension(path) === "obj")
        .map(path => [basename(path), statSync(path, { bigint: true }).mtimeNs]));
}

function hasPdbSignature(path: string): boolean {
    return readFileSync(path).subarray(0, pdbSignature.length).equals(pdbSignature);
}

function llvmTool(name: string): string {
    return join(process.env.ProgramFiles ?? "C:/Program Files", "LLVM/bin", name);
}

function supportsLld(work: Context, compiler: string, msvc: boolean): boolean {
    if (msvc) {
        const search = [dirname(compiler), ...(process.env.PATH ?? "").split(delimiter), dirname(llvmTool("lld-link.exe"))];
        const lld = search.map(dir => join(dir, "lld-link.exe")).find(isFile);
        return lld !== undefined && work.execute(lld, ["--version"]).status === 0;
    }
    const search = (process.env.PATH ?? "").split(delimiter);
    const driver = isFile(compiler) ? compiler : search.map(dir => join(dir, compiler)).find(isFile);
    if (!driver) return false;
    const result = work.execute(driver, ["-fuse-ld=lld", "-Wl,--version"]);
    return result.status === 0 && /lld/i.test(result.stdout + result.stderr);
}

function isGcc(work: Context, driver: string): boolean {
    if (!isFile(driver)) return false;
    const result = work.execute(driver, ["--version"]);
    const version = result.stdout + result.stderr;
    return result.status === 0 && !/clang/i.test(version) && /free software foundation|gcc/i.test(version);
}

function writeAppleSdkCheckout(work: Context, checkout: string, common_sources: string, c_options: string, [filename, c_source]: [string, string]) {
    work.writeFile(
        `${checkout}/package.toml`,
        `manifest-version = 1
${common_sources}
[package]
name = 'p7'
version = '0.1.0'
source-root = 'src'
${c_options}
[targets.app]
kind = 'executable'
root-module = 'app'
`,
    );
    work.writeFile(
        `${checkout}/src/app/main.zeo`,
        "extern C fn val() -> i32; fn main() -> i32 { unsafe { return val(); } }",
    );
    work.writeFile(`${checkout}/src/native/${filename}`, c_source);
}

function editableCSourceReuse(work: Context, debug_info: boolean, from_checkout: boolean) {

    const first = "first";
    const second = "second-checkout";
    let answer = "src/native/answer.h";
    const bonus = "src/native/bonus.c";
    let manifest = `manifest-version = 1
common-sources = ['src/native/Answer.c']
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/native/bonus.c']
include-dirs = ['src/include']
[targets.app]
kind = 'executable'
root-module = 'app'
`;
    if (!debug_info) {
        manifest += `[profiles.iteration]
debug-info = false
`;
    }
    for (const checkout of [first, second]) {
        work.writeFile(`${checkout}/package.toml`, manifest);
        work.writeFile(
            `${checkout}/src/app/main.zeo`,
            `extern C fn answer() -> i32; extern C fn bonus() -> i32;
fn main() -> i32 { unsafe { return answer() + bonus(); } }
`,
        );
        work.writeFile(
            `${checkout}/src/native/Answer.c`,
            `#include "answer.h"
int answer(void) { return ANSWER; }
`,
        );
        work.writeFile(`${checkout}/${answer}`, `#define ANSWER 40
`);
        work.writeFile(
            `${checkout}/src/include/bonus.h`,
            `#define BONUS 2
`,
        );
        work.writeFile(
            `${checkout}/${bonus}`,
            `#include "bonus.h"
int bonus(void) { return BONUS + 0; }
`,
        );
    }
    for (const relative of [answer, bonus]) {
        setMtime(work.path(join(second, relative)), 1_600_000_000_000);
    }
    const build = (checkout: string, cache: string) => buildEditableNativeCheckout(work, checkout, cache, from_checkout);
    const [cold, code, stderr] = build(first, "cache");
    assert.deepEqual(code, 42);
    assert.deepEqual(cold["native_source_objects_compiled"], 2);
    if (stderr.includes("toolchain: native reuse disabled")) {
        throw new UnavailableCase("the selected toolchain disables native reuse");
    }
    const check = (checkout: string, expected_code: number, reused: number, compiled: number) => {
        const [counts, code, stderr] = build(checkout, "cache");
        assert.deepEqual(code, expected_code, stderr);
        assert.deepEqual((counts["native_source_objects_reused"] ?? 0), reused, stderr);
        assert.deepEqual((counts["native_source_objects_compiled"] ?? 0), compiled, stderr);
        return counts;
    };
    const relocated = check(second, 42, 2, 0);
    const link_cache = !stderr.includes("final-image cache unavailable");
    if (link_cache) {
        assert.deepEqual((relocated["links"] ?? 0), 0);
        assert.deepEqual(relocated["reused_links"], 1);
    }
    if (debug_info && link_cache) {
        const object = readDirectory(work.path("cache/native-objects")).find((path) => extension(path) === "o");
        // The debug map uses whole seconds. Wait for the next second
        // boundary so recovering the object changes its timestamp.
        assert.ok(object, "missing native object in shared cache");
        const modified = statSync(object).mtimeMs;
        const remaining = (Math.floor(modified / 1000) + 1) * 1000 - Date.now();
        if (remaining > 0) Atomics.wait(sleepCell, 0, 0, remaining);

        unlinkSync(object);
        assert.deepEqual(check(second, 42, 1, 1)["links"], 1);
        assert.deepEqual(check(second, 42, 2, 0)["links"], 0);
    }

    answer = join(work.path(second), answer);
    const modified = statSync(answer).mtimeMs;
    const edit_header = (value: number) => {
        writeFileSync(answer, `#define ANSWER ${value}
`);
        setMtime(answer, modified);
    };
    edit_header(41);
    check(second, 43, 1, 1);

    edit_header(40);
    check(first, 42, 1, 1);
    renameSync(work.path(first), work.path("moved"));
    check(second, 42, 2, 0);
    edit_header(42);
    check(second, 44, 1, 1);
    const bonus_path = join(work.path(second), bonus);
    const source_mtime = statSync(bonus_path).mtimeMs;
    work.writeFile(
        `${second}/${bonus}`,
        `#include "bonus.h"
int bonus(void) { return BONUS + 1; }
`,
    );
    setMtime(bonus_path, source_mtime);
    check(second, 45, 1, 1);

    // A stale portable closure must not hide the physical object compiled
    // after a header first observes the checkout's filename.
    writeFileSync(answer, `#define ANSWER (42 + 0 * sizeof(__FILE__))
`);
    check(second, 45, 1, 1);
    const warm = check(second, 45, 2, 0);
    assert.deepEqual(build(second, "fresh")[1], 45);
    const [fresh_warm, fresh_warmCode, fresh_warmStderr] = build(second, "fresh");
    assert.deepEqual(fresh_warmCode, 45, fresh_warmStderr);
    assert.deepEqual(fresh_warm["native_source_objects_reused"], 2, fresh_warmStderr);
    assert.deepEqual((fresh_warm["native_source_objects_compiled"] ?? 0), 0);
    if (link_cache) {
        assert.deepEqual((warm["links"] ?? 0), 0);
        assert.deepEqual((fresh_warm["links"] ?? 0), 0);
    }
}

function buildEditableNativeCheckout(work: Context, checkout: string, cache: string, from_checkout: boolean) {
    return buildEditableNativeCheckoutWith(work, checkout, cache, from_checkout);
}

function buildEditableNativeCheckoutWith(work: Context, checkout: string, cache: string, from_checkout: boolean, extraEnv: Record<string, string> = {}) {
    const directory = work.path(checkout);
    const output = join(directory, `app${exeSuffix}`);
    const [cwd, manifest, shared] = (from_checkout ? [directory, "package.toml", ".."] : [work.cwd, join(directory, "package.toml"), work.cwd]);
    const build = work.zeo(["build", manifest, "-o", output, "--cache-dir", join(shared, cache),
        "--package-cache", join(shared, "packages"), "--profile", "iteration", "--runtime-checks", "on",
        "--explain", "--timings"], {
        cwd,
        clearEnv: appleArm,
        env: { ...(appleArm ? appleCompilerEnv() : {}), ...extraEnv },
    });
    const counts = timingCounts(build);
    const stderr = build.stderr;
    const code = work.execute(output, []).status;
    return [counts, code, stderr] as const;
}

function checkHiddenNativeInputs(work: Context) {
    const driver = macos ? "/usr/bin/clang" : "/usr/bin/cc";
    const wrapper = work.path("cc-by-directory");
    writeSource(wrapper, `#!/bin/sh
case "$PWD" in
  */first/src/native) flag=-fsigned-char ;;
  *) flag=-funsigned-char ;;
esac
exec ${driver} "$flag" "$@"
`);
    chmodSync(wrapper, 0o755);
    const check = (checkout: string, cache: string, CC: string, expected: number) => {
        const [counts, result, log] = buildEditableNativeCheckoutWith(work, checkout, cache, true, { CC });
        assert.equal(result, expected, log);
        assert.equal(counts.native_source_objects_compiled, 1, log);
    };
    for (const checkout of ["first", "second"]) {
        work.writeFile(`${checkout}/package.toml`, `manifest-version = 1
common-sources = ['src/native/val.c']
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`);
        work.writeFile(`${checkout}/src/app/main.zeo`, "extern C fn val() -> i32; fn main() -> i32 { unsafe { return val(); } }\n");
        work.writeFile(`${checkout}/src/native/val.c`, "int val(void) { return (char)-1 < 0 ? 42 : 43; }\n");
    }
    check("first", "wrapper-cache", wrapper, 42);
    check("second", "wrapper-cache", wrapper, 43);
    check("second", "wrapper-clean", wrapper, 43);

    // The assembler reads this file without adding it to the C depfile.
    const symbol = macos ? "_selected" : "selected";
    work.writeFile("second/src/native/val.c", String.raw`#pragma mark - Don't optimize
__asm__("\056" "include " "\"value.s\"");
extern const unsigned char selected[];
int val(void) { return selected[0]; }
`);
    for (const value of [42, 43]) {
        work.writeFile("second/src/native/value.s", `.data\n.globl ${symbol}\n${symbol}:\n.byte ${value}\n.text\n`);
        check("second", "assembly-cache", driver, value);
    }
    check("second", "assembly-clean", driver, 43);
}

export const native_artifacts = {
    builds_transitive_native_c_sources_from_manifests(work: Context) {
        const app = work.path("app");
        const native = work.path("native");
        mkdirSync(join(app, "src/app"), { recursive: true });
        mkdirSync(join(native, "src/native"), { recursive: true });
        writeSource(
            join(app, "package.toml"),
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
native = { path = '../native' }
[targets.app]
kind = 'executable'
root-module = 'app'
[targets.test_native]
kind = 'executable'
root-module = 'tests.native'
`,
        );
        writeSource(
            join(native, "package.toml"),
            `manifest-version = 1
native-sources = ['src/native/answer.c']
[package]
name = 'native'
version = '0.1.0'
source-root = 'src'
`,
        );
        writeSource(
            join(app, "src/app/main.zeo"),
            "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
        );
        mkdirSync(join(app, "src/tests/native"), { recursive: true });
        writeSource(join(app, "src/tests/native/main.zeo"), "extern C fn answer() -> i32; fn main() -> i32 { unsafe { if answer() == 42 { return 0; } return 1; } }");
        writeSource(join(native, "src/native/answer.h"), `#define ANSWER 42
`);
        writeSource(
            join(native, "src/native/answer.c"),
            `#include "answer.h"
int answer(void) { return ANSWER; }
`,
        );
        const manifest = join(app, "package.toml");
        success(work.zeo(["lock", manifest]));
        const output = work.path(`program${exeSuffix}`);
        const build = () => {
            return work.zeo(["build", manifest, "-o", output, "--target", "app", "--locked", "--explain"]);
        };
        success(build());
        exitCode(work.execute(output, []), 42);
        const warm = build();
        success(warm);
        if (windows) {
            assert.ok(warm.stderr.includes("link: reused"), warm.stderr);
        }
        success(
            work.zeo(["test", manifest, "--target", "test_native", "--locked"]),
        );
        assert.equal(work.zeo(["run", manifest, "--target", "app", "--locked"]).status, 42);
        writeSource(join(native, "src/native/answer.h"), `#define ANSWER 43
`);
        success(build());
        exitCode(work.execute(output, []), 43);
    },

    selects_and_verifies_published_host_native_assets(work: Context) {
        const app = work.path("app");
        const store = work.path("store");
        const native = join(store, "team/native/0.1.0");
        mkdirSync(join(app, "src/app"), { recursive: true });
        mkdirSync(join(native, "src/native"), { recursive: true });
        const host = (((windows && process.arch === "arm64")) ? "windows-arm64" : ((windows) ? "windows-x64" : (((process.platform === "linux" && process.arch === "arm64")) ? "linux-arm64" : (((macos && process.arch === "arm64")) ? "macos-arm64" : "linux-x64"))));
        const extension = ((windows) ? "obj" : "o");
        const source = join(native, "src/native/answer.c");
        const object = join(native, `src/native/answer.${extension}`);
        writeSource(source, `int answer(void) { return 42; }
`);
        const compiler = (process.env.CC ?? (windows ? "cl" : "cc"));
        success(work.execute(compiler, windows
            ? ["/nologo", "/std:c11", "/c", source, `/Fo${object}`]
            : ["-std=c11", "-c", source, "-o", object]));

        writeSource(
            join(native, "package.toml"),
            `manifest-version = 1
[native-assets.${host}]
link-inputs = ['src/native/answer.${extension}']
[package]
name = 'native'
version = '0.1.0'
source-root = 'src'
`,
        );
        writeSource(
            join(app, "package.toml"),
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
native = { registry = 'team', package = 'native', version = '0.1.0' }
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        writeSource(
            join(app, "src/app/main.zeo"),
            "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
        );
        const manifest = join(app, "package.toml");
        success(
            work.zeo(["lock", manifest, "--package-cache", store]),
        );
        const output = work.path(`program${exeSuffix}`);
        const build = () => {
            return work.zeo(["build", manifest, "-o", output, "--target", "app", "--locked", "--package-cache", store]);
        };
        success(build());
        exitCode(work.execute(output, []), 42);
        writeSource(object, Buffer.from("damaged", "latin1"));
        const invalid = build();
        assert.ok(invalid.status !== 0);
        assert.ok(invalid.stderr.includes("integrity"));
    },

    reuses_validated_msvc_image_and_relinks_changed_native_input(work: Context) {
        const compiler = (process.env["CC"] ?? "cl");
        if (basename(compiler, extname(compiler)).toLowerCase() !== "cl") {
            throw new UnavailableCase("requires the MSVC cl driver");
        }
        const source = work.path("main.zeo");
        writeSource(source, `fn main() -> i32 { return 42; }
`);
        const c = work.path("extra.c");
        const object = work.path("extra.obj");
        const output = work.path("app.exe");
        const compile = (value: number) => {
            writeSource(c, `int extra(void) { return ${value}; }
`);
            success(
                work.execute(compiler, ["/nologo", "/c", c, `/Fo${object}`]),
            );
        };
        const build = () => {
            const result = work.build(source, output, "executable", [object]);
            success(result);
            return result.stderr;
        };
        compile(1);
        assert.ok(build().includes("link: linked"));
        let warm = build();
        assert.ok(warm.includes("link: reused"), warm);
        compile(2);
        const changed = build();
        assert.ok(changed.includes("link: linked"), changed);
        warm = build();
        assert.ok(warm.includes("link: reused"), warm);
    },

    relinks_when_an_implicit_msvc_library_changes(work: Context) {
        const compiler = (process.env["CC"] ?? "cl");
        if (basename(compiler, extname(compiler)).toLowerCase() !== "cl") {
            throw new UnavailableCase("requires the MSVC cl driver");
        }
        const source = work.path("main.zeo");
        writeSource(source, `fn main() -> i32 { return 42; }
`);
        const caller = work.path("caller.c");
        const caller_object = work.path("caller.obj");
        writeSource(
            caller,
            `#pragma comment(lib, "external.lib")
extern int external(void); int call_external(void) { return external(); }
`,
        );
        success(
            work.execute(compiler, ["/nologo", "/c", caller, `/Fo${caller_object}`]),
        );
        const library_source = work.path("external.c");
        const library_object = work.path("external.obj");
        const library = work.path("external.lib");
        const write_library = (value: number) => {
            writeSource(
                library_source,
                `int external(void) { return ${value}; }
`,
            );
            success(
                work.execute(compiler, ["/nologo", "/c", library_source, `/Fo${library_object}`]),
            );
            const archiver = join(dirname(compiler), "lib.exe");
            success(
                work.execute(archiver, ["/NOLOGO", `/OUT:${library}`, library_object]),
            );
        };
        const output = work.path("app.exe");
        const library_path = [work.cwd, process.env.LIB ?? ""].join(delimiter);
        const build = () => {
            const result = work.zeo(["build", source, "-o", output, "--link-input", caller_object, "--explain"], { env: { "LIB": library_path } });
            success(result);
            return result.stderr;
        };
        write_library(1);
        assert.ok(build().includes("link: linked"));
        let warm = build();
        assert.ok(warm.includes("link: reused"), warm);
        write_library(2);
        const changed = build();
        assert.ok(changed.includes("link: linked"), changed);
        warm = build();
        assert.ok(warm.includes("link: reused"), warm);
    },

    builds_static_and_shared_libraries_with_explicit_exports(work: Context) {
        const source = work.path("library.zeo");
        writeSource(
            source,
            `
fn identity<T>(value: T) -> T { return move value; }
export C fn answer_a() -> i32 { return identity::<i32>(20); }
export C fn answer_b() -> i32 { return identity::<i32>(22); }
`,
        );
        const c = work.path("consumer.c");
        writeSource(c, `#include <stdint.h>
int32_t answer_a(void); int32_t answer_b(void);
int main(void) { return answer_a() + answer_b(); }
`);
        for (const [kind, extension] of [
            ["static-library", windows ? "lib" : "a"],
            ["shared-library", dllExtension],
        ]) {
            const library = work.path(`answers.${extension}`);
            for (let _ = 0; _ < 2; _++) {
                const output = work.build(source, library, kind, []);
                success(output);
                const log = output.stdout + output.stderr;
                assert.deepEqual(lines(log).filter((line) => line.startsWith("specialization ")).length, 1, log);
            }
            const link_library = ((windows) && kind === "shared-library" ? withExtension(library, "lib") : library);
            assert.ok(isFile(link_library));
            let consumer = work.native([c, link_library], false);
            exitCode(work.execute(consumer, []), 42);
            const shipping = work.zeo(["build", source, "-o", library, "--kind", kind, "--profile", "shipping"]);
            success(shipping);
            consumer = work.native([c, link_library], true);
            exitCode(work.execute(consumer, []), 42);
            if (kind === "static-library") {
                const zeo = work.path("consumer.zeo");
                writeSource(zeo, "extern C fn answer_a() -> i32; extern C fn answer_b() -> i32; fn main() -> i32 { unsafe { return answer_a() + answer_b(); } }");
                const executable = work.path(`zeo-consumer${exeSuffix}`);
                success(work.build(zeo, executable, "executable", [library]));
                exitCode(work.execute(executable, []), 42);
                writeSource(source, "export C fn answer_a() -> i32 { return 21; } export C fn answer_b() -> i32 { return 22; }");
                success(work.build(source, library, kind, []));
                success(work.build(zeo, executable, "executable", [library]));
                exitCode(work.execute(executable, []), 43);
                writeSource(source, "fn identity<T>(value: T) -> T { return move value; } export C fn answer_a() -> i32 { return identity::<i32>(20); } export C fn answer_b() -> i32 { return identity::<i32>(22); }");
            }
        }
    },

    macos_shared_library_loads_beside_its_consumer_and_rejects_undefined_symbols(work: Context) {
        const source = work.writeFile("answer.zeo", "export C fn answer() -> i32 { return 42; }");
        success(
            work.zeo(["build", source, "--kind", "shared-library"]),
        );
        const library = work.path("build/libanswer.dylib");
        assert.ok(isFile(library));

        const driver = work.writeFile(
            "consumer.c",
            `#include <stdint.h>
int32_t answer(void);
int main(void) { return answer(); }
`,
        );
        const consumer = work.path("build/consumer");
        const compiler = (process.env["CC"] ?? "cc");
        success(
            work.execute(compiler, [driver, library, "-o", consumer]),
        );

        const relocated = work.path("relocated");
        renameSync(work.path("build"), relocated);
        exitCode(work.execute(join(relocated, "consumer"), [], { cwd: work.cwd }), 42);

        const unresolved = work.writeFile(
            "unresolved.zeo",
            `extern C fn missing_native_symbol() -> i32;
export C fn answer() -> i32 { unsafe { return missing_native_symbol(); } }`,
        );
        const output = work.path("libunresolved.dylib");
        const result = work.build(unresolved, output, "shared-library", []);
        const report = result.stderr;
        assert.ok(result.status !== 0, report);
        assert.ok(report.toLowerCase().includes("undefined symbol") && report.includes("missing_native_symbol"), report);
        assert.ok(!existsSync(output));
    },

    translates_cpp_exceptions_inside_a_native_wrapper(work: Context) {
        const cpp = work.path("wrapper.cpp");
        writeSource(
            cpp,
            `
#include <stdint.h>
struct Outcome { bool ok; int32_t value; };
extern "C" Outcome cpp_calculate(int32_t value) noexcept {
    try { if (value < 0) throw value; return Outcome{true, value}; }
    catch (...) { return Outcome{false, 0}; }
}
`,
        );
        const compiler = (process.env.CXX ?? (windows ? "cl" : "c++"));
        const object = work.path(windows ? "wrapper.obj" : "wrapper.o");
        success(work.execute(compiler, windows
            ? ["/nologo", "/EHsc", "/TP", "/c", `/Fo${object}`, cpp]
            : ["-std=c++11", "-c", "-o", object, cpp]));

        const source = work.path("wrapper.zeo");
        writeSource(source, `
repr(C) struct Outcome { pub ok: bool, pub value: i32 }
extern C fn cpp_calculate(value: i32) -> Outcome;
fn checked(value: i32) -> Result<i32, i32> {
    // C++ catches every exception and returns a fully initialized outcome.
    unsafe { const result = cpp_calculate(value); if result.ok { return Result.Ok(result.value); } return Result.Err(7); }
}
export C fn translated(value: i32) -> i32 {
    match checked(value) { Result.Ok(answer) => { return answer; } Result.Err(code) => { return 0 - code; } }
}
`);
        const library = work.path(windows ? "translated.lib" : "translated.a");
        success(work.build(source, library, "static-library", [object]));
        const driver = work.path("consumer.cpp");
        writeSource(driver, `#include <stdint.h>
extern "C" int32_t translated(int32_t);
int main() { return translated(-1) == -7 ? translated(42) : 1; }
`);
        const executable = work.path(`cpp-consumer${exeSuffix}`);
        success(work.execute(compiler, windows
            ? ["/nologo", "/EHsc", `/Fe${executable}`, driver, library]
            : ["-o", executable, driver, library]));

        exitCode(work.execute(executable, []), 42);
    },

    validates_library_kind_and_link_inputs(work: Context) {
        const source = work.path("input.zeo");
        writeSource(source, "fn helper() -> i32 { return 42; }");
        const library = work.path("empty.lib");
        let result = work.build(source, library, "static-library", []);
        assert.ok(result.status !== 0);
        assert.ok(result.stderr.includes("at least one export C"));
        assert.ok(!existsSync(library));
        writeSource(source, "export C fn answer() -> i32 { return 42; }");
        success(work.build(source, library, "static-library", []));
        result = work.build(source, library, "executable", []);
        assert.ok(result.status !== 0);
        assert.ok(result.stderr.includes("missing entry point"));
        result = work.build(source, library, "static-library", [source]);
        assert.ok(result.status !== 0);
        assert.ok(result.stderr.includes("requires an object"));
    },

    artifact_kind_changes_invalidate_native_artifacts(work: Context) {
        const source = work.path("input.zeo");
        writeSource(source, "export C fn answer() -> i32 { return 42; }");
        const static_library = work.path("answer.lib");
        success(work.build(source, static_library, "static-library", []));
        const shared_library = work.path(`answer.${dllExtension}`);
        const result = work.build(source, shared_library, "shared-library", []);
        success(result);
        const changed = result.stderr;
        assert.ok(changed.includes("object /input.zeo: artifact kind changed"), changed);
        assert.ok(changed.includes("object /input.zeo: compiled"), changed);
        assert.ok(changed.includes("link: artifact kind changed"), changed);
        assert.ok(changed.includes("link: linked"), changed);
    },

    restores_import_library_when_the_dll_is_locked(work: Context) {
        const source = work.path("library.zeo");
        const library = work.path("api.dll");
        writeSource(source, "export C fn original() -> i32 { return 42; }");
        success(work.build(source, library, "shared-library", []));
        const previous_import = readFileSync(withExtension(library, "lib"));
        const previous_dll = readFileSync(library);
        writeSource(source, "export C fn replacement() -> i32 { return 43; }");
        const lockAndBuild = work.writeFile("lock-and-build.ps1", `
$ErrorActionPreference = 'Stop'
$lock = [System.IO.File]::Open($env:ZEO_INTEROP_DLL, 'Open', 'Read', 'Read')
try {
    $arguments = @(ConvertFrom-Json -InputObject $env:ZEO_INTEROP_BUILD_ARGS)
    & $env:ZEO_INTEROP_COMPILER @arguments
    $code = $LASTEXITCODE
    $importLibrary = [System.IO.Path]::ChangeExtension($env:ZEO_INTEROP_DLL, 'lib')
    $importBytes = [System.IO.File]::ReadAllBytes($importLibrary)
    Write-Output ('locked import: ' + [System.Convert]::ToBase64String($importBytes))
    Write-Output "locked build exit: $code"
} finally {
    $lock.Dispose()
}
`);
        const result = work.execute("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", lockAndBuild], {
            env: {
                ZEO_INTEROP_DLL: library,
                ZEO_INTEROP_COMPILER: work.compiler,
                ZEO_INTEROP_BUILD_ARGS: JSON.stringify(["build", source, "-o", library, "--kind", "shared-library", "--explain"]),
            },
        });
        success(result);
        assert.match(result.stdout, /^locked build exit: [1-9]\d*\r?$/m, result.stderr);
        const importSnapshot = lines(result.stdout).find(line => line.startsWith("locked import: "));
        assert.equal(importSnapshot, `locked import: ${previous_import.toString("base64")}`);
        assert.deepEqual(readFileSync(library), previous_dll);
    },

    emits_a_manifest_library_and_rejects_a_conflicting_cli_kind(work: Context) {
        mkdirSync(work.path("src"));
        writeSource(
            work.path("src/api.zeo"),
            "export C fn answer() -> i32 { return 42; }",
        );
        const manifest = work.path("package.toml");
        writeSource(manifest, `manifest-version = 1
[package]
name = 'api'
version = '1.0.0'
source-root = 'src'
[targets.api]
kind = 'shared-library'
root-module = ''
`);
        const output = work.path("generated");
        success(
            work.zeo(["emit-c", manifest, "-o", output]),
        );
        const [entry] = readDirectory(output);
        assert.ok(entry, "missing emitted C source");
        const generated = readText(entry);
        assert.ok(generated.includes("ZEO_EXPORT int32_t answer(void)"));
        assert.ok(!generated.includes("int main(void)"));
        const result = work.build(manifest, work.path("bad.exe"), "executable", []);
        assert.ok(result.status !== 0);
        assert.ok(result.stderr.includes("conflicts with the selected manifest target"));
    },

    uppercase_source_alias_reports_duplicate_before_extension_error(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        writeSource(
            work.path("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }",
        );
        const original = "src/long_manifest_source_file.c";
        writeSource(work.path(original), "int answer(void) { return 42; }");
        const short = work.execute("cmd.exe", ["/d", "/c", "for", "%I", "in", "(src\\long_manifest_source_file.c)", "do", "@echo", "%~snxI"], { cwd: work.cwd });
        success(short);
        const name = short.stdout.trim().toUpperCase();
        assert.ok(name.length !== 0);
        let alias = `src/${name}`;
        if (name.toLowerCase() === "long_manifest_source_file.c") {
            alias = "src/ALIAS.C";
            linkSync(work.path(original), work.path(alias));
        }
        const originalFile = statSync(work.path(original), { bigint: true });
        const aliasFile = statSync(work.path(alias), { bigint: true });
        assert.equal(aliasFile.dev, originalFile.dev);
        assert.equal(aliasFile.ino, originalFile.ino);
        for (const [sources, expected] of [
            [`'${original}', '${alias}'`, "duplicate source"],
            [`'${alias}'`, "c.sources must be .c files under source-root"],
        ]) {
            writeSource(
                work.path("package.toml"),
                `manifest-version = 1
[package]
name = 'example'
version = '0.1.0'
source-root = 'src'
[c]
sources = [${sources}]
[targets.app]
kind = 'executable'
root-module = 'app'
`,
            );
            for (const command of ["check", "build"]) {
                const result = work.zeo([command, "package.toml"], { cwd: work.cwd });
                const report = result.stderr;
                assert.ok(result.status !== 0 && report.includes(expected), `${command}: ${sources}
${report}`);
            }
        }
    },

    rejects_hard_linked_native_sources_in_check_and_build(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        writeSource(
            work.path("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }",
        );
        const original = work.path("src/original.c");
        writeSource(original, "int answer(void) { return 42; }");
        for (const alias of ["src/alias.c", "src/alias.cpp"]) {
            linkSync(original, work.path(alias));
        }
        const packageFields = `
[package]
name = 'example'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`;
        for (const [legacy, foreign] of [
            ["", `[c]
sources = ['src/original.c', 'src/alias.c']`],
            ["native-sources = ['src/original.c']", `[c]
sources = ['src/alias.c']`],
            ["common-sources = ['src/original.c']", `[cpp]
sources = ['src/alias.cpp']`],
            [`common-sources = ['src/original.c']
wasi-sources = ['src/alias.c']`, ""],
            ["", `[c]
sources = ['src/original.c']
` + `[c.windows-x64]
sources = ['src/alias.c']
` + `[c.windows-arm64]
sources = ['src/alias.c']
` + `[c.linux-x64]
sources = ['src/alias.c']
` + `[c.linux-arm64]
sources = ['src/alias.c']
` + `[c.macos-arm64]
sources = ['src/alias.c']`],
        ]) {
            if (foreign.includes("[c.windows-x64]") && !(((process.arch === "x64" && (windows || process.platform === "linux")) || (process.arch === "arm64" && (windows || process.platform === "linux" || macos))))) {
                continue;
            }
            writeSource(
                work.path("package.toml"),
                `manifest-version = 1
${legacy}${packageFields}${foreign}`,
            );
            for (const command of ["check", "build"]) {
                const result = work.zeo([command, "package.toml"], { cwd: work.cwd });
                const report = result.stderr;
                assert.ok(result.status !== 0 && report.includes("duplicate source"), `${command}: ${legacy}
${foreign}
${report}`);
            }
        }
    },

    builds_distinct_kelvin_sign_and_ascii_c_filenames(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        writeSource(
            work.path("src/app/main.zeo"),
            "extern C fn first() -> i32; extern C fn second() -> i32; fn main() -> i32 { unsafe { return first() + second(); } }",
        );
        for (const [path, source] of [
            ["src/K.c", "int first(void) { return 40; }"],
            ["src/k.c", "int second(void) { return 2; }"],
            ["src/host.c", "int host(void) { return 0; }"],
        ]) {
            writeSource(work.path(path), source);
        }
        writeSource(
            work.path("package.toml"),
            `manifest-version = 1
wasi-sources = ['src/k.c']
` + `[package]
name = 'example'
version = '0.1.0'
source-root = 'src'
` + `[c]
sources = ['src/K.c', 'src/k.c']
` + `[c.windows-x64]
sources = ['src/host.c']
` + `[c.linux-x64]
sources = ['src/host.c']
` + `[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        success(
            work.zeo(["check", "package.toml"], { cwd: work.cwd }),
        );
        success(
            work.zeo(["build", "package.toml", "-o", "app.exe"], { cwd: work.cwd }),
        );
        exitCode(work.execute(work.path("app.exe"), []), 42);
    },

    rejects_package_c_source_aliases_in_check_and_build(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        writeSource(
            work.path("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }",
        );
        writeSource(work.path("src/a.c"), "int answer(void) { return 42; }");
        let aliases = [`[c]
sources = ['src/a.c']
[c.windows-x64]
sources = ['src/A.c']`, `[c]
sources = ['src/./a.c', 'src/a.c']`, `[c]
sources = ['src\\a.c', 'src/a.c']`];
        if (windows) {
            aliases.push(`[c]
sources = ['src/a.c', 'src/A.c']`);
        }
        for (const c of aliases) {
            writeSource(
                work.path("package.toml"),
                `manifest-version = 1
[package]
name = 'example'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
${c}
`,
            );
            for (const command of ["check", "build"]) {
                const result = work.zeo([command, "package.toml"], { cwd: work.cwd });
                const report = result.stderr;
                assert.ok(result.status !== 0 && report.includes("duplicate source"), `${command}: ${c}
${report}`);
            }
        }
    },

    wasm_builds_require_a_backend_for_any_host_c_sources(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        writeSource(
            work.path("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }",
        );
        writeSource(work.path("src/a.c"), "int answer(void) { return 42; }");
        for (const host of [
            "c",
            "c.linux-x64",
            "c.windows-x64",
            "c.windows-arm64",
            "c.linux-arm64",
            "c.macos-arm64",
        ]) {
            writeSource(
                work.path("package.toml"),
                `manifest-version = 1
[package]
name = 'host-c'
version = '0.1.0'
source-root = 'src'
[${host}]
sources = ['src/a.c']
[targets.freestanding]
kind = 'executable'
root-module = 'app'
platform = 'wasm32-freestanding'
[targets.wasi]
kind = 'component'
root-module = 'app'
platform = 'wasm32-wasip3'
world = 'wasi:cli/command@0.3.0'
`,
            );
            for (const [target, platform] of [
                ["freestanding", "wasm32-freestanding"],
                ["wasi", "wasm32-wasip3"],
            ]) {
                const result = work.zeo(["build", "package.toml", "--target", target], { cwd: work.cwd });
                const report = result.stderr;
                assert.ok(result.status !== 0, `${host}: ${target}`);
                assert.ok(report.includes(`has host native code but no wasi-sources backend for ${platform}`), `${host}: ${report}`);
            }
        }
    },

    package_c_options_drive_imports_compilation_and_cache(work: Context) {
        if (!nativeOverlay()) throw new UnavailableCase("no package overlay for this host");

        for (const directory of ["app", "native", "first include", "host include"]) {
            mkdirSync(join(work.path("src"), directory), { recursive: true });
        }
        const manifest = work.path("package.toml");
        const write_manifest = (offset: number) => {
            writeSource(
                manifest,
                `
manifest-version = 1
[package]
name = 'c-settings'
version = '0.1.0'
source-root = 'src'
[c]
include-dirs = ['src/first include']
sources = ['./src/native/base.c']
language-standard = 'c17'
defines = { OFFSET = '1', LABEL = '"a b"', EMPTY = '' }
[c.windows-x64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = { OFFSET = '${offset}' }
[c.windows-arm64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = { OFFSET = '${offset}' }
[c.linux-x64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = { OFFSET = '${offset}' }
[c.linux-arm64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = { OFFSET = '${offset}' }
[c.macos-arm64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = { OFFSET = '${offset}' }
[targets.app]
kind = 'executable'
root-module = 'app'
`,
            );
        };
        write_manifest(40);
        const write = (file: string, source: string) => writeSource(work.path(file), source);
        write(
            "src/host include/api.h",
            `#include <value.h>
enum { NEGATIVE = -1, EXPECTED = OFFSET + VALUE };
int answer(void);
`,
        );
        write("src/host include/value.h", `#define VALUE 2
`);
        write("src/native/base.c", `int base(void) { return 0; }
`);
        write(
            "src/native/host.c",
            `#include <api.h>
` + `#define STRINGIZE_DIRECT(x) #x
#define STRINGIZE(x) STRINGIZE_DIRECT(x)
` + `_Static_assert(sizeof(STRINGIZE(EMPTY)) == 1, "empty macro replacement");
` + `_Static_assert(sizeof(LABEL) == 4, "quoted macro replacement");
` + `int base(void);
` + `int answer(void) { return base() + EXPECTED; }
`,
        );
        write(
            "src/app/main.zeo",
            `c import api from "api.h" { EXPECTED; answer; }
` + `fn main() -> i32 { unsafe { if api.EXPECTED != api.answer() { return 1; } return api.answer(); } }
`,
        );
        const output = work.path(`program${exeSuffix}`);
        const cache = work.path("cache");
        const build = (step: string, expected: number, counters: Record<string, number>,
            cacheDir = cache, executable = output) => {
            const result = work.zeo(["build", manifest, "-o", executable, "--target", "app",
                "--cache-dir", cacheDir, "--timings"]);
            const counts = timingCounts(result);
            exitCode(work.execute(executable, []), expected);
            for (const [counter, count] of Object.entries(counters)) {
                assert.equal(counts[counter] ?? 0, count, `${step}: expected ${counter}=${count}\n${result.stderr}`);
            }
        };
        const nativeObjects = () => new Map(readDirectory(join(cache, "native-objects"))
            .filter(path => extension(path) === "o").map(path => [path, readFileSync(path)]));

        const check = work.zeo(["check", manifest]);
        success(check);
        build("cold build", 42, { native_source_objects_compiled: 2 });
        build("warm build", 42, { native_source_objects_reused: 2 });
        write_manifest(41);
        build("changed manifest define", 43, { native_source_objects_compiled: 2 });
        write("src/host include/value.h", `#define VALUE 3
`);
        build("changed selected header", 44, { native_source_objects_compiled: 1 });
        const beforeShadow = windows ? undefined : nativeObjects();
        write("src/first include/value.h", `#define VALUE 4
`);
        build("new earlier header", 45, {
            native_source_objects_compiled: windows ? 2 : 1,
            native_source_objects_reused: windows ? 0 : 1,
        });
        if (beforeShadow) {
            const changedObjects = [...nativeObjects()]
                .filter(([path, bytes]) => !beforeShadow.get(path)?.equals(bytes));
            assert.equal(changedObjects.length, 1, "shadowing should update one POSIX native object");
        }
        build("clean build with shadowing header", 45, {
            native_source_objects_compiled: 2,
            native_source_objects_reused: 0,
        }, work.path("clean-cache"), work.path(`clean-program${exeSuffix}`));
    },

    reuses_native_sources_across_zeo_edits_and_invalidates_headers(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/helper"), { recursive: true });
        mkdirSync(work.path("src/native/mid"), { recursive: true });
        const manifest = work.path("package.toml");
        writeSource(
            manifest,
            `manifest-version = 1
native-sources = ['src/native/answer.c', 'src/native/bonus.c']
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        const helper = work.path("src/helper/helper.zeo");
        writeSource(helper, `pub fn scale() -> i32 { return 1; }
`);
        writeSource(
            work.path("src/app/main.zeo"),
            `use helper;
extern C fn answer() -> i32;
extern C fn bonus() -> i32;
fn main() -> i32 { unsafe { return answer() + bonus() + helper.scale(); } }
`,
        );
        const compiler = (process.env.CC ?? (windows ? "cl" : "cc"));
        const is_cl = (windows) && basename(compiler, extname(compiler))?.toLowerCase() === "cl".toLowerCase();
        const base_header = work.path("src/native/mid/leaf.h");
        if (is_cl) {
            writeSource(work.path("src/native/shadow.h"), `#define SHADOW 0
`);
            writeSource(base_header, `#define ANSWER 30
#include "shadow.h"
`);
            writeSource(
                work.path("src/native/answer.c"),
                `#include "mid/leaf.h"
int answer(void) { return ANSWER + SHADOW; }
`,
            );
        } else {
            writeSource(base_header, `#define ANSWER 30
`);
            writeSource(
                work.path("src/native/answer.c"),
                `#include "mid/leaf.h"
int answer(void) { return ANSWER; }
`,
            );
        }
        const bonus_c = work.path("src/native/bonus.c");
        writeSource(bonus_c, `int bonus(void) { return 9; }
`);
        const output = work.path(`program${exeSuffix}`);
        const build = () => {
            const result = work.zeo(["build", manifest, "-o", output, "--target", "app", "--timings"]);
            success(result);
            const stderr = result.stderr;
            const timings = (lines(stderr).find((line) => line.includes("\"kind\":\"zeo.timings.v1\"")) ?? assert.fail(`missing timings: ${stderr}`));
            return JSON.parse(timings)["counts"];
        };
        const exit_code = () => work.execute(output, []).status;

        const cold = build();
        assert.deepEqual(exit_code(), 40);
        assert.deepEqual(cold["native_source_objects_compiled"], 2);
        assert.ok(cold["native_source_objects_reused"] == null);

        const warm = build();
        assert.deepEqual(exit_code(), 40);
        assert.deepEqual(warm["native_source_objects_reused"], 2);
        assert.ok(warm["native_source_objects_compiled"] == null);

        writeSource(helper, `pub fn scale() -> i32 { return 2; }
`);
        const zeo_edit = build();
        assert.deepEqual(exit_code(), 41);
        assert.deepEqual(zeo_edit["native_source_objects_reused"], 2);
        assert.ok(zeo_edit["native_source_objects_compiled"] == null);

        writeSource(
            base_header,
            is_cl ? '#define ANSWER 32\n#include "shadow.h"\n' : "#define ANSWER 32\n",
        );
        const header_edit = build();
        assert.deepEqual(exit_code(), 43);
        assert.deepEqual(header_edit["native_source_objects_compiled"], 1);
        assert.deepEqual(header_edit["native_source_objects_reused"], 1);

        writeSource(bonus_c, `int bonus(void) { return 10; }
`);
        const source_edit = build();
        assert.deepEqual(exit_code(), 44);
        assert.deepEqual(source_edit["native_source_objects_compiled"], 1);
        assert.deepEqual(source_edit["native_source_objects_reused"], 1);

        if (is_cl) {
            writeSource(work.path("src/native/mid/shadow.h"), `#define SHADOW 3
`);
            const shadow_edit = build();
            assert.deepEqual(exit_code(), 47);
            assert.ok((shadow_edit["native_source_objects_compiled"] ?? 0) >= 1, shadow_edit);
        }
    },

    reuses_editable_c_sources_across_checkouts(work: Context) {
        editableCSourceReuse(work, false, false);
        if (!windows) checkHiddenNativeInputs(work);
    },

    bounds_apple_static_generated_preprocessing(work: Context) {
        work.writeFile("package.toml", `manifest-version = 1
[package]
name = "batch"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
`);
        work.writeFile("src/app/main.zeo", "use left; use right; fn main() -> i32 { return left.value() + right.value(); }");
        work.writeFile("src/right/right.zeo", "pub fn value() -> i32 { return 2; }");
        const build = (value: number, cache: string, misses: number, jobs: string) => {
            const result = work.zeo([
                "build", "package.toml", "--target", "app", "--profile", "iteration", "--timings", "--cache-dir", cache, "-o", "app",
            ], { clearEnv: true, env: { ...appleCompilerEnv(), ZEO_BUILD_TRACE: "1", ZEO_NATIVE_JOBS: jobs } });
            const counts = timingCounts(result);
            const line = result.stderr.split("\n").find(row => row.includes('"kind":"zeo.build.trace.v1"'));
            assert.ok(line, result.stderr);
            const trace = JSON.parse(line);
            assert.equal(trace.complete, true);
            assert.equal(counts.c_units, 3);
            assert.equal(counts.objects_reused ?? 0, 3 - misses);
            assert.equal(counts.static_dependency_captures ?? 0, misses);
            assert.equal(trace.phases.preprocess.calls, 2 * misses);
            assert.equal(trace.phases.preprocess.child_samples, 2 * misses);
            exitCode(work.execute(work.path("app"), []), value);
        };
        work.writeFile("src/left/left.zeo", "pub fn value() -> i32 { return 40; }");
        build(42, "cache", 3, "2");
        build(42, "cache", 0, "1");
        work.writeFile("src/left/left.zeo", "pub fn value() -> i32 { return 41; }");
        build(43, "cache", 1, "2");
        build(43, "clean", 3, "1");
    },

    reuses_editable_c_sources_across_checkouts_with_apple_debug_info(work: Context) {
        editableCSourceReuse(work, true, true);
    },

    reuses_editable_common_source_with_apple_sdk_headers(work: Context) {
        for (const checkout of ["first", "second-checkout"]) {
            writeAppleSdkCheckout(
                work,
                checkout,
                "common-sources = ['src/native/Host.c']",
                `[c]
include-dirs = ['src/native']`,
                ["Host.c", `#include "host.h"
#include <stdio.h>
int val(void) { return VALUE + 0; }
`],
            );
            work.writeFile(
                `${checkout}/src/native/host.h`,
                `#define VALUE 42
`,
            );
        }
        const build = (checkout: string, cache: string) => buildEditableNativeCheckout(work, checkout, cache, true);
        for (const file of ["host.h", "Host.c"]) {
            setMtime(work.path(join("second-checkout/src/native", file)), 1_600_000_000_000);
        }
        const [cold, coldCode, coldStderr] = build("first", "cache");
        assert.deepEqual(coldCode, 42, coldStderr);
        assert.deepEqual(cold["native_source_objects_compiled"], 1, coldStderr);
        renameSync(work.path("first"), work.path("moved"));
        const check = (expected: number, hits: number, misses: number, links: number) => {
            const [counts, code, stderr] = build("second-checkout", "cache");
            assert.deepEqual(code, expected, stderr);
            assert.deepEqual((counts["native_source_objects_reused"] ?? 0), hits, stderr);
            assert.deepEqual((counts["native_source_objects_compiled"] ?? 0), misses, stderr);
            assert.deepEqual((counts["links"] ?? 0), links, stderr);
            return counts;
        };
        assert.deepEqual(check(42, 1, 0, 0)["reused_links"], 1);

        const edit = (name: string, from: string, to: string) => {
            const path = join(work.path("second-checkout/src/native"), name);
            const text = readText(path);
            const edited = text.replaceAll(from, to);
            assert.notDeepEqual(text, edited);
            assert.deepEqual(text.length, edited.length);
            const modified = statSync(path).mtimeMs;
            writeFileSync(path, edited);
            setMtime(path, modified);
            assert.deepEqual(statSync(path).mtimeMs, modified);
        };
        edit("host.h", "42", "43");
        check(43, 0, 1, 1);
        edit("Host.c", "+ 0", "+ 1");
        check(44, 0, 1, 1);
        check(44, 1, 0, 0);
        assert.deepEqual(build("second-checkout", "clean")[1], 44);
    },

    revalidates_apple_sdk_lookups_in_relocated_c_include_roots(work: Context) {
        for (const checkout of ["first", "second", "third"]) {
            writeAppleSdkCheckout(
                work,
                checkout,
                "",
                `[c]
sources = ['src/native/host.c']
include-dirs = ['early', 'late']`,
                ["host.c", `#include <host.h>
#include <stdio.h>
int val(void) { return VALUE; }
`],
            );
            mkdirSync(join(work.path(checkout), "early"));
            work.writeFile(`${checkout}/late/host.h`, `#define VALUE 42
`);
        }
        const build = (checkout: string, cache: string) => buildEditableNativeCheckout(work, checkout, cache, true);
        assert.deepEqual(build("first", "cache")[1], 42);
        renameSync(work.path("first"), work.path("moved"));
        const [warm, warmCode, warmStderr] = build("second", "cache");
        assert.deepEqual(warmCode, 42, warmStderr);
        assert.deepEqual(warm["native_source_objects_reused"], 1, warmStderr);
        assert.deepEqual(warm["reused_links"], 1, warmStderr);

        // These directories are outside source-root, so package path membership
        // cannot detect the new earlier lookup or the missing selected header.
        work.writeFile("third/early/host.h", `#define VALUE 43
`);
        const [shadow, shadowCode, shadowStderr] = build("third", "cache");
        assert.deepEqual(shadowCode, 43, shadowStderr);
        assert.deepEqual(shadow["native_source_objects_compiled"], 1, shadowStderr);
        assert.deepEqual(build("third", "clean")[1], shadowCode);
        unlinkSync(work.path("third/early/host.h"));
        const [unshadowed, unshadowedCode, unshadowedStderr] = build("third", "cache");
        assert.deepEqual(unshadowedCode, 42, unshadowedStderr);
        assert.deepEqual(unshadowed["native_source_objects_compiled"], 1, unshadowedStderr);
    },

    preserves_apple_sdk_source_paths_in_file_macros(work: Context) {
        for (const [name, expression] of [
            ["file", "sizeof(__FILE__)"],
            ["base", "sizeof(__BASE_FILE__)"],
            ["builtin", "__builtin_strlen(__builtin_FILE()) + 1"],
        ]) {
            const first = `${name}/first`;
            const second = `${name}/longer-second`;
            for (const checkout of [first, second]) {
                writeAppleSdkCheckout(
                    work,
                    checkout,
                    "common-sources = ['src/native/Host.c']",
                    "",
                    ["Host.c", `#include <stdio.h>
int val(void) { return (${expression}) % 200; }
`],
                );
            }
            const build = (checkout: string, cache: string) => buildEditableNativeCheckout(work, checkout, cache, true);
            const [, first_code] = build(first, "cache");
            const [counts, second_code, stderr] = build(second, "cache");
            assert.notEqual(first_code, second_code, stderr);
            assert.deepEqual(counts["native_source_objects_compiled"], 1, stderr);
            assert.deepEqual(build(second, "clean")[1], second_code);
        }
    },

    keeps_apple_sdk_preprocessor_fallback_checkout_specific(work: Context) {
        for (const checkout of ["first", "second"]) {
            writeAppleSdkCheckout(
                work,
                checkout,
                "common-sources = ['src/native/host.c']",
                "",
                ["host.c", `#define HEADER <stdio.h>
#include HEADER
int val(void) { return 42; }
`],
            );
        }
        const build = (checkout: string) => buildEditableNativeCheckout(work, checkout, "cache", true);
        const [cold, coldCode, coldStderr] = build("first");
        assert.deepEqual(coldCode, 42, coldStderr);
        assert.deepEqual(cold["native_source_objects_compiled"], 1, coldStderr);
        renameSync(work.path("first"), work.path("moved"));
        const [relocated, relocatedCode, relocatedStderr] = build("second");
        assert.deepEqual(relocatedCode, 42, relocatedStderr);
        assert.deepEqual(relocated["native_source_objects_compiled"], 1, relocatedStderr);
        const [warm, warmCode, warmStderr] = build("second");
        assert.deepEqual(warmCode, 42, warmStderr);
        assert.deepEqual(warm["native_source_objects_reused"], 1, warmStderr);
    },

    keeps_apple_sdk_objects_with_custom_assembler_headers_checkout_specific(work: Context) {
        work.writeFile(
            "headers/host.h",
            `#include <stdio.h>
extern const unsigned char selected[];
__asm__(".data\\n.globl _selected\\n_selected:\\n.incbin \\"asset.bin\\"\\n.text");
`,
        );
        for (const [checkout, asset] of [["first", "*"], ["second", "+"]]) {
            writeAppleSdkCheckout(
                work,
                checkout,
                "common-sources = ['src/native/host.c']",
                "",
                ["host.c", `#include <host.h>
int val(void) { return selected[0]; }
`],
            );
            work.writeFile(`${checkout}/src/native/asset.bin`, asset);
        }
        const build = (checkout: string, cache: string) => {
            return buildEditableNativeCheckoutWith(work, checkout, cache, true, { CPATH: work.path("headers") });
        };
        assert.deepEqual(build("first", "cache")[1], 42);
        renameSync(work.path("first"), work.path("moved"));
        const [counts, code, stderr] = build("second", "cache");
        assert.deepEqual(code, 43, stderr);
        assert.deepEqual(counts["native_source_objects_compiled"], 1, stderr);
        assert.deepEqual(build("second", "clean")[1], code);
    },

    relinks_external_debug_object_after_timestamp_change_in_no_debug_build(work: Context) {
        work.writeFile("answer.c", `int answer(void) { return 42; }
`);
        success(
            work.execute("/usr/bin/clang", ["-g", "-c", "answer.c", "-o", "answer.o"], { cwd: work.cwd }),
        );
        work.writeFile(
            "src/app/main.zeo",
            "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
        );
        work.writeFile(
            "package.toml",
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
[profiles.iteration]
debug-info = false
`,
        );
        const build = () => {
            const result = work.zeo([
                "build", "package.toml", "--profile", "iteration", "--link-input", "answer.o", "--explain", "-o", "app",
            ], { clearEnv: true, env: appleCompilerEnv() });
            success(result);
            exitCode(work.execute(work.path("app"), []), 42);
            return result.stderr;
        };
        build();
        assert.ok(build().includes("link: reused;"));
        const object = work.path("answer.o");
        const original = statSync(object).mtimeMs;
        setMtime(object, original + 2000);
        const rebuilt = build();
        assert.ok(rebuilt.includes("link: linked;"), rebuilt);
        assert.ok(build().includes("link: reused;"));
    },

    preserves_c_file_macro_across_checkouts(work: Context) {
        let manifest = `manifest-version = 1
common-sources = ['src/native/location.c']
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`;
        if (!((macos && process.arch === "arm64"))) {
            manifest += `[profiles.iteration]
debug-info = false
`;
        }
        for (const checkout of ["first", "longer-second"]) {
            work.writeFile(`${checkout}/package.toml`, manifest);
            work.writeFile(
                `${checkout}/src/app/main.zeo`,
                "extern C fn location() -> i32; fn main() -> i32 { unsafe { return location(); } }",
            );
            work.writeFile(
                `${checkout}/src/native/location.c`,
                `#include "location.h"
int location(void) { return LOCATION_LENGTH; }
`,
            );
            work.writeFile(
                `${checkout}/src/native/location.h`,
                `#define LOCATION_LENGTH (sizeof(__FILE__) % 200)
`,
            );
        }
        const [, first] = buildEditableNativeCheckout(work, "first", "cache", false);
        const [counts, second] = buildEditableNativeCheckout(work, "longer-second", "cache", false);
        assert.notEqual(first, second);
        assert.deepEqual(counts["native_source_objects_compiled"], 1);
    },

    links_prebuilt_archive_without_scratch_copies_and_invalidates_on_change(work: Context) {
        const pad_c = work.path("pad.c");
        const obj_ext = ((windows) ? "obj" : "o");
        const pad_obj = work.path(`pad.${obj_ext}`);
        writeSource(
            pad_c,
            `const unsigned char zeo_big_pad[1024 * 1024] = { 1 };
`,
        );
        const compiler = (process.env.CC ?? (windows ? "cl" : "cc"));
        const is_cl = basename(compiler, extname(compiler))?.toLowerCase() === "cl".toLowerCase();
        const is_msvc_driver = is_cl || basename(compiler, extname(compiler))?.toLowerCase() === "clang-cl".toLowerCase();
        success(work.execute(compiler, is_msvc_driver
            ? ["/nologo", "/std:c11", "/c", pad_c, `/Fo${pad_obj}`]
            : ["-std=c11", "-c", pad_c, "-o", pad_obj]));


        const api_zeo = work.path("api.zeo");
        const lib_ext = ((windows) ? "lib" : "a");
        const archive = work.path(`big.${lib_ext}`);
        const build_archive = (value: number) => {
            writeSource(
                api_zeo,
                `export C fn answer() -> i32 { return ${value}; }
`,
            );
            const res = work.zeo(["build", api_zeo, "-o", archive, "--kind", "static-library", "--link-input", pad_obj]);
            success(res);
            assert.ok(statSync(archive).size >= 1024 * 1024, `expected >= 1 MiB archive`);
        };
        build_archive(42);

        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/helper"), { recursive: true });
        const manifest = work.path("package.toml");
        writeSource(
            manifest,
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
        const helper = work.path("src/helper/helper.zeo");
        writeSource(helper, `pub fn delta() -> i32 { return 0; }
`);
        writeSource(
            work.path("src/app/main.zeo"),
            `use helper;
extern C fn answer() -> i32;
fn main() -> i32 { unsafe { return answer() + helper.delta(); } }
`,
        );
        const cache_dir = work.path("cache");
        const output = work.path(`app${exeSuffix}`);
        const build_app = () => {
            const res = work.zeo(["build", manifest, "-o", output, "--target", "app", "--cache-dir", cache_dir, "--link-input", archive, "--explain"]);
            success(res);
            return res.stderr;
        };

        build_app();
        exitCode(work.execute(output, []), 42);
        for (const entry of readDirectory(cache_dir)) {
            const name = basename(entry);
            assert.ok(!name.startsWith("foreign-"), `unexpected ${name}`);
        }

        const warm = build_app();
        exitCode(work.execute(output, []), 42);
        if (is_cl) {
            assert.ok(warm.includes("link: reused"), warm);
        }

        writeSource(helper, `pub fn delta() -> i32 { return 1; }
`);
        build_app();
        exitCode(work.execute(output, []), 43);

        build_archive(50);
        build_app();
        exitCode(work.execute(output, []), 51);
    },

    fast_linker_and_incremental_link_preserve_objects_pdb_and_atomicity(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/helper"), { recursive: true });
        const manifest = work.path("package.toml");
        writeSource(
            manifest,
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
        const helper = work.path("src/helper/helper.zeo");
        writeSource(helper, `pub fn delta() -> i32 { return 2; }
`);
        const main_zeo = work.path("src/app/main.zeo");
        writeSource(
            main_zeo,
            `use helper;
fn main() -> i32 { return 40 + helper.delta(); }
`,
        );
        const output = work.path(`app${exeSuffix}`);
        const cache_dir = work.path("cache");

        const run_build = (extraArgs: string[], compiler?: string) =>
            work.zeo(["build", manifest, "-o", output, "--target", "app", "--cache-dir", cache_dir,
                "--timings", "--explain", ...extraArgs], { env: compiler ? { CC: compiler } : {} });

        const exit_code = () => work.execute(output, []).status;
        const has_valid_pdb = (dir: string) => readDirectory(dir).some(path =>
            extension(path) === "pdb" && hasPdbSignature(path));
        const has_extension_under = (dir: string, target: string) => readDirectory(dir).some(slot =>
            isDir(slot) && readDirectory(slot).some(file => extension(file).toLowerCase() === target));
        const system_res = run_build(["--linker", "system"], undefined);
        success(system_res);
        assert.deepEqual(exit_code(), 42);

        const compiler = (process.env.CC ?? (windows ? "cl" : "cc"));
        const stem = ((basename(compiler, extname(compiler)) === undefined ? undefined : ((s) => s)(basename(compiler, extname(compiler)))) ?? "").toLowerCase();
        const is_cl = (windows) && stem === "cl";
        const has_lld = supportsLld(work, compiler, is_cl || (windows && stem === "clang-cl"));
        if (has_lld) {
            const lld_res = run_build(["--linker", "lld"], undefined);
            success(lld_res);
            assert.deepEqual(exit_code(), 42);
            const lld_counts = timingCounts(lld_res);
            assert.ok(lld_counts["compiled_objects"] == null, `switching linker should reuse compiled objects: ${JSON.stringify(lld_counts)}`);
            assert.deepEqual(lld_counts["fast_linker_links"], 1, JSON.stringify(lld_counts));
            if (windows) {
                assert.ok(has_valid_pdb(join(cache_dir, "links")));
            }

            writeSource(helper, `pub fn delta() -> i32 { return 5; }
`);
            const lld_edit = run_build(["--linker", "lld"], undefined);
            success(lld_edit);
            assert.deepEqual(exit_code(), 45);
        }

        if (is_cl) {
            writeSource(helper, `pub fn delta() -> i32 { return 2; }
`);
            const inc1 = run_build(["--linker", "system", "--incremental-link"], undefined);
            success(inc1);
            assert.deepEqual(exit_code(), 42);
            const inc1_counts = timingCounts(inc1);
            assert.deepEqual(inc1_counts["incremental_links"], 1, JSON.stringify(inc1_counts));
            assert.ok(has_extension_under(
                join(cache_dir, "incremental-links"),
                "ilk"
            ));
            assert.ok(has_valid_pdb(join(cache_dir, "links")));

            writeSource(helper, `pub fn delta() -> i32 { return 7; }
`);
            const inc2 = run_build(["--linker", "system", "--incremental-link"], undefined);
            success(inc2);
            assert.deepEqual(exit_code(), 47);
            assert.deepEqual(timingCounts(inc2)["incremental_links"], 1);

            writeSource(
                main_zeo,
                `use helper;
extern C fn missing_incremental_symbol() -> i32;
fn main() -> i32 { unsafe { return missing_incremental_symbol() + helper.delta(); } }
`,
            );
            const failed = run_build(["--linker", "system", "--incremental-link"], undefined);
            assert.ok(failed.status !== 0);
            assert.deepEqual(exit_code(), 47);

            writeSource(
                main_zeo,
                `use helper;
fn main() -> i32 { return 40 + helper.delta(); }
`,
            );
            const recovered = run_build(["--linker", "system", "--incremental-link"], undefined);
            success(recovered);
            assert.deepEqual(exit_code(), 47);

            const ltcg1 = run_build(["--linker", "system", "--lto", "thin"], undefined);
            success(ltcg1);
            assert.deepEqual(exit_code(), 47);
            assert.deepEqual(timingCounts(ltcg1)["incremental_links"], 1);
            assert.ok(has_extension_under(
                join(cache_dir, "incremental-links"),
                "iobj"
            ));
            assert.ok(has_extension_under(
                join(cache_dir, "incremental-links"),
                "ipdb"
            ));

            writeSource(helper, `pub fn delta() -> i32 { return 8; }
`);
            const ltcg2 = run_build(["--linker", "system", "--lto", "thin"], undefined);
            success(ltcg2);
            assert.deepEqual(exit_code(), 48);

            const llvm_clang_cl = llvmTool("clang-cl.exe");
            const llvm_lld = llvmTool("lld-link.exe");
            if (isFile(llvm_clang_cl) && isFile(llvm_lld) && process.env["INCLUDE"] !== undefined) {
                const thin1 = run_build(["--lto", "thin", "--linker", "lld"], llvm_clang_cl);
                success(thin1);
                assert.deepEqual(exit_code(), 48);
                assert.equal(timingCounts(thin1).thinlto_links, 1, thin1.stderr);
                assert.ok(readDirectory(join(cache_dir, "thinlto")).length > 0);
                writeSource(helper, `pub fn delta() -> i32 { return 9; }
`);
                const thin2 = run_build(["--lto", "thin", "--linker", "lld"], llvm_clang_cl);
                success(thin2);
                assert.deepEqual(exit_code(), 49);
            }
        } else if (!(windows)) {
            const clang_bin = (stem.includes("clang") ? compiler : "clang");
            if (supportsLld(work, clang_bin, false)) {
                writeSource(helper, `pub fn delta() -> i32 { return 3; }
`);
                const thin1 = run_build(["--lto", "thin", "--linker", "lld"], clang_bin);
                success(thin1);
                assert.deepEqual(exit_code(), 43);
                assert.equal(timingCounts(thin1).thinlto_links, 1, thin1.stderr);
                assert.ok(readDirectory(join(cache_dir, "thinlto")).length > 0);
                writeSource(helper, `pub fn delta() -> i32 { return 4; }
`);
                const thin2 = run_build(["--lto", "thin", "--linker", "lld"], clang_bin);
                success(thin2);
                assert.deepEqual(exit_code(), 44);
            }
        }
    },

    rejects_build_output_overwriting_link_input_or_native_asset(work: Context) {
        const source = work.path("lib.zeo");
        writeSource(source, `pub fn answer() -> i32 { return 42; }
`);

        const sentinel = Buffer.from("sentinel-link-input", "latin1");
        const direct_ext = ((windows) ? "lib" : "a");
        const direct_input = work.path(`existing.${direct_ext}`);
        writeFileSync(direct_input, sentinel);

        const direct_res = work.zeo(["build", source, "-o", direct_input, "--kind", "static-library", "--link-input", direct_input]);
        assert.ok(direct_res.status !== 0);
        assert.ok(direct_res.stderr.includes("output must differ from every link input"), `stderr was: ${direct_res.stderr}`);
        assert.deepEqual(readFileSync(direct_input), sentinel);

        if (windows) {
            const import_lib = work.path("shared.lib");
            const shared_out = work.path("shared.dll");
            writeFileSync(import_lib, sentinel);
            const shared_res = work.zeo(["build", source, "-o", shared_out, "--kind", "shared-library", "--link-input", import_lib]);
            assert.ok(shared_res.status !== 0);
            assert.ok(shared_res.stderr.includes("output must differ from every link input"), `stderr was: ${shared_res.stderr}`);
            assert.deepEqual(readFileSync(import_lib), sentinel);
        }

        const overlay = nativeOverlay();
        if (overlay) {
            const host = overlay;
            const ext = windows ? "lib" : "a";
            const pkg = work.path("pkg");
            mkdirSync(join(pkg, "src/app"), { recursive: true });
            mkdirSync(join(pkg, "src/native"), { recursive: true });
            writeSource(
                join(pkg, "package.toml"),
                `manifest-version = 1
[native-assets.${host}]
link-inputs = ['src/native/answer.${ext}']
[package]
name = 'pkg'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'static-library'
root-module = 'app'
`,
            );
            writeSource(
                join(pkg, "src/app/lib.zeo"),
                `pub fn answer() -> i32 { return 42; }
`,
            );
            const asset_path = join(pkg, `src/native/answer.${ext}`);
            writeFileSync(asset_path, sentinel);
            const manifest = join(pkg, "package.toml");
            success(
                work.zeo(["lock", manifest]),
            );
            const asset_res = work.zeo(["build", manifest, "-o", asset_path, "--target", "app", "--locked"]);
            assert.ok(asset_res.status !== 0);
            assert.ok(asset_res.stderr.includes("output must differ from every link input"), `stderr was: ${asset_res.stderr}`);
            assert.deepEqual(readFileSync(asset_path), sentinel);
        }
    },

    native_include_closure_invalidates_across_include_roots_and_macros(work: Context) {
        const inc_early = work.path("inc_early");
        const inc_late = work.path("inc_late");
        const src_dir = work.path("src");
        const app_dir = join(src_dir, "app");
        mkdirSync(inc_early, { recursive: true });
        mkdirSync(inc_late, { recursive: true });
        mkdirSync(app_dir, { recursive: true });

        // Case 1: header inside compiler include root uses __has_include, plus quoted shadow in earlier root.
        writeSource(
            join(inc_late, "opt_root.h"),
            `#if __has_include("optional.h")
#define OPT_VAL 2
#else
#define OPT_VAL 1
#endif
`,
        );
        writeSource(join(inc_late, "quoted.h"), `#define QUOTED_VAL 10
`);
        writeSource(
            join(src_dir, "probe.c"),
            `#include <opt_root.h>
#include "quoted.h"
int probe_value(void) { return OPT_VAL + QUOTED_VAL; }
`,
        );
        writeSource(
            work.path("package.toml"),
            `manifest-version = 1
native-sources = ['src/probe.c']
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        writeSource(
            join(app_dir, "main.zeo"),
            `extern C fn probe_value() -> i32;
fn main() -> i32 { unsafe { return probe_value(); } }
`,
        );

        const manifest = work.path("package.toml");
        const exe = work.path(`app${exeSuffix}`);
        const cache = work.path("cache");
        const searchPaths = [inc_early, inc_late];
        if (windows && process.env.INCLUDE) searchPaths.push(process.env.INCLUDE);
        const includeEnv = { [windows ? "INCLUDE" : "CPATH"]: searchPaths.join(delimiter) };

        const build_with_env = (compiler?: string) => {
            const result = work.zeo(["build", manifest, "-o", exe, "--target", "app", "--profile",
                "iteration", "--cache-dir", cache], { env: compiler ? { ...includeEnv, CC: compiler } : includeEnv });
            success(result);
            return work.execute(exe, []).status;
        };

        const compilers: (string | undefined)[] = [undefined];
        if (windows) {
            const clang_cl = llvmTool("clang-cl.exe");
            if (isFile(clang_cl)) {
                compilers.push(clang_cl);
            }
        } else {
            const clang = "/usr/bin/clang";
            if (isFile(clang)) {
                compilers.push(clang);
            }
        }

        for (const [idx, cc] of compilers.entries()) {
            const optional = join(inc_early, "optional.h");
            const early_quoted = join(inc_early, "quoted.h");
            rmSync(optional, { force: true });
            rmSync(early_quoted, { force: true });
            if (existsSync(cache)) {
                rmSync(cache, { recursive: true, force: true });
            }
            assert.deepEqual(build_with_env(cc), 11, `cold idx=${idx}`);

            writeSource(optional, `/* appears */
`);
            assert.deepEqual(build_with_env(cc), 12, `optional header creation must invalidate idx=${idx}`);

            writeSource(early_quoted, `#define QUOTED_VAL 20
`);
            assert.deepEqual(build_with_env(cc), 22, `earlier include root shadow must invalidate idx=${idx}`);
        }
    },

    incremental_slot_staging_clang_lto_static_archives_and_cpp_linker_matching(work: Context) {
        const clang_driver = windows ? llvmTool("clang.exe") : "/usr/bin/clang";
        if (!isFile(clang_driver)) throw new UnavailableCase(`requires Clang at ${clang_driver}`);
        if (!windows && !isFile("/usr/bin/clang++")) throw new UnavailableCase("requires /usr/bin/clang++");
        const src = work.path("src");
        mkdirSync(join(src, "app"), { recursive: true });
        mkdirSync(join(src, "helper"), { recursive: true });
        mkdirSync(join(src, "extra"), { recursive: true });
        writeSource(
            work.path("package.toml"),
            `manifest-version = 1
native-sources = ['src/native.c']
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        writeSource(
            join(src, "native.c"),
            `int native_part(void) { return 10; }
`,
        );
        writeSource(
            join(src, "extra/extra.zeo"),
            `pub fn extra_val() -> i32 { return 30; }
`,
        );
        writeSource(
            join(src, "helper/helper.zeo"),
            `pub fn delta() -> i32 { return 2; }
`,
        );
        writeSource(
            join(src, "app/main.zeo"),
            `use helper;
use extra;
extern C fn native_part() -> i32;
fn main() -> i32 { unsafe { return native_part() + extra.extra_val() + helper.delta(); } }
`,
        );
        const manifest = work.path("package.toml");
        const exe = work.path(`app${exeSuffix}`);
        const cache = work.path("cache");
        const editHelper = () => writeSource(join(src, "helper/helper.zeo"), "pub fn delta() -> i32 { return 5; }\n");

        if (windows && process.env.CC === undefined) {
            const inc1 = work.zeo(["build", manifest, "-o", exe, "--target", "app", "--linker", "system", "--incremental-link", "--cache-dir", cache]);
            success(inc1);
            exitCode(work.execute(exe, []), 42);

            const slot_pdbs = readDirectory(join(cache, "links")).flat().filter((path) => {
                    return extension(path)?.toLowerCase() === "pdb".toLowerCase() && (basename(path) === undefined ? undefined : ((n) => n)(basename(path)))?.startsWith("slot-");
                });
            assert.deepEqual(slot_pdbs.length, 1, `expected slot PDB in cache/links`);
            assert.ok(hasPdbSignature(slot_pdbs[0]));

            const slot_dir = readDirectory(join(cache, "incremental-links")).flat().find((p) => isDir(p));
            assert.ok(slot_dir, "missing incremental link slot");
            const objs_dir = join(slot_dir, "objs");
            const before_mtimes = objectMtimes(objs_dir);
            assert.ok(before_mtimes.has("native_0000.obj")
                && [...before_mtimes.keys()].filter(name => name.startsWith("zeo_")).length >= 3,
                `unexpected staged objects: ${[...before_mtimes.keys()].join(", ")}`);

            Atomics.wait(sleepCell, 0, 0, 25);
            editHelper();
            const inc2 = work.zeo(["build", manifest, "-o", exe, "--target", "app", "--linker", "system", "--incremental-link", "--cache-dir", cache]);
            success(inc2);
            exitCode(work.execute(exe, []), 45);

            const after_mtimes = objectMtimes(objs_dir);
            assert.equal(before_mtimes.size, after_mtimes.size);
            const unchanged = [...before_mtimes].filter(([name, mtime]) => after_mtimes.get(name) === mtime).length;
            const changed = before_mtimes.size - unchanged;
            assert.ok(unchanged >= 3, `expected unchanged units + native.c to keep mtimes`);
            assert.deepEqual(changed, 1, `expected only edited helper unit staged obj to update`);
        } else if (windows) {
            editHelper();
        }

        if (windows) {
            const clang_cl = llvmTool("clang-cl.exe");
            const lld_link = llvmTool("lld-link.exe");
            if (isFile(lld_link)) {
                const clang_cache = work.path("clang-cache");
                const thin_res = work.zeo(["build", manifest, "-o", exe, "--target", "app", "--lto", "thin", "--linker", "lld", "--cache-dir", clang_cache], { env: { "CC": clang_driver } });
                success(thin_res);
                exitCode(work.execute(exe, []), 45);
                assert.ok(readDirectory(join(clang_cache, "thinlto")).length > 0);
            }
            if (isFile(clang_cl) && isFile(lld_link) && process.env["INCLUDE"] !== undefined) {
                const ship_cache = work.path("clang-cl-ship");
                const ship_res = work.zeo(["build", manifest, "-o", exe, "--target", "app", "--profile", "shipping", "--cache-dir", ship_cache], { env: { "CC": clang_cl } });
                success(ship_res);
                exitCode(work.execute(exe, []), 45);
            }
        }

        // Static library produced by Clang under --profile shipping must link with plain non-LTO cc/cl.
        const lib_src = work.path("lib_pkg/src/libmod");
        mkdirSync(lib_src, { recursive: true });
        writeSource(
            work.path("lib_pkg/package.toml"),
            `manifest-version = 1
[package]
name = 'libpkg'
version = '0.1.0'
source-root = 'src'
[targets.lib]
kind = 'static-library'
root-module = 'libmod'
`,
        );
        writeSource(
            join(lib_src, "lib.zeo"),
            `export C fn exported_answer() -> i32 { return 42; }
`,
        );
        const lib_ext = ((windows) ? "lib" : "a");
        const archive = work.path(`libexported.${lib_ext}`);
        const ar_build = work.zeo(["build", work.path("lib_pkg/package.toml"), "-o", archive, "--target", "lib", "--profile", "shipping"], { env: { "CC": clang_driver } });
        success(ar_build);

        const driver_c = work.path("c_consumer.c");
        const consumer_exe = work.path(`c_consumer${exeSuffix}`);
        writeSource(
            driver_c,
            `int exported_answer(void);
int main(void) { return exported_answer(); }
`,
        );
        if (windows) {
            const clang_cl = llvmTool("clang-cl.exe");
            if (isFile(clang_cl) && process.env["INCLUDE"] !== undefined) {
                const archive_cl = work.path("exported_cl.lib");
                const ar_cl_build = work.zeo(["build", work.path("lib_pkg/package.toml"), "-o", archive_cl, "--target", "lib", "--profile", "shipping"], { env: { "CC": clang_cl } });
                success(ar_cl_build);
                const consumer_zeo = work.path("consumer.zeo");
                writeSource(
                    consumer_zeo,
                    `extern C fn exported_answer() -> i32;
fn main() -> i32 { unsafe { return exported_answer(); } }
`,
                );
                const link_msvc = work.zeo(["build", consumer_zeo, "-o", consumer_exe, "--link-input", archive_cl], { env: { "CC": undefined } });
                success(link_msvc);
                exitCode(work.execute(consumer_exe, []), 42);
            }
        } else {
            const link_cc = work.execute("cc", [driver_c, archive, "-lm", "-o", consumer_exe]);
            success(link_cc);
            exitCode(work.execute(consumer_exe, []), 42);

            const custom_cc = work.path("custom-cc");
            if (macos) {
                const clang = work.execute("xcrun", ["--find", "clang"]);
                success(clang);
                const path = clang.stdout;
                symlinkSync(path.trim(), custom_cc);
            }
            if (!(macos)) { copyFileSync(clang_driver, custom_cc); }
            const custom_exe = work.path("custom_cc_app");
            const custom_res = work.zeo(["build", manifest, "-o", custom_exe, "--target", "app", "--lto", "thin", "--timings"], { env: { "CC": custom_cc } });
            success(custom_res);
            exitCode(work.execute(custom_exe, []), 42);
        }

        // Non-MSVC C++ interop matches sibling C++ driver and rejects LTO mismatch cleanly.
        if (!windows) {
            const cpp_pkg = work.path("cpp_pkg");
            mkdirSync(join(cpp_pkg, "src/app"), { recursive: true });
            writeSource(
                join(cpp_pkg, "src/bridge.cpp"),
                `extern "C" int cpp_value() { return 42; }
`,
            );
            writeSource(
                join(cpp_pkg, "src/app/main.zeo"),
                `extern C fn cpp_value() -> i32;
fn main() -> i32 { unsafe { return cpp_value(); } }
`,
            );
            writeSource(
                join(cpp_pkg, "package.toml"),
                `manifest-version = 1
[package]
name = 'cpppkg'
version = '0.1.0'
source-root = 'src'
[cpp]
sources = ['src/bridge.cpp']
[targets.app]
kind = 'executable'
root-module = 'app'
`,
            );
            const cpp_exe = work.path("cpp_app");
            const cpp_cache = work.path("cpp_cache");
            const ok_res = work.zeo(["build", join(cpp_pkg, "package.toml"), "-o", cpp_exe, "--target", "app", "--profile", "shipping", "--cache-dir", cpp_cache], { env: { "CC": clang_driver, "CXX": undefined } });
            success(ok_res);
            exitCode(work.execute(cpp_exe, []), 42);

            const gxx = "/usr/bin/g++";
            if (isGcc(work, gxx)) {
                const mismatch_res = work.zeo(["build", join(cpp_pkg, "package.toml"), "-o", cpp_exe, "--target", "app", "--profile", "shipping", "--cache-dir", cpp_cache], { env: { "CC": clang_driver, "CXX": gxx } });
                assert.ok(mismatch_res.status !== 0);
                const stderr = mismatch_res.stderr;
                assert.ok(stderr.includes("does not match C compiler"), `expected clear LTO mismatch diagnostic: ${stderr}`);
            }
        }
    },
} satisfies Suite;
