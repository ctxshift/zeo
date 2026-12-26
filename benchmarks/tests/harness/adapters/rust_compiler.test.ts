import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import type { TestContext } from "node:test";
import type { command, CommandResult } from "../../../src/shared/harness.ts";
import { configurationFingerprint, runRustCompiler, validateCargoConfig } from "../../../src/self-host/rust_compiler.ts";
import { exeSuffix, repo } from "../../../src/shared/specialty.ts";

type Fault = "stale" | "fresh-zeo" | "fresh-lib" | "cold-reuse" | "warm-rebuild" | "changed-dependency"
    | "missing-bin" | "missing-lib" | "missing-rlib" | "lib-profile" | "bin-profile" | "timeout" | "oracle" | "identity" | "dirty";

const releaseProfile = { opt_level: "3", debuginfo: 0, debug_assertions: false, overflow_checks: false, test: false };

function fixture(t: TestContext, fault?: Fault, failCleanup = false) {
    const directory = mkdtempSync(join(tmpdir(), "zeo-rust-comparator-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    const output = join(directory, "report");
    const targets = new Map<string, number>();
    const calls: string[] = [];
    const env = { CARGO_HOME: join(directory, "cargo-home"), CC: join(directory, "cc") };
    const success = (stdout = "", seconds = 123): CommandResult => ({ exit: 0, seconds, stdout, stderr: "" });
    const execute: typeof command = async (args, timeout, env, _origin, options) => {
        assert.equal(options?.cwd, repo);
        const [tool, verb] = args;
        if (tool === "git") {
            if (verb === "status") return success(fault === "dirty" ? "?? build.rs\n" : "");
            return success("a".repeat(40) + "\n");
        }
        if (verb === "-Vv") {
            return success(`${tool} 1.91.1\r\nrelease: 1.91.1\r\ncommit-hash: ${"b".repeat(40)}\r\nhost: test-host\r\n`);
        }
        if (tool === "cargo") {
            const target = args.at(-1)!;
            const binary = join(target, "release", "zeo" + exeSuffix);
            const dependency = join(target, "release", "deps", "libdependency.rlib");
            assert.equal(env?.CARGO_TARGET_DIR, target);
            assert.equal(env.CARGO_BUILD_BUILD_DIR, target);
            assert.equal(env.RUSTC_WRAPPER, "");
            assert.equal(env.RUSTC_WORKSPACE_WRAPPER, "");
            assert.equal(env.CARGO_INCREMENTAL, "0");
            calls.push(verb);
            if (verb === "clean") {
                assert.deepEqual(args, ["cargo", "clean", "-p", "zeo", "--release", "--locked", "--offline", "--target-dir", target]);
                assert.equal(targets.get(target), 1);
                if (fault !== "stale") unlinkSync(binary);
                return success();
            }
            assert.deepEqual(args, ["cargo", "build", "--release", "--locked", "--offline", "-p", "zeo", "--bin", "zeo",
                "--message-format=json", "--jobs", "4", "--target-dir", target]);
            assert.equal(timeout, 20);
            assert(!existsSync(binary));
            const warm = targets.has(target);
            targets.set(target, warm ? 2 : 1);
            if (fault === "timeout") return { ...success("x".repeat(100_000), 20), exit: null, timeout: true };
            if (warm) assert(existsSync(dependency));
            else {
                assert.deepEqual(readdirSync(target), []);
                mkdirSync(dirname(dependency), { recursive: true });
                writeFileSync(dependency, "dependency");
            }
            if (fault !== "missing-bin") writeFileSync(binary, "compiler");
            const library = join(target, "release", "deps", "libzeo.rlib");
            if (fault !== "missing-rlib") writeFileSync(library, "library");
            const artifact = (name: string, kind: string, manifest_path: string, file: string, fresh: boolean, opt_level = "3") => ({
                reason: "compiler-artifact", package_id: `${name}-package`, manifest_path, target: { name, kind: [kind] },
                executable: kind === "bin" ? file : null, filenames: [file], fresh, profile: { ...releaseProfile, opt_level },
            });
            return success([
                artifact(warm && fault === "changed-dependency" ? "other" : "dep", "lib", join(repo, "dep", "Cargo.toml"), dependency,
                    warm ? fault !== "warm-rebuild" : fault === "cold-reuse"),
                ...(fault === "missing-lib" ? [] : [artifact("zeo", "lib", join(repo, "Cargo.toml"), library,
                    warm && fault === "fresh-lib", fault === "lib-profile" ? "2" : "3")]),
                artifact("zeo", "bin", join(repo, "Cargo.toml"), binary, warm && fault === "fresh-zeo", fault === "bin-profile" ? "0" : "3"),
                { reason: "build-finished", success: true },
            ].map(record => JSON.stringify(record)).join("\n"), warm ? 1.125 : 3.256);
        }
        calls.push(verb ?? "atomics");
        if (verb === "--build-info") {
            const reported = fault === "identity" ? join(repo, "Cargo.toml") : tool;
            return success(`zeo 0.3.5\nmanifest parser: abc\nlanguage surface: def\nexecutable: ${reported}\n`);
        }
        if (verb === "build") {
            assert.equal(args[2], "examples/atomics.zeo");
            assert(args.includes("--cache-dir"));
            writeFileSync(args.at(-1)!, "oracle");
            return success();
        }
        assert(existsSync(tool));
        return { ...success(), exit: fault === "oracle" ? 41 : 42 };
    };
    const remove: typeof rmSync = (path, options) => {
        assert.deepEqual(options, { recursive: true, maxRetries: 3, retryDelay: 100 });
        if (failCleanup) throw Object.assign(new Error("locked directory"), { code: "EBUSY", path });
        rmSync(path, options);
    };
    return { output, targets, calls, run: () => runRustCompiler({ output, samples: 2, jobs: 4, timeout: 20 }, execute,
        { environment: env, remove, configExists: () => false }) };
}

test("isolates pairs and reports only Cargo build wall times", async t => {
    const { output, targets, calls, run } = fixture(t);
    const report = await run();
    assert.equal(report.status, "passed");
    assert.deepEqual([...targets.values()], [2, 2]);
    const pair = ["build", "--build-info", "build", "atomics", "clean", "build", "--build-info", "build", "atomics"];
    assert.deepEqual(calls, [...pair, ...pair]);
    assert.deepEqual(report.samples.map(({ pair, state, wall_seconds, atomics_exit }) => [pair, state, wall_seconds, atomics_exit]), [
        [1, "empty-target", 3.256, 42], [1, "dependency-warm", 1.125, 42],
        [2, "empty-target", 3.256, 42], [2, "dependency-warm", 1.125, 42],
    ]);
    assert.deepEqual(readdirSync(output), ["report.json"]);
    assert(report.samples.every(sample => sample.rebuilt_zeo_artifacts === 2));
    for (const { cargo_profile } of report.samples) assert.deepEqual(cargo_profile, { lib: releaseProfile, bin: releaseProfile });
    assert.deepEqual(report.configuration!.cargo_config_sha256, []);
    assert.match(report.configuration!.environment_sha256.CC, /^[a-f0-9]{64}$/);
    const json = readFileSync(join(output, "report.json"), "utf8");
    assert.deepEqual(JSON.parse(json), report);
    assert(!json.includes(JSON.stringify(dirname(output)).slice(1, -1)));
});

for (const [fault, message] of [
    ["stale", /Stale Zeo executable/], ["fresh-zeo", /did not rebuild the Zeo package/], ["fresh-lib", /did not rebuild the Zeo package/],
    ["cold-reuse", /empty target reused a dependency/], ["warm-rebuild", /rebuilt a dependency/],
    ["changed-dependency", /different set of dependency artifacts/], ["missing-bin", /nonempty regular executable/],
    ["missing-lib", /did not report the Zeo library/], ["lib-profile", /Unexpected Cargo release profile for Zeo library/],
    ["missing-rlib", /Missing Zeo library output/], ["bin-profile", /Unexpected Cargo release profile for Zeo binary/],
    ["timeout", /timed out/], ["oracle", /exit 41, expected 42/], ["identity", /Unexpected Zeo build identity/],
    ["dirty", /Use a clean checkout/],
] as const) {
    test(`fails and retains bounded evidence for ${fault}`, async t => {
        const { output, run } = fixture(t, fault);
        await assert.rejects(run, message);
        assert.deepEqual(readdirSync(output).sort(), ["failure.log", "report.json"]);
        const report = JSON.parse(readFileSync(join(output, "report.json"), "utf8"));
        assert.equal(report.status, "failed");
        assert.equal(report.failure.log, "failure.log");
        assert.match(report.failure.message, message);
        if (fault === "dirty") assert.deepEqual(report.samples, []);
        if (fault === "timeout") {
            assert.equal(report.samples[0].exit, null);
            assert.equal(report.samples[0].wall_seconds, 20);
            const log = readFileSync(join(output, "failure.log"), "utf8");
            assert.match(log, /\[output clipped\]/);
            assert(log.length < 9_000);
        }
    });
}

test("recognizes disabled overrides and fingerprints Cargo config precedence and linker settings", t => {
    const directory = mkdtempSync(join(tmpdir(), "zeo-rust-config-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    const configDir = join(directory, "checkout", ".cargo");
    const cargoHome = join(directory, "cargo-home");
    const ancestorConfig = join(directory, ".cargo", "config");
    const checkoutConfig = join(configDir, "config");
    const shadowedConfig = join(configDir, "config.toml");
    const homeConfig = join(cargoHome, "config.toml");
    mkdirSync(configDir, { recursive: true });
    mkdirSync(dirname(ancestorConfig));
    mkdirSync(cargoHome);
    writeFileSync(checkoutConfig, '[target.host]\nlinker = "./tools/cc"\nrustflags = [ # empty\n]\n');
    writeFileSync(shadowedConfig, '[profile.release]\nlto = true');
    writeFileSync(homeConfig, '# global configuration\n');
    const env = { Cargo_Home: cargoHome, RustFlags: "", Cargo_Profile_Release_Lto: "", Cargo_Target_Host_Linker: join(directory, "cc") };
    const cwd = dirname(configDir);
    const configs = new Set([ancestorConfig, checkoutConfig, shadowedConfig, homeConfig]);
    const configExists: typeof existsSync = path => typeof path === "string" && configs.has(path) && existsSync(path);
    const fingerprint = (environment: NodeJS.ProcessEnv) => configurationFingerprint(environment, cwd, true, configExists);
    const initial = fingerprint(env);
    assert.equal(initial.cargo_config_sha256.length, 2);
    assert.deepEqual(Object.keys(initial.environment_sha256), ["CARGO_TARGET_HOST_LINKER"]);
    assert(!JSON.stringify(initial).includes(JSON.stringify(directory).slice(1, -1)));
    assert.notDeepEqual(initial, fingerprint({ ...env, Cargo_Target_Host_Linker: "other" }));
    writeFileSync(checkoutConfig, '[target.host]\nlinker = "./tools/other"\n');
    const edited = fingerprint(env);
    assert.notDeepEqual(edited.cargo_config_sha256, initial.cargo_config_sha256);
    assert.deepEqual(edited.cargo_config_resolution_sha256, initial.cargo_config_resolution_sha256);
    unlinkSync(shadowedConfig);
    renameSync(checkoutConfig, ancestorConfig);
    const moved = fingerprint(env);
    assert.deepEqual(moved.cargo_config_sha256, edited.cargo_config_sha256);
    assert.notEqual(moved.cargo_config_resolution_sha256[0], edited.cargo_config_resolution_sha256[0]);
    assert.equal(moved.cargo_config_resolution_sha256[1], edited.cargo_config_resolution_sha256[1]);
    for (const name of ["RustFlags", "Cargo_Encoded_Rustflags", "Cargo_Build_Rustflags", "Cargo_Target_Host_Rustflags", "Cargo_Profile_Release_Lto"]) {
        assert.throws(() => fingerprint({ ...env, [name]: "1" }), /Unset (?:CARGO_|RUSTFLAGS)/);
    }
});

test("rejects Cargo config profile overrides and nonempty rustflags", () => {
    for (const config of [
        '[ "profile" . release ]\nlto = true', '"prof\\u0069le".release.codegen-units = 1',
        'profile = { release = { debug = true } }',
    ]) assert.throws(() => validateCargoConfig(config), /profile override/);
    for (const config of [
        '[build]\nrustflags = ["-Ctarget-cpu=native"]',
        'target.\'cfg(windows)\'."rustflags" = "-Clto"', 'build = { rustflags = ["-Clto"] }',
    ]) assert.throws(() => validateCargoConfig(config), /nonempty rustflags/);
    validateCargoConfig('note = """\n[profile.release]\n"""\n# rustflags = ["-Clto"]\n[build]\nrustflags = []');
});

for (const fault of [undefined, "timeout"] as const) {
    test(`reports cleanup failures ${fault ? "alongside the build failure" : "after successful samples"}`, async t => {
        const { output, run } = fixture(t, fault, true);
        await assert.rejects(run, fault ? /empty-target-build failed \(timed out\)/ : /pair-1-cleanup failed/);
        const report = JSON.parse(readFileSync(join(output, "report.json"), "utf8"));
        assert.equal(report.status, "failed");
        assert.deepEqual(report.cleanup_failures, [{ pair: 1, message: "Filesystem error (EBUSY)" }]);
        assert.equal(report.failure.step, fault ? "pair-1-empty-target-build" : "pair-1-cleanup");
        assert.equal(report.failure.log, fault ? "failure.log" : null);
    });
}
