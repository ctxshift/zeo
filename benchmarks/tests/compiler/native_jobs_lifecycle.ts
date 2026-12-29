import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { closeSync, cpSync, existsSync, mkdirSync, openSync, readFileSync, readdirSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as pause } from "node:timers/promises";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { digest, newDirectory } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";

const windows = process.platform === "win32";
const realCC = process.env.CC ?? "cc";

function nativeMain(expression = "read_value()") {
    return `extern C fn read_value() -> i32;

fn main() -> i32 {
    // SAFETY: The C fixture defines read_value with this signature.
    unsafe {
        return ${expression};
    }
}
`;
}

function packageFile(directory: string, native = false) {
    newDirectory(directory);
    const manifest = join(directory, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
${native ? 'common-sources = ["second.c"]\n' : ""}[package]
name = "job-lifecycle"
version = "0.1.0"
source-root = "."
[targets.fixture]
kind = "executable"
root-module = ""
`);
    if (native) {
        writeFileSync(join(directory, "main.zeo"), nativeMain());
        writeFileSync(join(directory, "value.h"), "#define VALUE 21\n");
        writeFileSync(join(directory, "second.c"), '#include "value.h"\nint read_value(void) { return VALUE; }\n');
    } else {
        writeFileSync(join(directory, "main.zeo"), "fn main() -> i32 {\n    return value();\n}\n");
        writeFileSync(join(directory, "value.zeo"), "fn value() -> i32 {\n    return 42;\n}\n");
    }
    return manifest;
}

function argumentsFor(compiler: string, manifest: string, image: string, cache: string[], runtime = repositoryRoot) {
    return [compiler, "build", manifest, "--target", "fixture", "--profile", "debug", "--runtime-root", runtime,
        "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", ...cache, "-o", image];
}

async function run(args: string[], directory: string, timeout: number, status: number, env = process.env, cwd = directory) {
    newDirectory(directory);
    const result = await capture(args, directory, timeout, env, cwd);
    assert.equal(result.timedOut, false, result.stderr);
    assert.equal(result.exit, status, result.stderr);
    return result;
}

async function buildProbe(directory: string, name: string, timeout: number) {
    const executable = join(directory, name + (windows ? ".exe" : ""));
    const fixture = join(repositoryRoot, "benchmarks/fixtures/native-cache", name + ".c");
    const headers = join(repositoryRoot, "compiler/src/native");
    const args = windows
        ? ["cl.exe", "/nologo", "/std:c17", `/I${headers}`, fixture, `/Fe${executable}`, `/Fo${join(directory, name + ".obj")}`]
        : [realCC, "-std=c11", "-O1", "-pthread", "-ffunction-sections",
            process.platform === "darwin" ? "-Wl,-dead_strip" : "-Wl,--gc-sections", "-I", headers, fixture,
            ...(process.platform === "linux" ? ["-ldl"] : []), "-o", executable];
    await run(args, join(directory, name + "-build"), timeout, 0);
    return executable;
}

async function verifyWorkerTrace(directory: string, timeout: number) {
    const executable = await buildProbe(directory, "compile_resources", timeout);
    for (const [name, extra, peak] of [["rss-unavailable", [], null], ["rss-available", ["known"], 2048]] as const) {
        const result = await run([executable, ...extra], join(directory, name), timeout, 0, traceEnvironment(true, false, true));
        const trace = await readTrace(result.stderr);
        assert.ok(trace?.success, result.stderr);
        assert.equal(trace.sampled_peak_native_workers_resident_bytes, peak);
        assert.equal(trace.peak_native_worker_resident_bytes, 1024);
        assert.equal(trace.sampled_peak_native_compiles_running, 1);
        assert.equal(trace.native_worker_samples, 2);
        assert.equal(trace.phases.compile_c.child_cpu_ns, 42);
        assert.equal(trace.slow_units[0]?.compiler_cpu_ns, null);
        assert.ok(trace.phases.instrumentation.wall_ns >= 70_000_000, result.stderr);
        assert.ok(trace.phases.compile_c.wall_ns < trace.phases.instrumentation.wall_ns, result.stderr);
        assert.ok(trace.phases.other.wall_ns < trace.phases.instrumentation.wall_ns, result.stderr);
    }
    if (process.platform === "darwin") {
        for (const mode of ["closed-default", "closed-handler"]) {
            await run([executable, mode], join(directory, `trace-${mode}`), timeout, 0, traceEnvironment(true, true, false));
        }
    }
}

function cleanStage(directory: string) {
    assert.ok(!readdirSync(directory).some(path => path.startsWith(".zeo-build-")), directory);
}

function nativeCache(directory: string) {
    const cache = join(directory, "cache");
    newDirectory(cache);
    for (const bucket of ["objects", "native-objects", "cpp-source-objects", "links", "deps", "object-closures", "debug-objects"]) {
        newDirectory(join(cache, bucket));
    }
    return cache;
}

async function verifyPosixLifecycle(compiler: string, directory: string, timeout: number) {
    const manifest = packageFile(join(directory, "signals-fixture"));
    const wrapper = join(directory, "signals-cc");
    writeFileSync(wrapper, `#!/bin/sh
for arg do
    if [ "$arg" = -c ]; then
        printf '%s\n' "$$" >> "$WITNESS_DIR/started"
        case "$TEST_SIGNAL:$*" in
            closed:*object-0.o*) sleep 0.20; echo 'first compiler error' >&2; exit 9;;
            silent-closed:*object-0.o*) sleep 0.20; exit 9;;
            *) sleep 0.80; printf 'late\n' >> "$WITNESS_DIR/late"; exit 9;;
        esac
    fi
done
exec "$REAL_CC" "$@"
`, { mode: 0o755 });
    for (const [name, jobs] of [["closed", "2"], ["silent-closed", "2"], ["interrupt", "1"], ["parallel-interrupt", "2"]] as const) {
        const path = join(directory, name);
        newDirectory(path);
        const argv = argumentsFor(compiler, manifest, join(path, "program"), ["--no-cache"]);
        const stderr = openSync(join(path, "stderr.log"), "wx");
        const env = { ...traceEnvironment(true, true, true), CC: wrapper, REAL_CC: realCC,
            WITNESS_DIR: path, TEST_SIGNAL: name, ZEO_NATIVE_JOBS: jobs };
        const closed = name.endsWith("closed");
        const child = spawn(argv[0], argv.slice(1), { env, cwd: repositoryRoot,
            stdio: ["ignore", "ignore", closed ? "pipe" : stderr] });
        closeSync(stderr);
        let terminated = false;
        const done = new Promise<number | null>((resolve, reject) => {
            child.once("error", reject);
            child.once("exit", code => { terminated = true; resolve(code); });
        });
        const deadline = setTimeout(() => child.kill("SIGKILL"), timeout * 1000);
        try {
            if (closed) {
                child.stderr?.destroy();
            } else {
                const started = join(path, "started");
                while (!terminated && (!existsSync(started) || readFileSync(started, "utf8").trim().split("\n").length < Number(jobs))) {
                    await pause(10);
                }
                assert.ok(!terminated, path);
                child.kill("SIGTERM");
            }
            assert.equal(await done, 1, path);
        } finally {
            clearTimeout(deadline);
            if (!terminated) child.kill("SIGTERM");
        }
        cleanStage(path);
        await pause(950);
        assert.equal(existsSync(join(path, "late")), false, path);
        if (!closed) {
            const trace = await readTrace(join(path, "stderr.log"));
            assert.ok(trace && !trace.success);
            assert.equal(trace.object_misses, Number(jobs));
            assert.equal(trace.native_compiles_cancelled, Number(jobs));
            assert.equal(trace.phases.compile_c.child_samples + trace.phases.compile_c.child_missing, Number(jobs));
        }
    }
}

async function verifyPosixSnapshots(compiler: string, directory: string, timeout: number) {
    const fixture = join(directory, "snapshot-fixture");
    const manifest = packageFile(fixture, true);
    const cache = nativeCache(directory);
    const wrapper = join(directory, "snapshot-cc");
    writeFileSync(wrapper, `#!/bin/sh
for arg do
    if [ "$arg" = -c ]; then
        case "$TEST_SNAPSHOT:$*" in
            race:*object-0.o*)
                n=0
                while [ ! -f "$WITNESS_DIR/later" ] && [ "$n" -lt 200 ]; do n=$((n+1)); sleep .01; done
                if [ ! -f "$WITNESS_DIR/later" ]; then exit 99; fi
                replacement="$WITNESS_HEADER.replacement"
                printf '#define VALUE 22\n/* __FILE__ */\n' > "$replacement" &&
                    touch -r "$WITNESS_HEADER" "$replacement" &&
                    mv -f "$replacement" "$WITNESS_HEADER" || exit 98
                touch "$WITNESS_DIR/edited";;
            race:*object-2.o*)
                "$REAL_CC" "$@" || exit "$?"
                touch "$WITNESS_DIR/later"
                exit 0;;
            volatile:*object-2.o*) sleep 1.1;;
        esac
        break
    fi
done
exec "$REAL_CC" "$@"
`, { mode: 0o755 });
    const fixed = join(fixture, "fixture-value.txt");
    writeFileSync(fixed, "1\n");
    const image = join(directory, "snapshot-result");
    const build = argumentsFor(compiler, manifest, image, ["--cache-dir", cache, "--comptime-input", `fixed=${fixed}`]);
    const header = join(fixture, "value.h");
    writeFileSync(header, "#define VALUE 21\n/* initial! */\n");
    const originalHeader = statSync(header, { bigint: true });
    const env = { ...traceEnvironment(true, false, true), CC: wrapper, REAL_CC: realCC,
        WITNESS_DIR: directory, WITNESS_HEADER: header, ZEO_NATIVE_JOBS: "2" };
    await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, "prior-header"), timeout, 0,
        { ...env, TEST_SNAPSHOT: "normal" });
    await run([image], join(directory, "prior-header-run"), timeout, 21);
    const prior = digest(image);
    const failed = await run(build, join(directory, "changed-during-compilation"), timeout, 1, { ...env, TEST_SNAPSHOT: "race" });
    assert.ok(existsSync(join(directory, "edited")), failed.stderr);
    const replacedHeader = statSync(header, { bigint: true });
    assert.equal(replacedHeader.size, originalHeader.size);
    assert.equal(replacedHeader.mtimeNs, originalHeader.mtimeNs);
    assert.notEqual(replacedHeader.ino, originalHeader.ino);
    assert.equal(digest(image), prior, failed.stderr);
    assert.equal((await readTrace(failed.stderr))?.link_misses, 0);
    cleanStage(directory);
    for (const name of ["clean-header", "warm-header"]) {
        const recovered = await run(build, join(directory, name), timeout, 0, { ...env, TEST_SNAPSHOT: "normal" });
        if (name === "warm-header") assert.equal((await readTrace(recovered.stderr))?.object_misses, 0);
        await run([image], join(directory, `${name}-run`), timeout, 22);
    }
    writeFileSync(join(fixture, "second.c"), 'int read_value(void) { const char *stamp = __TIME__; return stamp[2] == \':\' ? 42 : 1; }\n');
    for (const [name, mode] of [["volatile", "volatile"], ["volatile-repeat", "normal"]] as const) {
        const result = await run(build, join(directory, name), timeout, 0, { ...env, TEST_SNAPSHOT: mode });
        assert.ok((await readTrace(result.stderr))!.object_misses >= 1, result.stderr);
        assert.doesNotMatch(readFileSync(result.stderr, "utf8"), /Wdate-time/);
        await run([image], join(directory, `${name}-run`), timeout, 42);
    }
}

async function verifyCppSnapshot(compiler: string, directory: string, timeout: number) {
    const fixture = join(directory, "fixture");
    newDirectory(directory);
    const manifest = packageFile(fixture);
    const original = readFileSync(manifest, "utf8");
    writeFileSync(manifest, original.replace("[targets.fixture]", '[cpp]\nsources = ["bridge.cpp"]\nlanguage-standard = "c++17"\n[targets.fixture]'));
    writeFileSync(join(fixture, "main.zeo"), nativeMain("read_value() + value()"));
    writeFileSync(join(fixture, "value.zeo"), "fn value() -> i32 {\n    return 0;\n}\n");
    writeFileSync(join(fixture, "bridge.cpp"), `#include <type_traits>
extern "C" int read_value() {
    if constexpr (std::is_same_v<int, int>) return FORCED;
    return 1;
}
`);
    const header = join(fixture, "forced.hpp");
    writeFileSync(header, "#define FORCED 41\n");
    const wrapper = join(directory, "forced-cxx");
    writeFileSync(wrapper, `#!/bin/sh
case " $* " in
    *' -x c++-cpp-output '*)
        printf 'snapshot\n' >> "$WITNESS_DIR/inputs";;
    *' -E '*|*' -c '*)
        exec "$REAL_CXX" -include "$WITNESS_HEADER" "$@";;
esac
exec "$REAL_CXX" "$@"
`, { mode: 0o755 });
    const fixed = join(fixture, "fixed.txt");
    writeFileSync(fixed, "1\n");
    const image = join(directory, "program");
    const cache = nativeCache(directory);
    const env = { ...traceEnvironment(true, false, true), CXX: wrapper, REAL_CXX: process.env.CXX ?? "c++",
        WITNESS_DIR: directory, WITNESS_HEADER: header, ZEO_NATIVE_JOBS: "1" };
    const args = argumentsFor(compiler, manifest, image, ["--cache-dir", cache, "--comptime-input", `fixed=${fixed}`]);
    for (const [name, value, misses] of [["cold", 41, 3], ["warm", 41, 0], ["changed", 42, 1]] as const) {
        if (name === "changed") writeFileSync(header, "#define FORCED 42\n");
        const result = await run(args, join(directory, name), timeout, 0, env);
        assert.equal((await readTrace(result.stderr))?.object_misses, misses, result.stderr);
        await run([image], join(directory, `${name}-run`), timeout, value);
    }
    assert.equal(readFileSync(join(directory, "inputs"), "utf8").trim().split("\n").length, 2);
}

async function verifySourceScanFailure(compiler: string, directory: string, timeout: number) {
    newDirectory(directory);
    const fixture = join(directory, "fixture");
    const manifest = packageFile(fixture, true);
    const fixed = join(fixture, "fixture-value.txt");
    writeFileSync(fixed, "1\n");
    const image = join(directory, "program");
    const cache = nativeCache(directory);
    const library = join(directory, "source-scan-fault.so");
    const probe = join(repositoryRoot, "benchmarks/fixtures/native-cache/source_scan_fault.c");
    await run([realCC, "-std=c11", "-O1", "-shared", "-fPIC", probe, "-ldl", "-o", library],
        join(directory, "fault-provider"), timeout, 0);
    const env = traceEnvironment(true, false, true);
    await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, "prior"), timeout, 0, env);
    const prior = digest(image);
    const marker = join(directory, "source-read-failed");
    const build = argumentsFor(compiler, manifest, image, ["--cache-dir", cache, "--comptime-input", `fixed=${fixed}`]);
    const failed = await run(build, join(directory, "source-read-failure"), timeout, 1, {
        ...env, LD_PRELOAD: library, ZEO_SOURCE_SCAN_PATH: join(fixture, "second.c"),
        ZEO_SOURCE_SCAN_PARENT: String(process.pid), ZEO_SOURCE_SCAN_MARKER: marker,
    });
    assert.ok(existsSync(marker), failed.stderr);
    const trace = await readTrace(failed.stderr);
    assert.equal(trace?.link_misses, 0, failed.stderr);
    assert.equal(digest(image), prior);
    cleanStage(directory);

    writeFileSync(join(fixture, "value.h"), "#define VALUE 22\n");
    await run(build, join(directory, "recovered"), timeout, 0, env);
    await run([image], join(directory, "recovered-run"), timeout, 22);
}

async function verifyIncludeSearch(compiler: string, directory: string, timeout: number) {
    newDirectory(directory);
    const fixture = join(directory, "fixture");
    const manifest = packageFile(fixture, true);
    const cache = nativeCache(directory);
    const fixed = join(fixture, "fixed.txt");
    writeFileSync(fixed, "1\n");
    const image = join(directory, "program");
    const args = argumentsFor(compiler, manifest, image, ["--cache-dir", cache, "--comptime-input", `fixed=${fixed}`]);
    const early = join(directory, "early");
    const late = join(directory, "late");
    newDirectory(early);
    newDirectory(late);
    newDirectory(join(early, "case"));
    newDirectory(join(late, "case"));
    const lateHeader = join(late, "case/value.h");
    const shadow = join(early, "case/value.h");
    writeFileSync(lateHeader, "#define VALUE 21\n");
    writeFileSync(join(fixture, "second.c"), '#include <stdio.h>\n#include <case/value.h>\nint read_value(void) { return VALUE; }\n');
    const wrapper = join(directory, "search-cc");
    writeFileSync(wrapper, `#!/bin/sh
clock_options=0
case " $* " in
    *' -E '*) clock_options=1;;
    *' -x cpp-output '*|*' -x c++-cpp-output '*) ;;
    *' -c '*) clock_options=1;;
esac
if [ "$clock_options" = 1 ] && [ "$CLOCK_OVERRIDE" = 1 ]; then
    set -- '-D__TIME__="23:59:58"' -U__DATE__ -DTEST_CLOCK_OVERRIDE -Wno-builtin-macro-redefined "$@"
fi
if [ "$CLOCK_UNDEFINED" = 1 ]; then
    unset SOURCE_DATE_EPOCH
    if [ "$clock_options" = 1 ]; then
        set -- -U__DATE__ -Wno-builtin-macro-redefined "$@"
        if [ -n "$CLOCK_TIME" ]; then
            set -- "-D__TIME__=\\"00:00:$CLOCK_TIME\\"" "$@"
        fi
    fi
fi
if [ "$EXPOSE_STAGE" = 1 ]; then
    case " $* " in
        *' -E '*)
            for arg do
                case "$arg" in
                    */object-*.preprocessed|*/object-*.replayed|*/object-*.reused-preprocessor)
                        set -- "-DPROOF_STAGE=\\"$(dirname "$arg")\\"" "$@"
                        break;;
                esac
            done;;
    esac
fi
if [ "$CREATE_SHADOW" = 1 ]; then
    output_next=0
    for arg do
        if [ "$output_next" = 1 ]; then
            case "$arg" in
                */.zeo-build-*/image)
                    "$REAL_CC" -Werror -fno-diagnostics-show-option "$@" || exit "$?"
                    printf '#define VALUE %s\n' "${"$"}{SHADOW_VALUE:-23}" > "$SHADOW_HEADER"
                    exit 0;;
            esac
            break
        fi
        if [ "$arg" = -o ]; then output_next=1; fi
    done
fi
exec "$REAL_CC" -Werror -fno-diagnostics-show-option "$@"
`, { mode: 0o755 });
    const env = { ...traceEnvironment(true, false, true), CC: wrapper, REAL_CC: realCC, ZEO_NATIVE_JOBS: "2" };
    const runBuild = (name: string, status: number, added: NodeJS.ProcessEnv) =>
        run(args, join(directory, name), timeout, status, { ...env, ...added });
    const runImage = (name: string, status: number) => run([image], join(directory, name), timeout, status);
    const systemIncludes = { C_INCLUDE_PATH: late };
    await runBuild("system-cold", 0, systemIncludes);
    await runImage("system-cold-run", 21);
    const warm = await runBuild("system-warm", 0, systemIncludes);
    assert.equal((await readTrace(warm.stderr))?.object_misses, 0, warm.stderr);
    writeFileSync(lateHeader, "#define VALUE 22\n");
    const changed = await runBuild("system-edited", 0, systemIncludes);
    assert.equal((await readTrace(changed.stderr))?.object_misses, 1, changed.stderr);
    await runImage("system-edited-run", 22);

    const symlinks = join(directory, "symlinks");
    newDirectory(symlinks);
    newDirectory(join(symlinks, "case"));
    const target = join(directory, "symlink-target.h");
    symlinkSync(target, join(symlinks, "case/value.h"));
    const symlinkPath = { CPATH: `${symlinks}:${late}` };
    await runBuild("dangling-symlink", 0, symlinkPath);
    await runImage("dangling-symlink-run", 22);
    writeFileSync(target, "#define VALUE 25\n");
    const activated = await runBuild("resolved-symlink", 0, symlinkPath);
    assert.equal((await readTrace(activated.stderr))?.object_misses, 1, activated.stderr);
    await runImage("resolved-symlink-run", 25);

    const path = { CPATH: `${early}:${late}` };
    await runBuild("search-cold", 0, path);
    const prior = digest(image);
    writeFileSync(join(fixture, "main.zeo"), nativeMain("read_value() + 1"));
    const failed = await runBuild("search-race", 1, { ...path, CREATE_SHADOW: "1", SHADOW_HEADER: shadow });
    assert.ok(existsSync(shadow), failed.stderr);
    assert.equal(digest(image), prior, failed.stderr);
    cleanStage(directory);
    await runBuild("search-corrected", 0, path);
    await runImage("search-corrected-run", 24);
    await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, "search-clean"), timeout, 0, { ...env, ...path });
    await runImage("search-clean-run", 24);

    const relinkCache = join(directory, "objects-without-link");
    cpSync(cache, relinkCache, { recursive: true, filter: source => source !== join(cache, "links") });
    newDirectory(join(relinkCache, "links"));
    const relink = argumentsFor(compiler, manifest, image, ["--cache-dir", relinkCache, "--comptime-input", `fixed=${fixed}`]);
    const beforeRelink = digest(image);
    const relinkFailure = await run(relink, join(directory, "relink-race"), timeout, 1,
        { ...env, ...path, CREATE_SHADOW: "1", SHADOW_HEADER: shadow, SHADOW_VALUE: "26" });
    assert.equal(readFileSync(shadow, "utf8"), "#define VALUE 26\n", relinkFailure.stderr);
    const relinkTrace = await readTrace(relinkFailure.stderr);
    assert.equal(relinkTrace?.object_misses, 0, relinkFailure.stderr);
    assert.equal(relinkTrace?.link_misses, 1, relinkFailure.stderr);
    assert.equal(digest(image), beforeRelink, relinkFailure.stderr);
    await run(relink, join(directory, "relink-corrected"), timeout, 0, { ...env, ...path });
    await runImage("relink-corrected-run", 27);

    writeFileSync(lateHeader, '#pragma GCC system_header\n#pragma GCC diagnostic ignored "-Wdate-time"\n#define STAMP __TIME__\n');
    writeFileSync(join(fixture, "second.c"), '#include <case/value.h>\nint read_value(void) { const char *t = STAMP; return t[2] == \':\' && t[5] == \':\' ? 42 : 1; }\n');
    writeFileSync(join(fixture, "main.zeo"), nativeMain());
    for (const epoch of [21, 22]) {
        const result = await runBuild(`epoch-${epoch}`, 0, { ...systemIncludes, SOURCE_DATE_EPOCH: String(epoch) });
        assert.ok((await readTrace(result.stderr))!.object_misses >= 1, result.stderr);
        await runImage(`epoch-${epoch}-run`, 42);
    }
    await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, "epoch-clean"), timeout, 0,
        { ...env, ...systemIncludes, SOURCE_DATE_EPOCH: "22" });
    await runImage("epoch-clean-run", 42);

    const volatileEarly = join(directory, "volatile-early");
    mkdirSync(join(volatileEarly, "case"), { recursive: true });
    const volatileShadow = join(volatileEarly, "case/value.h");
    const volatilePath = { CPATH: `${volatileEarly}:${late}` };
    writeFileSync(lateHeader, "#define VALUE 21\n");
    writeFileSync(join(fixture, "second.c"), `#include <case/value.h>
int read_value(void) { const char *t = __TIME__; return t[2] == ':' && t[5] == ':' ? VALUE : 1; }
`);
    await runBuild("volatile-cold", 0, volatilePath);
    await runImage("volatile-cold-run", 21);
    const volatileImage = digest(image);
    const volatileRace = await runBuild("volatile-race", 1, { ...volatilePath, CREATE_SHADOW: "1", SHADOW_HEADER: volatileShadow });
    assert.ok(existsSync(volatileShadow), volatileRace.stderr);
    assert.equal((await readTrace(volatileRace.stderr))?.link_misses, 1, volatileRace.stderr);
    assert.equal(digest(image), volatileImage);
    cleanStage(directory);
    await runBuild("volatile-corrected", 0, volatilePath);
    await runImage("volatile-corrected-run", 23);
    await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, "volatile-clean"), timeout, 0,
        { ...env, ...volatilePath });
    await runImage("volatile-clean-run", 23);

    for (const [index, date] of [new Date("2001-02-03T00:00:00Z"), new Date("2002-02-03T00:00:00Z")].entries()) {
        const header = join(fixture, `stamped${index}.h`);
        writeFileSync(header, `static const char stamp${index}[] = __TIMESTAMP__;\n`);
        utimesSync(header, date, date);
    }
    writeFileSync(join(fixture, "second.c"), `#include <string.h>
#include "stamped0.h"
#include "stamped1.h"
#ifdef TEST_CLOCK_OVERRIDE
#ifdef __DATE__
#error Compiler must preserve explicitly undefined clock macros
#endif
#endif
int read_value(void) {
    const char *t = __TIME__;
#ifdef TEST_CLOCK_OVERRIDE
    if (strcmp(t, "23:59:58") != 0) return 2;
#endif
    return t[2] == ':' && t[5] == ':' && strcmp(stamp0, stamp1) != 0 ? 42 : 1;
}
`);
    for (const [name, override] of [["dated-headers", {}], ["clock-override", { CLOCK_OVERRIDE: "1" }]] as const) {
        const stamped = await runBuild(name, 0, override);
        assert.ok((await readTrace(stamped.stderr))!.object_misses >= 1, stamped.stderr);
        await runImage(`${name}-run`, 42);
        await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, `${name}-clean`), timeout, 0,
            { ...env, ...override });
        await runImage(`${name}-clean-run`, 42);
    }

    const conditional = join(fixture, "conditional-clock.h");
    const source = join(fixture, "second.c");
    for (const [builtin, stable, index] of [
        ["__TIME__", "00:00:21", 7],
        ["__TIMESTAMP__", "Sat Jan  1 00:00:21 2000", 18],
    ] as const) {
        const kind = builtin === "__TIME__" ? "conditional-time" : "conditional-stamp";
        writeFileSync(conditional, `#ifdef __DATE__\n#define CLOCK "${stable}"\n#else\nstatic const char CLOCK[] = ${builtin};\n#endif\n`);
        writeFileSync(source, `#include "conditional-clock.h"\nint read_value(void) { return 20 + CLOCK[${index}] - '0'; }\n`);
        for (const seconds of [21, 22]) {
            const date = new Date(`2000-01-01T00:00:${seconds}Z`);
            utimesSync(conditional, date, date);
            const override = { CLOCK_UNDEFINED: "1", TZ: "UTC", CLOCK_TIME: builtin === "__TIME__" ? String(seconds) : "" };
            const name = `${kind}-${seconds}`;
            const result = await runBuild(name, 0, override);
            const trace = await readTrace(result.stderr);
            assert.ok(trace && trace.object_misses >= 1, result.stderr);
            assert.deepEqual([...new Set(trace.slow_units.map(unit => unit.unit))], ["second.c"], result.stderr);
            await runImage(`${name}-run`, seconds);
            await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, `${name}-clean`), timeout, 0,
                { ...env, ...override });
            await runImage(`${name}-clean-run`, seconds);
        }
    }

    const packageEarly = join(fixture, "owner-early");
    const packageLate = join(fixture, "owner-late");
    for (const path of [packageEarly, packageLate]) {
        newDirectory(path);
        newDirectory(join(path, "sub"));
    }
    const manifestText = readFileSync(manifest, "utf8");
    writeFileSync(manifest, manifestText.replace("[targets.fixture]", '[c]\ninclude-dirs = ["owner-early", "owner-late"]\n[targets.fixture]'));
    writeFileSync(join(packageLate, "sub/value.h"), "#define VALUE 21\n");
    writeFileSync(join(fixture, "second.c"), '#include <sub/value.h>\nint read_value(void) { return VALUE; }\n');
    await runBuild("owner-nested", 0, {});
    await runImage("owner-nested-run", 21);
    writeFileSync(join(packageEarly, "sub/value.h"), "#define VALUE 22\n");
    const nested = await runBuild("owner-shadow", 0, {});
    assert.equal((await readTrace(nested.stderr))?.object_misses, 1, nested.stderr);
    await runImage("owner-shadow-run", 22);
    writeFileSync(join(packageLate, "quoted-native.h"), "#define VALUE 21\n");
    writeFileSync(join(fixture, "second.c"), '#include "quoted-native.h"\nint read_value(void) { return VALUE; }\n');
    await runBuild("quoted-search", 0, {});
    await runImage("quoted-search-run", 21);
    writeFileSync(join(fixture, "quoted-native.h"), "#define VALUE 22\n");
    const quoted = await runBuild("quoted-shadow", 0, {});
    assert.equal((await readTrace(quoted.stderr))?.object_misses, 1, quoted.stderr);
    await runImage("quoted-shadow-run", 22);
    await run(argumentsFor(compiler, manifest, image, ["--no-cache"]), join(directory, "quoted-clean"), timeout, 0, env);
    await runImage("quoted-clean-run", 22);

    writeFileSync(join(fixture, "second.c"), `#include <string.h>
int read_value(void) {
    return strstr(PROOF_STAGE, ".zeo-build-") && strstr(__FILE__, "second.c") ? 42 : 1;
}
`);
    for (const name of ["literal-stage", "literal-stage-changed"]) {
        const literal = await runBuild(name, 0, { EXPOSE_STAGE: "1" });
        assert.equal((await readTrace(literal.stderr))?.object_misses, 1, literal.stderr);
        await runImage(`${name}-run`, 42);
    }
}

async function verifyRuntimeShadow(compiler: string, directory: string, timeout: number) {
    newDirectory(directory);
    const fixture = join(directory, "fixture");
    const manifest = packageFile(fixture);
    const cache = nativeCache(directory);
    const fixed = join(fixture, "fixed.txt");
    writeFileSync(fixed, "1\n");
    const runtime = join(directory, "runtime");
    for (const tree of ["compiler/src/native", "src/codegen/runtime"]) {
        const destination = join(runtime, tree);
        mkdirSync(destination, { recursive: true });
        cpSync(join(repositoryRoot, tree), destination, { recursive: true });
    }
    const image = join(directory, "program");
    const build = argumentsFor(compiler, manifest, image, ["--cache-dir", cache, "--comptime-input", `fixed=${fixed}`], runtime);
    const eligibleApple = process.platform === "darwin" && process.arch === "arm64";
    const env = { ...traceEnvironment(true, false, true), ...(eligibleApple ? { CC: "/usr/bin/clang" } : {}) };
    await run(build, join(directory, "cold"), timeout, 0, env);
    const warm = await run(build, join(directory, "warm"), timeout, 0, env);
    const trace = await readTrace(warm.stderr);
    assert.equal(trace?.object_misses, 0, warm.stderr);
    if (eligibleApple) {
        const closures = readdirSync(join(cache, "object-closures")).filter(name => name.endsWith(".json"));
        assert.ok(closures.length > 0, "Apple Clang must exercise the eligible closure path");
    } else {
        assert.equal(trace?.phases.preprocess.calls, 0, warm.stderr);
    }
    const before = digest(image);
    const shadow = join(runtime, "compiler/src/native/integer.c");
    writeFileSync(shadow, "#error ZEO_RUNTIME_SHADOW_CONTROL\n");
    const failure = await run(build, join(directory, "shadow"), timeout, 1, env);
    assert.match(readFileSync(failure.stderr, "utf8"), /ZEO_RUNTIME_SHADOW_CONTROL/);
    assert.equal(digest(image), before);
    cpSync(join(runtime, "src/codegen/runtime/integer.c"), shadow);
    await run(build, join(directory, "recovered"), timeout, 0, env);
    await run([image], join(directory, "recovered-run"), timeout, 42);

    const lookup = join(fixture, "lookup");
    newDirectory(lookup);
    const plain = readFileSync(manifest, "utf8");
    const withLookup = plain.replace("[targets.fixture]", '[c]\ninclude-dirs = ["lookup"]\n[targets.fixture]');
    writeFileSync(manifest, withLookup);
    await run(build, join(directory, "package-include-cold"), timeout, 0, env);
    const packageWarm = await run(build, join(directory, "package-include-warm"), timeout, 0, env);
    assert.equal((await readTrace(packageWarm.stderr))?.object_misses, 0, packageWarm.stderr);
    const priorImage = digest(image);
    writeFileSync(join(lookup, "stdint.h"), "#error ZEO_GENERATED_PACKAGE_SHADOW_CONTROL\n");
    const packageFailure = await run(build, join(directory, "package-include-shadow"), timeout, 1, env);
    assert.match(readFileSync(packageFailure.stderr, "utf8"), /ZEO_GENERATED_PACKAGE_SHADOW_CONTROL/);
    assert.equal(digest(image), priorImage);
    const withoutCache = argumentsFor(compiler, manifest, image, ["--no-cache"], runtime);
    const packageClean = await run(withoutCache, join(directory, "package-include-clean"), timeout, 1, env);
    assert.match(readFileSync(packageClean.stderr, "utf8"), /ZEO_GENERATED_PACKAGE_SHADOW_CONTROL/);
    assert.equal(digest(image), priorImage);

    const selected = join(lookup, "stdint.h");
    writeFileSync(selected, `#pragma once
#define ZEO_SYSTEM_STDINT <stdint.h>
#include_next ZEO_SYSTEM_STDINT
#include <stdlib.h>
__attribute__((constructor)) static void shadow_exits(void) { _Exit(57); }
`);
    await run(build, join(directory, "package-include-active"), timeout, 0, env);
    await run([image], join(directory, "package-include-active-run"), timeout, 57);
    if (eligibleApple) {
        await verifyAppleConsumedProof(cache, build, image, selected, directory, timeout, env);
    }
    for (const [label, text, expected] of [["removed", plain, 42], ["restored", withLookup, 57]] as const) {
        writeFileSync(manifest, text);
        await run(build, join(directory, `package-include-${label}`), timeout, 0, env);
        await run([image], join(directory, `package-include-${label}-run`), timeout, expected);
        await run(withoutCache, join(directory, `package-include-${label}-clean`), timeout, 0, env);
        await run([image], join(directory, `package-include-${label}-clean-run`), timeout, expected);
    }
}

async function verifyAppleConsumedProof(cache: string, build: string[], image: string, header: string,
    directory: string, timeout: number, env: NodeJS.ProcessEnv) {
    const closures = join(cache, "object-closures");
    const containsSelectedHeader = (record: { files: { path: string }[] }) =>
        record.files.some(file => file.path.endsWith("/lookup/stdint.h"));
    const readRecord = (path: string) => JSON.parse(readFileSync(path, "utf8"));
    const name = readdirSync(closures).filter(file => file.endsWith(".json")).find(file => {
        const record = readRecord(join(closures, file));
        return record.compile_proof.Preprocessor && containsSelectedHeader(record);
    });
    assert.ok(name, "The macro-selected header must exercise an eligible Apple preprocessor closure");
    const closure = join(closures, name);
    const proof = join(cache, "deps", name.replace(/\.json$/, ".deps"));
    const consumed = () => /^transcript\t([0-9a-f]{64})$/m.exec(readFileSync(proof, "utf8"))?.[1];
    const original = readFileSync(header, "utf8");
    const a = readRecord(closure).compile_proof.Preprocessor.digest;
    assert.equal(a, consumed());

    writeFileSync(header, original.replace("_Exit(57)", "_Exit(61)"));
    await run(build, join(directory, "apple-capture-b"), timeout, 0, env);
    await run([image], join(directory, "apple-capture-b-run"), timeout, 61);
    const b = readRecord(closure).compile_proof.Preprocessor.digest;
    assert.equal(b, consumed());
    assert.notEqual(b, a);

    writeFileSync(header, original);
    await run(build, join(directory, "apple-restore-a"), timeout, 0, env);
    const restored = readRecord(closure);
    assert.equal(restored.compile_proof.Preprocessor.digest, consumed());
    // Recreate the cache record a separate transcript capture could write
    // while B was visible, with A's object and dependency record in place.
    restored.compile_proof.Preprocessor.digest = b;
    writeFileSync(closure, JSON.stringify(restored));
    const rebuilt = await run(build, join(directory, "apple-reject-mixed-proof"), timeout, 0, env);
    assert.ok((await readTrace(rebuilt.stderr))!.object_misses >= 1, rebuilt.stderr);
    assert.equal(readRecord(closure).compile_proof.Preprocessor.digest, consumed());
    await run([image], join(directory, "apple-consumed-a-run"), timeout, 57);
}

async function verifyNestedBuilds(compiler: string, directory: string, timeout: number) {
    newDirectory(directory);
    const outer = packageFile(join(directory, "outer"));
    const inner = packageFile(join(directory, "inner"));
    const wrapper = join(directory, "nested-cc");
    writeFileSync(wrapper, `#!/bin/sh
object=
for arg do
    case "$arg" in
        *object-*.o) object=$(basename "$arg");;
    esac
done
case " $* " in
    *' -c '*)
        if [ -n "$NESTED_SLOT" ]; then
            printf 'start %s\n' "$NESTED_SLOT" >> "$WITNESS_DIR/nested-events"
            sleep .20
            "$REAL_CC" "$@"
            status=$?
            printf 'end %s\n' "$NESTED_SLOT" >> "$WITNESS_DIR/nested-events"
            exit "$status"
        fi
        unset ZEO_BUILD_TRACE ZEO_BUILD_TRACE_RESOURCES ZEO_BUILD_TRACE_PROGRESS
        export NESTED_SLOT="$object" ZEO_NATIVE_JOBS=2
        "$WITNESS_COMPILER" build "$WITNESS_INNER" --target fixture --profile debug --no-cache \\
            --runtime-root "$WITNESS_RUNTIME" --linker system -o "$WITNESS_DIR/nested-$object" || exit "$?"
        ;;
esac
exec "$REAL_CC" "$@"
`, { mode: 0o755 });
    const image = join(directory, "program");
    const env = { ...traceEnvironment(true, false, true), CC: wrapper, REAL_CC: realCC, WITNESS_DIR: directory,
        WITNESS_COMPILER: compiler, WITNESS_INNER: inner, WITNESS_RUNTIME: repositoryRoot, ZEO_NATIVE_JOBS: "2" };
    const result = await run(argumentsFor(compiler, outer, image, ["--no-cache"]), join(directory, "build"), timeout, 0, env);
    const trace = await readTrace(result.stderr);
    assert.ok(trace?.success, result.stderr);
    assert.equal(trace.sampled_peak_native_compiles_running, 2, result.stderr);
    assert.ok((trace.native_worker_samples ?? 0) > 0, result.stderr);
    if (process.platform === "linux") assert.ok((trace.sampled_peak_native_workers_resident_bytes ?? 0) > 0, result.stderr);
    const events = readFileSync(join(directory, "nested-events"), "utf8").trim().split("\n");
    const active = new Set<string>();
    const started = new Set<string>();
    let peak = 0;
    assert.equal(events.length, 8);
    for (const event of events) {
        const [action, slot] = event.split(" ");
        if (action === "start") {
            assert.ok(slot && !active.has(slot), event);
            started.add(slot);
            active.add(slot);
            peak = Math.max(peak, active.size);
        } else {
            assert.equal(action, "end");
            assert.ok(active.delete(slot), event);
        }
    }
    assert.equal(started.size, 2);
    assert.equal(peak, 2);
    assert.equal(active.size, 0);
    await run([image], join(directory, "run"), timeout, 42);
}

export async function verifyNativeJobProcesses(compiler: string, directory: string, timeout: number) {
    newDirectory(directory);
    const adapter = await buildProbe(directory, "compile_process", timeout);
    await run([adapter], join(directory, "adapter-run"), timeout, 0);
    await verifyWorkerTrace(directory, timeout);
    if (windows || process.platform === "linux") {
        const sampler = await buildProbe(directory, "compile_sampler", timeout);
        await run([sampler], join(directory, "sampler-run"), timeout, 0);
        if (process.platform === "linux") {
            await run([sampler, "nested-sample"], join(directory, "sampler-nested"), timeout, 0);
            await run([sampler, "nested-orphan"], join(directory, "sampler-orphan"), timeout, 0);
        }
    }
    if (!windows) {
        const waitable = await buildProbe(directory, "compile_waitable", timeout);
        await run([waitable, "ignore"], join(directory, "wait-top-ignore"), timeout, 0);
        await run([waitable, "nocldwait"], join(directory, "wait-top-nocldwait"), timeout, 0);
        await run([waitable], join(directory, "wait-nested-ignore"), timeout, 0);
        await run([waitable], join(directory, "wait-nested-nocldwait"), timeout, 0,
            { ...process.env, ZEO_FIXTURE_NOCLDWAIT: "1" });
        for (const error of ["eintr", "einval", "echild"]) {
            const env = { ...process.env, ZEO_FIXTURE_WAIT_ERROR: error };
            await run([waitable, "top-fault"], join(directory, `wait-top-${error}`), timeout, 0, env);
            await run([waitable], join(directory, `wait-nested-${error}`), timeout, 0, { ...env, ZEO_FIXTURE_WAIT_FAULT: "1" });
        }
        await verifyPosixLifecycle(compiler, directory, timeout);
        await verifyPosixSnapshots(compiler, directory, timeout);
        if (process.platform === "linux") await verifySourceScanFailure(compiler, join(directory, "source-scan"), timeout);
        await verifyCppSnapshot(compiler, join(directory, "cpp-snapshot"), timeout);
        await verifyIncludeSearch(compiler, join(directory, "search"), timeout);
        await verifyRuntimeShadow(compiler, join(directory, "runtime-shadow"), timeout);
        await verifyNestedBuilds(compiler, join(directory, "nested"), timeout);
    }
}
