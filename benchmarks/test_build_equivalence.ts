import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import test from "node:test";
import { applyScenario, buildSpec, checkoutIdentity, compilerIdentity, exactTools, execute, generate, hostConfig, LANGUAGES,
    measureOne, oracle, pinnedRustVersions, rejectCargoAncestryConfig, ROTATIONS, runMeasurement, stableHash, summarize } from "./build_equivalence.ts";
import { digest, maxBuffer, readJson, sha256 } from "./harness.ts";
import { repo, scratch, writeText } from "./specialty.ts";

const file = (root: string, path: string) => readFileSync(join(root, path), "utf8");
const fakeTools = (root: string) => ({
    zeo: join(root, "zeo.exe"), rustc: join(root, "rustc.exe"), cargo: join(root, "cargo.exe"),
    go: join(root, "go.exe"), native: join(root, "cl.exe"),
});
function result(command: string[], exit: number, seconds = 0.1, stdout = "", stderr = "") {
    return { command, exit, seconds, stdout, stderr, timeout: undefined, launch_error: undefined, interrupted: undefined };
}

test("pinned Cargo rejects a mismatched host from its verbose version", async () => {
    const target = "x86_64-pc-windows-msvc";
    const calls: string[][] = [];
    const probe = async (argv: string[]) => {
        calls.push(argv);
        const host = argv[0] === "rustc" ? target : "x86_64-unknown-linux-gnu";
        return result(argv, 0, 0.1, `${argv[0]} 1.91.1 (fixture)\r\nhost: ${host}\r\n`);
    };
    await assert.rejects(pinnedRustVersions("rustc", "cargo", target, probe), /cargo.*x86_64-pc-windows-msvc host/);
    assert.deepEqual(calls, [["rustc", "-vV"], ["cargo", "-vV"]]);
});

test("generator has one stable graph and equal semantic nodes", () => scratch("test-build-eq-", async root => {
    const first = generate(join(root, "first")), second = generate(join(root, "second"));
    assert.deepEqual(first, second);
    assert.deepEqual(readJson(join(root, "first/manifest.json")), first);
    assert.equal(first.graph_sha256, stableHash(first.graph));
    assert.equal(first.graph_sha256, "c80a5fd545c54cd7db52b87563d0a04814b328218c37a273da81cfdff5794344");
    assert.equal(first.graph.nodes.length, 128);
    assert.equal(first.graph.root.id, "app");
    assert.equal(first.expected_u32, 926032480);
    assert.equal(oracle(first.graph), first.expected_u32);
    for (const language of LANGUAGES) assert.equal(first.languages[language].semantic_source_nodes, 129);
    for (const node of first.graph.nodes) assert.equal(node.dependencies.length, node.layer === 0 ? 0 : 2);
    assert.ok(first.languages.rust.representational_files["Cargo.lock"]);
}));

test("private and public edits have declared hashes and fanout", () => scratch("test-build-eq-", async root => {
    const privateFixture = join(root, "private"), publicFixture = join(root, "public");
    const manifest = generate(privateFixture);
    generate(publicFixture);
    assert.deepEqual(manifest.edit_node_direct_consumers, ["node_l4_n00", "node_l4_n11"]);
    for (const language of LANGUAGES) {
        applyScenario(privateFixture, language, "private-body", manifest);
        assert.equal(manifest.changed_semantic_sources["private-body"][language].length, 1);
        applyScenario(publicFixture, language, "public-signature", manifest);
        assert.equal(manifest.changed_semantic_sources["public-signature"][language].length, 3);
    }
}));

test("emitted sources follow graph edges and match the public API shape", () => scratch("test-build-eq-", async root => {
    const fixture = join(root, "fixture"), manifest = generate(fixture);
    const markers = {
        zeo: (id: string) => [`use ${id};`, `${id}.run(value)`],
        rust: (id: string) => [`use ${id};`, `${id}::run(value)`],
        go: (id: string) => [`/${id}"`, `${id}.Run(value)`],
    };
    const signatures = { zeo: "run(value: u32, adjustment: u32)", rust: "run(value: u32, adjustment: u32)",
        go: "Run(value uint32, adjustment uint32)" };
    for (const language of LANGUAGES) {
        for (const node of manifest.graph.nodes) {
            const path = manifest.languages[language].semantic_paths[node.id];
            const source = file(fixture, join(language, path));
            for (const dependency of node.dependencies) {
                for (const marker of markers[language](dependency)) assert.ok(source.includes(marker), marker);
            }
        }
        applyScenario(fixture, language, "public-signature", manifest);
        const target = manifest.languages[language].semantic_paths[manifest.edit_node];
        assert.ok(file(fixture, join(language, target)).includes(signatures[language]));
    }
}));

test("rotation repeats per case at three samples", () => {
    assert.deepEqual(ROTATIONS, [["zeo", "rust", "go"], ["rust", "go", "zeo"], ["go", "zeo", "rust"]]);
    assert.equal(ROTATIONS[3 % ROTATIONS.length], ROTATIONS[0]);
});

test("warm build is primed then restarted using the same isolated cache", () => scratch("test-build-eq-", async root => {
    const tools = fakeTools(root), sample = join(root, "sample");
    const calls: string[][] = [];
    const record = await measureOne("zeo", "private-body", 0, ROTATIONS[0], tools, sample, 1, 1, async argv => {
        calls.push(argv);
        if (argv.length === 1) return result(argv, 42, 0.01);
        assert.equal(argv[0], tools.zeo);
        writeText(argv[argv.indexOf("-o") + 1], "image");
        return result(argv, 0);
    });
    assert.equal(record.failure, undefined);
    assert.equal(calls.length, 3);
    assert.deepEqual(calls[0], calls[1]);
    assert.deepEqual(calls[2], [join(sample, "artifacts", "zeo" + hostConfig().exe_suffix)]);
    assert.equal(record.build?.seconds, 0.1);
    assert.equal(record.oracle?.seconds, 0.01);
    assert.equal(calls[0][calls[0].indexOf("--cache-dir") + 1], join(sample, "cache/zeo"));
}));

test("each language has a distinct explicit cache and Linux selects GNU targets", () => scratch("test-build-eq-", async root => {
    const cfg = hostConfig("linux"), fixture = join(root, "fixture"), sample = join(root, "sample");
    const manifest = generate(fixture, cfg), tools = fakeTools(root);
    const [zeo, rust, go] = LANGUAGES.map(language => buildSpec(language, tools, fixture, sample, cfg));
    assert.equal(manifest.settings.rust.target, "x86_64-unknown-linux-gnu");
    assert.equal(new Set([zeo.cache, rust.cache, go.cache]).size, 3);
    assert.ok(zeo.command.includes("--cache-dir"));
    assert.equal(rust.env.CARGO_TARGET_DIR, join(sample, "cache/rust/target"));
    assert.equal(go.env.GOCACHE, join(sample, "cache/go"));
    assert.ok(zeo.artifact.endsWith("zeo"));
    assert.ok(rust.artifact.includes("x86_64-unknown-linux-gnu"));
    assert.equal(go.env.GOOS, "linux");
    assert.ok(go.command.includes("-trimpath"));
    assert.ok(!go.command.includes("-trimpath=false"));
}));

test("controlled commands neutralize hostile build environment", () => scratch("test-build-eq-", async root => {
    const tools = fakeTools(root);
    const ambient = { RUSTFLAGS: "-C opt-level=0", RUSTC_WRAPPER: "wrapper", RUSTC_BOOTSTRAP: "1",
        CARGO_BUILD_TARGET: "hostile-target", CARGO_PROFILE_DEV_OPT_LEVEL: "0", CARGO_HOME: "hostile-cache",
        CARGO_TARGET_DIR: "shared-target", GOFLAGS: "-gcflags=all=-N", GOMODCACHE: "shared-modules",
        GOCACHE: "shared-cache", GOEXPERIMENT: "hostile", GOENV: "hostile", GOTOOLCHAIN: "auto",
        CC: "hostile-cc", CL: "/Od", _CL_: "/DREVIEW_INJECTED", CFLAGS: "-O0", LINK: "/invalid", _LINK_: "/invalid" };
    const cfg = hostConfig(), fixture = join(root, "fixture"), output = join(root, "sample");
    const [zeo, rust, go] = LANGUAGES.map(language => buildSpec(language, tools, fixture, output, cfg, ambient));
    assert.equal(zeo.env.CC, tools.native);
    for (const name of ["CC", "CL", "_CL_", "CFLAGS", "LINK", "_LINK_"] as const) {
        assert.equal(zeo.recorded_environment.neutralized_ambient[name], ambient[name]);
        assert.equal(rust.recorded_environment.neutralized_ambient[name], ambient[name]);
        assert.equal(Object.hasOwn(rust.env, name), false);
    }
    assert.equal(zeo.env.CL, undefined);
    for (const name of ["RUSTFLAGS", "RUSTC_WRAPPER", "CARGO_BUILD_TARGET", "CARGO_PROFILE_DEV_OPT_LEVEL", "RUSTC_BOOTSTRAP"]) {
        assert.equal(Object.hasOwn(rust.env, name), false);
    }
    assert.equal(rust.command[0], tools.cargo);
    assert.equal(rust.env.RUSTC, tools.rustc);
    assert.equal(rust.env.CARGO_TARGET_DIR, join(output, "cache/rust/target"));
    assert.notEqual(rust.env.CARGO_HOME, ambient.CARGO_HOME);
    assert.equal(go.env.GOENV, "off");
    assert.equal(go.env.GOTOOLCHAIN, "local");
    assert.equal(go.env.GOFLAGS, "");
    assert.equal(go.env.GOCACHEPROG, "");
    assert.equal(go.recorded_environment.neutralized_ambient.GOFLAGS, ambient.GOFLAGS);
    assert.notEqual(go.env.GOCACHE, ambient.GOCACHE);
}));

test("Cargo ancestry config is rejected", () => scratch("test-build-eq-", async root => {
    writeText(join(root, ".cargo/config.toml"), '[build]\nrustflags = ["-Copt-level=0"]\n');
    assert.throws(() => rejectCargoAncestryConfig(join(root, "fixture/rust")), /Cargo config/);
}));

test("launch failure and timeout are drained raw process records", async () => {
    const missing = await execute(["zeo-build-equivalence-missing-command"], 1);
    assert.equal(missing.exit, null);
    assert.ok(missing.launch_error);
    const timed = await execute([process.execPath, "-e", 'console.log("timeout out"); setInterval(() => {}, 500)'], 1);
    assert.equal(timed.exit, null);
    assert.equal(timed.timeout, true);
    assert.equal(timed.stdout.trim(), "timeout out");
});

test("an interrupted subprocess preserves already emitted output", () => scratch("test-build-eq-", async root => {
    // The real harness receives the same IPC message when launched by mise bench.
    const driver = join(root, "interrupt.mjs");
    const marker = join(root, "ready");
    const harness = new URL("./harness.ts", import.meta.url).href;
    const build = new URL("./build_equivalence.ts", import.meta.url).href;
    const script = "console.log('partial out'); require('node:fs').writeFileSync(process.argv[1], 'ready'); setInterval(() => {}, 1000)";
    writeFileSync(driver, `import { runCli } from ${JSON.stringify(harness)};
import { execute } from ${JSON.stringify(build)};
await runCli(true, async () => {
    const result = await execute([process.execPath, "-e", ${JSON.stringify(script)}, ${JSON.stringify(marker)}], 15);
    console.log(JSON.stringify(result));
    return 0;
});`);
    const child = spawn(process.execPath, [driver], { cwd: repo, stdio: ["ignore", "pipe", "pipe", "ipc"], windowsHide: true });
    const out: Buffer[] = [], err: Buffer[] = [];
    let bytes = 0;
    const capture = (chunks: Buffer[]) => (chunk: Buffer) => {
        bytes += chunk.length;
        if (bytes > maxBuffer) child.kill();
        else chunks.push(chunk);
    };
    child.stdout.on("data", capture(out));
    child.stderr.on("data", capture(err));
    const closed = new Promise<number | null>((resolve, reject) => {
        child.once("error", reject);
        child.once("close", resolve);
    });
    const deadline = Date.now() + 10_000;
    while (child.connected && !existsSync(marker) && Date.now() < deadline) {
        await Promise.race([closed, delay(25)]);
    }
    const ready = existsSync(marker) && child.connected;
    if (child.connected) child.send("benchmark-interrupt", () => {});
    const exit = await closed;
    assert.ok(ready, "benchmark child did not emit its partial result");
    assert.equal(exit, 130, Buffer.concat(err).toString());
    const record = JSON.parse(Buffer.concat(out).toString());
    assert.equal(record.interrupted, true);
    assert.equal(record.stdout.trim(), "partial out");
}));

test("interrupted checkpoint stops sampling and preserves earlier records", () => scratch("test-build-eq-", async root => {
    const paths = fakeTools(root);
    writeFileSync(paths.zeo, "compiler");
    for (const interruptAfter of [0, 1]) {
        let calls = 0;
        const first = { language: "zeo", case: "cold", sample: 0 } as const;
        const second = { language: "rust", case: "cold", sample: 0 } as const;
        const interrupted = { ...(interruptAfter === 0 ? first : second), interrupted: true, failure: "interrupted" } as const;
        const output = join(root, "output-" + interruptAfter);
        const report = await runMeasurement(paths.zeo, output, 3, 10, 2, "notes", ["cold"], {
            exactTools: async () => ({ paths }), hostEnvironment: async () => ({}), checkoutIdentity: async () => ({}),
            measureOne: async () => calls++ === interruptAfter ? interrupted : first,
        });
        assert.equal(calls, interruptAfter + 1);
        assert.equal(report.status, "partial");
        assert.equal(report.partial_reason, "operator interruption");
        const checkpoint = readJson<typeof report>(join(output, "report.json"));
        assert.deepEqual(checkpoint.records, interruptAfter === 0 ? [interrupted] : [first, interrupted]);
        assert.equal(checkpoint.method.build_timeout_seconds, 10);
        assert.equal(checkpoint.method.oracle_timeout_seconds, 2);
        assert.ok(!existsSync(join(output, "report.json.checkpoint")));
    }
}));

test("compiler identity is separate from the checkout revision and dirty status", () => scratch("test-build-eq-", async root => {
    const compiler = join(root, "foreign.exe");
    writeFileSync(compiler, "foreign compiler");
    assert.deepEqual(compilerIdentity(compiler), {
        path: compiler, sha256: digest(compiler), source_version: null, source_revision: null, provenance: "unknown",
    });
    const status = " M benchmark.ts\n?? local/\n";
    const responses = ["revision\n", "tree\n", status];
    assert.deepEqual(await checkoutIdentity(async argv => result(argv, 0, 0.1, responses.shift()!)), {
        revision: "revision", tree: "tree", dirty: true, status: [" M benchmark.ts", "?? local/"], status_sha256: sha256(status),
    });
}));

test("build duration excludes the executable oracle and failed observations", () => {
    const records = [
        { language: "zeo", case: "cold", build: result([], 0, 2), oracle: result([], 42, 50) },
        { language: "zeo", case: "cold", build: result([], 0, 99), failure: "oracle failed" },
    ] as const;
    const summary = summarize([...records])["cold/zeo"];
    assert.deepEqual(summary.raw_seconds, [2]);
    assert.equal(summary.median_seconds, 2);
    assert.equal(summary.failures, 1);
});

test("priming failure remains a raw observation", () => scratch("test-build-eq-", async root => {
    const failed = result(["compiler"], 1, 0.2, "out", "failure");
    const record = await measureOne("zeo", "unchanged", 0, ROTATIONS[0], fakeTools(root), join(root, "sample"), 1, 1, async () => failed);
    assert.deepEqual(record.prime, failed);
    assert.equal(record.failure, "cache priming failed or timed out");
    assert.equal(record.build, undefined);
}));

const smokeCompiler = process.env.ZEO_BUILD_EQ_SMOKE_COMPILER;
if (smokeCompiler) {
    test("controlled native tools build and run each language", () => scratch("test-build-eq-live-", async root => {
        const tools = await exactTools(smokeCompiler);
        const previous = process.env.LINK;
        process.env.LINK = "/invalid";
        try {
            for (const language of LANGUAGES) {
                const record = await measureOne(language, "cold", 0, ROTATIONS[0], tools.paths, join(root, language), 300, 30);
                assert.equal(record.failure, undefined, JSON.stringify(record));
                assert.equal(record.oracle?.exit, 42);
                assert.ok(!record.build?.stderr.includes("/invalid"));
            }
        } finally {
            if (previous === undefined) delete process.env.LINK;
            else process.env.LINK = previous;
        }
    }));
}
