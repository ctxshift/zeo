import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { nativeCompiler, newDirectory, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";

const driver = "zeo-fixture-cc";

function paddedPath(bytes: number, directories: string[], fill = "x") {
    const tail = directories.concat("/usr/bin", "/bin").join(":");
    const missing = "/zeo-fixture-missing/";
    const block = missing + fill.repeat(100) + ":";
    const padding = bytes - Buffer.byteLength(missing + ":" + tail);
    assert.ok(padding >= 0, "fixture directories exceed the requested PATH length");
    const prefix = block.repeat(Math.floor(padding / Buffer.byteLength(block)));
    return prefix + missing + "x".repeat(padding - Buffer.byteLength(prefix)) + ":" + tail;
}

export async function runPosixCompilerPath(compiler: string, work: string, output: string, timeout: number) {
    if (process.platform !== "linux" && process.platform !== "darwin") {
        throw new UsageError("--posix-compiler-path requires Linux or macOS");
    }
    const first = join(work, "first");
    const second = join(work, "second");
    const source = join(work, "src");
    for (const dir of [first, second, source]) newDirectory(dir);
    for (const [dir, value] of [[first, 42], [second, 43]] as const) {
        writeFileSync(join(dir, driver), `#!/bin/sh
PATH=$ZEO_FIXTURE_TOOL_PATH
export PATH
exec "$ZEO_FIXTURE_REAL_CC" -DZEO_PATH_WITNESS=${value} "$@"
`, { mode: 0o755 });
    }
    const manifest = join(work, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
common-sources = ["witness.c"]
[package]
name = "posix-compiler-path"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`);
    writeFileSync(join(work, "witness.c"), "int selected(void) { return ZEO_PATH_WITNESS; }\n");
    writeFileSync(join(source, "main.zeo"), `extern C fn selected() -> i32;
fn main() -> i32 {
    // SAFETY: The fixture defines int selected(void), matching this C ABI declaration.
    unsafe {
        return selected();
    }
}
`);

    const tool = nativeCompiler();
    const environment: NodeJS.ProcessEnv = {
        ...traceEnvironment(true, false, false),
        ZEO_CACHE_MAX_ENTRIES: "65536",
        ZEO_FIXTURE_REAL_CC: tool.includes("/") ? resolve(tool) : tool,
        ZEO_FIXTURE_TOOL_PATH: process.env.PATH ?? "/usr/bin:/bin",
    };
    delete environment.ZEO_CACHE_MAX_BYTES;
    const cache = join(work, "cache");
    const program = join(work, "program");
    const samples = [];
    async function build(name: string, path: string, cc: string, expected: number | RegExp,
        cacheDir = cache, image = program) {
        const logs = join(output, name);
        newDirectory(logs);
        const env = { ...environment, PATH: path, CC: cc };
        const args = [compiler, "build", manifest, "--target", "fixture", "--profile", "iteration",
            "--linker", "system", "--runtime-root", repositoryRoot, "--cache-dir", cacheDir, "-o", image];
        const result = await capture(args, logs, timeout, env, work);
        assert.equal(result.timedOut, false, result.stderr);
        assert.equal(result.launchError, undefined, result.stderr);
        assert.equal(result.exit, typeof expected === "number" ? 0 : 1, result.stderr);
        const trace = await readTrace(result.stderr);
        assert.ok(trace, result.stderr);
        assert.equal(trace.success, typeof expected === "number", result.stderr);
        let programExit: number | null = null;
        if (typeof expected === "number") {
            const run = join(logs, "run");
            newDirectory(run);
            const witness = await capture([image], run, timeout, env, work);
            assert.equal(witness.timedOut, false, witness.stderr);
            assert.equal(witness.exit, expected, witness.stderr);
            programExit = witness.exit;
        } else {
            assert.match(readFileSync(result.stderr, "utf8"), expected);
        }
        samples.push({ name, pathBytes: Buffer.byteLength(path), buildExit: result.exit, programExit,
            seconds: result.wall_seconds, trace });
        writeFileSync(join(output, "samples.json"), JSON.stringify(samples, null, 2) + "\n");
        console.error(`POSIX compiler PATH ${name} ${result.wall_seconds.toFixed(3)}s`);
        return trace;
    }

    const order = [first, second];
    const longPath = paddedPath(12_000, order);
    assert.ok(Buffer.byteLength(longPath.slice(0, longPath.indexOf(first))) > 4096);
    const cold = await build("absolute", longPath, join(first, driver), 42);
    assert.ok(cold.object_misses > 0);
    assert.equal(cold.link_misses, 1);
    const unicode = paddedPath(4900, order, "é");
    assert.ok(unicode.length < 4096 && Buffer.byteLength(unicode) > 4096);
    for (const [name, path] of [
        ["4096-bytes", paddedPath(4096, order)], ["4097-bytes", paddedPath(4097, order)],
        ["multibyte", unicode], ["long-warm", longPath],
    ]) {
        const warm = await build(name, path, driver, 42);
        assert.equal(warm.object_hits, cold.object_misses, name);
        assert.equal(warm.object_misses, 0, name);
        assert.equal(warm.link_hits, 1, name);
    }
    const reversed = paddedPath(12_000, [second, first]);
    const changed = await build("reordered", reversed, driver, 43);
    const clean = await build("clean-oracle", reversed, driver, 43, join(work, "clean-cache"), join(work, "clean-program"));
    assert.equal(changed.frontend_cache_hits, 1);
    assert.equal(changed.object_hits, 0);
    assert.equal(changed.object_misses, cold.object_misses);
    assert.equal(clean.object_misses, changed.object_misses);
    assert.equal(changed.link_misses, 1);
    await build("missing", longPath, "zeo-fixture-missing-cc",
        /cannot run C compiler 'zeo-fixture-missing-cc' from CC: executable not found/);
}
