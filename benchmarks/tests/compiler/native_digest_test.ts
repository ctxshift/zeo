import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { appendFileSync, closeSync, copyFileSync, createReadStream, mkdirSync, openSync, readFileSync,
    statSync, symlinkSync, utimesSync, writeFileSync, writeSync } from "node:fs";
import { join, resolve } from "node:path";
import { repositoryRoot } from "../../src/shared/paths.ts";
import { capture, validBuild } from "../../src/build/build_trace.ts";
import { cli, integer, median, newDirectory, runCli, UsageError } from "../../src/shared/harness.ts";

function extract(source: string, first: string, next?: string) {
    const start = source.indexOf(first);
    const end = next === undefined ? source.length : source.indexOf(next, start + first.length);
    assert.ok(start >= 0 && end > start, "Missing digest probe source boundary " + first);
    return source.slice(start, end);
}

function prepareProbe(repo: string, root: string) {
    const linux = process.platform === "linux";
    const compiler = join(repo, "compiler");
    const read = (path: string) => readFileSync(join(compiler, path), "utf8");
    for (const dir of ["src/driver", "src/resolver", "src/native"]) mkdirSync(join(root, dir), { recursive: true });
    const manifest = read("package.toml")
        .replace(/^common-sources = .*$/m, 'common-sources = ["src/native/digest_probe.c"]')
        .replace(/\[c\.windows-[^\]]+\]\r?\nsources = .*\r?\n/g, "");
    writeFileSync(join(root, "package.toml"), manifest);
    copyFileSync(join(compiler, "package.lock"), join(root, "package.lock"));
    copyFileSync(join(compiler, "src/native/payload_path.c"), join(root, "src/native/payload_path.c"));
    copyFileSync(join(compiler, "src/native/native_compile_scope.h"), join(root, "src/native/native_compile_scope.h"));
    copyFileSync(join(compiler, "src/native/msvc_generated_inputs.h"), join(root, "src/native/msvc_generated_inputs.h"));
    const fixture = linux ? "digest_linux_probe.c" : "digest_probe.c";
    copyFileSync(join(repo, "benchmarks/fixtures/native-cache", fixture), join(root, "src/native/digest_probe.c"));

    // Exercise the production adapter and portable resolver reader in a
    // small package, using the compiler's existing locked dependencies.
    const payload = read("src/resolver/payload.zeo");
    const portable = extract(read("src/resolver/digest.zeo"), "use core;", "// The single-source type checker")
        .replace("use core.string_builder as strings;", "use std.file;");
    writeFileSync(join(root, "src/resolver/main.zeo"), portable
        + extract(payload, "pub fn native_file_digest(", "pub fn native_text_digest(")
        + extract(payload, "extern C fn zdev_sha256_bytes(", "fn collect_payload(")
        + extract(payload, "\nfn file_digest(")
        + "\npub enum Error { Read }\nfn read_error(_: file.FileError) -> Error { return Error.Read; }\n");

    const adapter = extract(read("src/driver/native_cache.zeo"), "extern C fn zdev_proof_file_hash(", "fn native_digest_text");
    writeFileSync(join(root, "src/driver/main.zeo"), `
use core;
use resolver;
use std.console;
use std.process;

enum NativeError { Read }
fn resolver_message(_: resolver.Error) -> NativeError { return NativeError.Read; }
extern C fn zdev_digest_probe_opens() -> u32;
extern C fn zdev_digest_probe_consumed() -> u32;
${linux ? "" : "extern C fn zdev_digest_probe_provider_attempts() -> u32;"}
extern C fn zdev_digest_probe_pipe() -> i32;
extern C fn zdev_digest_probe_running_image(path: RawPointer, length: usize) -> i32;
` + adapter + `
fn buffer_control(heap: &HeapAllocator) -> i32 {
    var input = match core.mem.allocate_heap(heap, 131089, 0) {
        Result.Ok(value) => move value,
        Result.Err(_) => return 4,
    };
    defer core.mem.release(move input);
    {
        const bytes = core.mem.slice_mut(&mut input);
        for i in 0..core.mem.len(bytes) {
            bytes[i] = core.num.truncate(u8, i * 73 + i / 3);
        }
    }
    const lengths: [usize; 5] = [0, 32767, 32768, 32769, 131089];
    for i in 0..5 {
        const span = core.mem.subslice(core.mem.slice(&input), 0, lengths[i]);
${linux ? "" : `        const before: u32;
        unsafe { before = zdev_digest_probe_provider_attempts(); }`}
        const digest = resolver.resolver_bytes_digest(span);
${linux ? "" : `        const attempts: u32;
        unsafe { attempts = zdev_digest_probe_provider_attempts() - before; }
        const expected: u32 = if lengths[i] < 32768 { 0 } else { 1 };
        if attempts != expected { return 7; }`}
        match core.text.validate(core.mem.slice_from_array(&digest)) {
            Result.Ok(text) => { _ = console.println(text); }
            Result.Err(_) => return 6,
        }
    }
    return 0;
}

fn main() -> i32 {
    var heap = core.mem.heap();
    defer core.mem.end(move heap);
    var arg = match core.mem.allocate_heap(&heap, 4096, 0) {
        Result.Ok(value) => move value,
        Result.Err(_) => return 4,
    };
    defer core.mem.release(move arg);
    var bytes = match core.mem.allocate_heap(&heap, 32 * 1024, 0) {
        Result.Ok(value) => move value,
        Result.Err(_) => return 4,
    };
    defer core.mem.release(move bytes);
    const path = match process.argument(1, &mut arg) {
        Result.Ok(value) => match value {
            Option.Some(text) => text,
            Option.None => return 5,
        },
        Result.Err(_) => return 5,
    };
    if core.bytes.equal(core.text.bytes(path), b"--pipe-control") {
        unsafe { return zdev_digest_probe_pipe(); }
    }
    if core.bytes.equal(core.text.bytes(path), b"--buffer-control") {
        return buffer_control(&heap);
    }
    if core.bytes.equal(core.text.bytes(path), b"--image-control") {
        const replacement = match process.argument(2, &mut bytes) {
            Result.Ok(value) => match value {
                Option.Some(text) => text,
                Option.None => return 5,
            },
            Result.Err(_) => return 5,
        };
        const replacement_bytes = core.text.bytes(replacement);
        unsafe { return zdev_digest_probe_running_image(core.mem.raw_slice(replacement_bytes), core.mem.len(replacement_bytes)); }
    }
    match native_digest(path, &mut bytes) {
        Result.Ok(digest) => {
            const text = match core.text.validate(core.mem.slice_from_array(&digest)) {
                Result.Ok(value) => value,
                Result.Err(_) => return 6,
            };
            _ = console.println(text);
        },
        Result.Err(_) => { _ = console.println("read-error"); },
    }
    const opens: u32;
    const consumed: u32;
    unsafe {
        opens = zdev_digest_probe_opens();
        consumed = zdev_digest_probe_consumed();
    }
    _ = console.println(match opens { 0 => "not opened", 1 => "opened once", _ => "reopened" });
    _ = console.println(if consumed == 0 { "no fault injected" } else { "fault after consumption" });
    return 0;
}
`);
}

async function imageDigest(image: string) {
    const hash = createHash("sha256");
    for await (const data of createReadStream(image)) hash.update(data);
    return hash.digest("hex");
}

async function verifyLinuxImage(executable: string, root: string, timeout: number, samples: number) {
    const invokeImage = async (image: string, label: string, fault: string, prepare?: (directory: string) => void) => {
        const evidence = join(root, label);
        newDirectory(evidence);
        prepare?.(evidence);
        const env = { ...process.env, ZEO_DIGEST_TEST_FAULT: fault };
        const result = await capture([image, "--image-control", image], evidence, timeout, env, evidence);
        assert.ok(validBuild(result), `${label} exited ${result.exit}: ${readFileSync(result.stderr, "utf8")}`);
        const [digest, backend, elapsed, stats] = readFileSync(result.stdout, "utf8").trimEnd().split("\n");
        const phase_ms = Number(elapsed) / 1_000_000;
        assert.ok(Number.isFinite(phase_ms) && phase_ms > 0, label);
        return { digest, backend, phase_ms, stats: Number(stats), wall_ms: result.wall_seconds * 1000 };
    };

    const expected = await imageDigest(executable);
    const host = await invokeImage(executable, "host", "host");
    assert.equal(host.digest, expected);
    assert.ok(host.backend === "openssl" || host.backend === "portable");
    assert.equal(host.stats, 2);
    const portable = await invokeImage(executable, "bundled", "image-no-provider");
    assert.equal(portable.digest, expected);
    assert.equal(portable.backend, "portable");
    const failedProvider = await invokeImage(executable, "provider-error", "image-provider-error");
    assert.equal(failedProvider.digest, expected);
    assert.equal(failedProvider.backend, host.backend === "openssl" ? "portable after error" : "portable");
    assert.equal((await invokeImage(executable, "interrupted", "interrupted")).digest, expected);
    for (const [fault, snapshots] of [["open", 0], ["read", 1], ["close", 2], ["image-short", 1],
        ["image-change", 4], ["image-change-bytes", 4]] as const) {
        const rejected = await invokeImage(executable, fault, fault);
        assert.equal(rejected.digest, "unavailable", fault);
        assert.equal(rejected.stats, snapshots, fault);
    }
    const metadataOnly = await invokeImage(executable, "ctime-only", "image-ctime-only");
    assert.equal(metadataOnly.digest, expected);
    assert.equal(metadataOnly.stats, 4);

    for (const stage of ["before", "during"]) {
        const image = join(root, "replaced-" + stage);
        const label = "image-replace-" + stage;
        copyFileSync(executable, image);
        const replacement = join(root, label, "replacement.bin");
        const replacementBytes = Buffer.concat([readFileSync(executable), Buffer.from("other image")]);
        const result = await invokeImage(image, label, label, () => writeFileSync(replacement, replacementBytes));
        assert.equal(await imageDigest(image), createHash("sha256").update(replacementBytes).digest("hex"));
        assert.equal(result.digest, expected);
    }

    const edited = join(root, "edited-image");
    copyFileSync(executable, edited);
    appendFileSync(edited, "a");
    const timestamp = 1_700_000_000;
    utimesSync(edited, timestamp, timestamp);
    const before = statSync(edited, { bigint: true });
    const first = await invokeImage(edited, "before-edit", "host");
    assert.equal(first.digest, await imageDigest(edited));
    const fd = openSync(edited, "r+");
    try {
        assert.equal(writeSync(fd, Buffer.from("b"), 0, 1, Number(before.size) - 1), 1);
    } finally {
        closeSync(fd);
    }
    utimesSync(edited, timestamp, timestamp);
    const after = statSync(edited, { bigint: true });
    assert.equal(after.size, before.size);
    assert.equal(after.mtimeNs, before.mtimeNs);
    const second = await invokeImage(edited, "after-edit", "host");
    assert.equal(second.digest, await imageDigest(edited));
    assert.notEqual(second.digest, first.digest);
    console.log(`Linux running image controls passed (host backend ${host.backend}, bundled fallback and identity changes)`);

    if (samples === 0) return;
    assert.equal(host.backend, "openssl", "The comparison requires the optional OpenSSL 3 provider");
    const large = join(root, "large-image");
    copyFileSync(executable, large);
    const size = 86 * 1024 * 1024;
    const padding = Buffer.alloc(1024 * 1024, 0x6d);
    for (let bytes = statSync(large).size; bytes < size; bytes += padding.length) {
        appendFileSync(large, padding.subarray(0, Math.min(padding.length, size - bytes)));
    }
    const largeDigest = await imageDigest(large);
    const timings: Record<string, { phase_ms: number; wall_ms: number }[]> = { openssl: [], portable: [] };
    for (let i = 0; i < samples; i++) {
        for (const backend of i % 2 === 0 ? ["openssl", "portable"] : ["portable", "openssl"]) {
            const result = await invokeImage(large, `sample-${i + 1}-${backend}`,
                backend === "openssl" ? "host" : "image-no-provider");
            assert.equal(result.digest, largeDigest);
            assert.equal(result.backend, backend);
            timings[backend].push({ phase_ms: result.phase_ms, wall_ms: result.wall_ms });
        }
    }
    const medians = Object.fromEntries(Object.entries(timings).map(([backend, runs]) => [backend, {
        phase_ms: median(runs.map(run => run.phase_ms)), wall_ms: median(runs.map(run => run.wall_ms)),
    }]));
    writeFileSync(join(root, "timings.json"), JSON.stringify({
        bytes: statSync(large).size, sha256: largeDigest, samples, medians, timings,
    }, null, 2) + "\n");
    console.log("Linux running image SHA-256 median milliseconds " + JSON.stringify(medians));
}

async function main(): Promise<number> {
    const config = cli("tests/compiler/native_digest_test.ts --compiler PATH --package-cache DIR --output DIR [--timeout SECONDS] [--image-samples N]", {
        compiler: { type: "string" }, "package-cache": { type: "string" }, output: { type: "string" },
        timeout: { type: "string", default: "60" },
        "image-samples": { type: "string", default: "0" },
    });
    if (!config) return 0;
    const linux = process.platform === "linux";
    if (!linux && process.platform !== "win32") throw new UsageError("This probe uses Linux or Windows file fault injection");
    const compiler = resolve(config.required("compiler"));
    const packages = resolve(config.required("package-cache"));
    const output = resolve(config.required("output"));
    const timeout = integer(config.required("timeout"));
    const samples = integer(config.required("image-samples"));
    if (timeout < 1 || timeout > 2_147_483) throw new UsageError("invalid timeout");
    if (samples < 0 || (samples > 0 && !linux)) throw new UsageError("image samples require Linux and a nonnegative count");
    const repo = repositoryRoot;
    const probe = join(output, "probe");
    const executable = join(output, linux ? "probe-linux" : "probe.exe");
    newDirectory(output);
    prepareProbe(repo, probe);
    const build = await capture([compiler, "build", join(probe, "package.toml"), "--target", "zeo-dev",
        "--no-cache", "--locked", "--package-cache", packages, "--runtime-root", repo,
        "--profile", samples > 0 ? "iteration" : "debug", "-o", executable], output, timeout, process.env, repo);
    assert.ok(validBuild(build), build.stderr);

    const data = Buffer.alloc(131089);
    for (let i = 0; i < data.length; ++i) data[i] = (i * 73 + Math.floor(i / 3)) & 255;
    const input = join(output, "binary \u03b2.bin");
    writeFileSync(input, data);
    const digest = createHash("sha256").update(data).digest("hex");
    const cases = [
        { label: "host", path: input, expected: digest, opens: "opened once" },
        { label: "open", path: input, expected: "read-error", opens: "opened once" },
        { label: "read", path: input, expected: "read-error", opens: "opened once", consumed: true },
        { label: "close", path: input, expected: "read-error", opens: "opened once" },
        { label: "missing", path: join(output, "missing.bin"), expected: "read-error", opens: "not opened" },
        { label: "directory", path: output, expected: "read-error", opens: "not opened" },
    ];
    if (linux) {
        const link = join(output, "linked.bin");
        symlinkSync(input, link);
        cases.push(
            { label: "symlink", path: link, expected: digest, opens: "opened once" },
            { label: "interrupted", path: input, expected: digest, opens: "opened once" },
            { label: "replaced", path: input, expected: "read-error", opens: "opened once" },
            { label: "device", path: "/dev/null", expected: createHash("sha256").digest("hex"), opens: "not opened" },
        );
    } else {
        cases.push({ label: "unavailable", path: input, expected: digest, opens: "not opened" });
    }
    for (const check of cases) {
        const evidence = join(output, check.label);
        newDirectory(evidence);
        if (check.label === "replaced") writeFileSync(join(evidence, "replacement.bin"), data);
        const env = { ...process.env, ZEO_DIGEST_TEST_FAULT: check.label };
        const result = await capture([executable, check.path], evidence, timeout, env, linux ? evidence : undefined);
        assert.ok(validBuild(result), result.stderr);
        assert.deepEqual(readFileSync(result.stdout, "utf8").trimEnd().split(/\r?\n/),
            [check.expected, check.opens, check.consumed ? "fault after consumption" : "no fault injected"], check.label);
        console.log("Native digest " + check.label + " passed");
    }
    for (const fault of linux ? ["host"] : ["host", "unavailable"]) {
        const evidence = join(output, "buffer-" + fault);
        newDirectory(evidence);
        const env = { ...process.env, ZEO_DIGEST_TEST_FAULT: fault };
        const result = await capture([executable, "--buffer-control"], evidence, timeout, env);
        assert.ok(validBuild(result), result.stderr);
        const expected = [0, 32767, 32768, 32769, data.length]
            .map(length => createHash("sha256").update(data.subarray(0, length)).digest("hex"));
        assert.deepEqual(readFileSync(result.stdout, "utf8").trimEnd().split(/\r?\n/), expected);
        console.log("Native buffer digest " + fault + " passed");
    }
    const pipe = join(output, "pipe");
    newDirectory(pipe);
    const result = await capture([executable, "--pipe-control"], pipe, timeout, process.env, linux ? pipe : undefined);
    assert.ok(validBuild(result), `Named pipe must remain available to its sole reader (exit ${result.exit})`);
    console.log("Native digest named pipe passed");
    const image = join(output, "running-image");
    newDirectory(image);
    if (linux) {
        await verifyLinuxImage(executable, image, timeout, samples);
    } else {
        const imageControl = await capture([executable, "--image-control", compiler], image, timeout, process.env);
        assert.ok(validBuild(imageControl), `Running image control rejected the wrong file (exit ${imageControl.exit})`);
        assert.equal(readFileSync(imageControl.stdout, "utf8").trim(), await imageDigest(executable));
        console.log("Native digest running image and replacement passed");
    }
    return 0;
}

await runCli(import.meta.main, main);
