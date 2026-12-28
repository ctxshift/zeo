import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { capture, validBuild } from "./build_trace.ts";
import { cli, digest, newDirectory, runCli, sha256 } from "../shared/harness.ts";
import { fixtureRoot, repositoryRoot } from "../shared/paths.ts";

const marker = Buffer.from("\r\nzeo_pp_boundary_probe\r\n");
const spanCount = 48;
const metrics = ["framing", "zeo_span_sha", "native_span_sha", "open_close", "read",
    "producer_read_sha", "copy", "rename", "replace", "cleanup"];

await runCli(import.meta.main, async () => {
    const args = cli("msvc_cache_operations.ts --compiler PATH --package-cache DIR --transcripts DIR --output NEW_DIR [--notes TEXT]", {
        compiler: { type: "string" }, "package-cache": { type: "string" }, transcripts: { type: "string" },
        output: { type: "string" }, notes: { type: "string" },
    });
    if (!args) return 0;
    assert.equal(process.platform, "win32");
    assert.equal(process.arch, "x64");
    const compiler = resolve(args.required("compiler"));
    const packages = resolve(args.required("package-cache"));
    const transcripts = resolve(args.required("transcripts"));
    const output = resolve(args.required("output"));
    const names = readdirSync(transcripts, { withFileTypes: true })
        .filter(entry => entry.isFile() && entry.name.endsWith(".i")).map(entry => entry.name).sort();
    assert.equal(names.length, spanCount, "supply one 48-unit preprocessing batch");
    const paths = names.map(name => join(transcripts, name));
    const payloadBytes = paths.reduce((total, path) => total + statSync(path).size, 0);
    assert.ok(payloadBytes + spanCount * marker.length <= 128 * 1024 * 1024, "batch exceeds the capture limit");
    const spans = paths.map(path => readFileSync(path));
    for (const span of spans) assert.ok(span.length > 0 && !span.includes(marker), "empty span or ambiguous marker");
    const batch = Buffer.concat(spans.flatMap(span => [marker, span]));
    const spanHashes = spans.map(sha256);
    const batchSha256 = sha256(batch);

    newDirectory(output);
    const target = join(repositoryRoot, "target");
    mkdirSync(target, { recursive: true });
    const work = mkdtempSync(join(target, "msvc-cache-operations-"));
    const source = join(work, "src", "driver");
    mkdirSync(source, { recursive: true });
    writeFileSync(join(work, "batch.i"), batch);
    writeFileSync(join(work, "oracle.txt"), spanHashes.join("") + batchSha256);

    const compilerRoot = join(repositoryRoot, "compiler");
    const manifest = readFileSync(join(compilerRoot, "package.toml"), "utf8")
        .replace(/^common-sources = .*\r?\n/m, "")
        .replace(/\[c\.windows-[^\]]+\]\r?\nsources = .*\r?\n/g, "");
    writeFileSync(join(work, "package.toml"), manifest);
    copyFileSync(join(compilerRoot, "package.lock"), join(work, "package.lock"));

    const digestSource = readFileSync(join(compilerRoot, "src/resolver/digest.zeo"), "utf8");
    const digestEnd = digestSource.indexOf("// The single-source type checker");
    assert.ok(digestEnd > 0, "portable resolver digest source boundary not found");
    const portable = digestSource.slice(0, digestEnd).replace("use core.string_builder as strings;", "use std.file;");
    const fixture = join(fixtureRoot, "native-cache");
    writeFileSync(join(source, "main.zeo"), portable + `const PROBE_BYTES: usize = ${batch.length};\n` +
        readFileSync(join(fixture, "cache_operations.zeo"), "utf8"));
    const object = join(work, "cache_operations.obj");
    const executable = join(work, "cache_operations.exe");
    const nativeSource = join(compilerRoot, "src", "native");
    const env = { ...process.env, TMP: work, TEMP: work, TMPDIR: work, ZEO_TOOLCHAIN_CACHE_DIR: join(work, "tools") };
    assert.ok(!env.CL && !env._CL_, "MSVC options must come from the recorded command");
    const cl = execFileSync("where.exe", ["cl.exe"], { encoding: "utf8", env, windowsHide: true }).trim().split(/\r?\n/)[0];
    const run = async (name: string, argv: string[], seconds: number) => {
        const log = join(output, name);
        mkdirSync(log);
        const result = await capture(argv, log, seconds, env, work);
        assert.ok(validBuild(result), `${name} failed (exit ${result.exit})\n${readFileSync(result.stderr, "utf8").slice(-4000)}`);
        return result;
    };
    await run("native-fixture", [cl, "/nologo", "/std:c17", "/O2", "/Gy", "/c",
        "/I" + nativeSource, "/Fo" + object, join(fixture, "cache_operations.c")], 60);
    await run("probe-build", [compiler, "build", join(work, "package.toml"), "--target", "zeo-dev", "--locked",
        "--package-cache", packages, "--runtime-root", repositoryRoot, "--no-cache", "--link-input", object,
        "--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", "-o", executable], 120);
    const powerScheme = execFileSync("powercfg.exe", ["/GetActiveScheme"], { encoding: "utf8", windowsHide: true }).trim();
    const probe = await run("operations", [executable], 90);
    const rows = readFileSync(probe.stdout, "utf8").trim().split(/\r?\n/).map(line => {
        const [operation, elapsed, bytes, operations] = line.split(" ");
        const row = { operation, elapsedSeconds: Number(elapsed), bytes: Number(bytes), operations: Number(operations) };
        assert.ok(Number.isFinite(row.elapsedSeconds) && row.elapsedSeconds > 0);
        assert.ok(Number.isSafeInteger(row.bytes) && row.bytes >= 0);
        assert.ok(Number.isSafeInteger(row.operations) && row.operations > 0);
        return row;
    });
    assert.deepEqual(rows.map(row => row.operation), Array.from({ length: 4 }, () => metrics).flat());
    const report = { compilerSha256: digest(compiler), msvcSha256: digest(cl), powerScheme, notes: args.values.notes ?? null,
        batchSha256, framedBytes: batch.length, payloadBytes,
        transcripts: names.map((name, i) => ({ name, bytes: spans[i].length, sha256: spanHashes[i] })), rows };
    writeFileSync(join(output, "receipt.json"), JSON.stringify(report, null, 2) + "\n");
    console.log(`Verified ${spanCount} spans and the producer digest across ${rows.length / metrics.length} samples`);
    return 0;
});
