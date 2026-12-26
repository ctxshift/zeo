import assert from "node:assert/strict";
import { existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { cli, command, digest, newDirectory, relativePath, runCli, sha256 } from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { countOption, exeSuffix, host, repo, textOption, windows } from "../shared/specialty.ts";

const manifest = join(repo, "Cargo.toml");
const oracle = "examples/atomics.zeo";
const build = ["cargo", "build", "--release", "--locked", "--offline", "-p", "zeo", "--bin", "zeo", "--message-format=json"];
const clean = ["cargo", "clean", "-p", "zeo", "--release", "--locked", "--offline"];
const expectedExit = 42;

type Artifact = {
    package_id: string; manifest_path: string; target: { name: string; kind: string[] };
    filenames: string[]; executable: string | null; fresh: boolean; profile: Profile;
};
type Profile = { opt_level: string; debuginfo: number | string | null; debug_assertions: boolean; overflow_checks: boolean; test: boolean };

function releaseProfile(artifact: Artifact, kind: string): Profile {
    const { opt_level, debuginfo, debug_assertions, overflow_checks, test } = artifact.profile ?? {};
    assert(opt_level === "3" && (debuginfo === 0 || debuginfo === null)
        && debug_assertions === false && overflow_checks === false && test === false, `Unexpected Cargo release profile for Zeo ${kind}`);
    return { opt_level, debuginfo, debug_assertions, overflow_checks, test };
}

function nonemptyFile(path: string) {
    const stat = lstatSync(path, { throwIfNoEntry: false });
    return stat?.isFile() && stat.size > 0;
}

function requireBinary(binary: string) {
    assert(nonemptyFile(binary), "Expected a new nonempty regular executable");
}

function cargoArtifacts(stdout: string, binary: string, coldDependencies?: string[]) {
    const messages = stdout.split(/\r?\n/).filter(line => line.startsWith("{")).map(line => {
        try {
            return JSON.parse(line);
        } catch {
            throw new Error("Malformed Cargo JSON output");
        }
    });
    const finished = messages.filter(message => message.reason === "build-finished");
    assert(finished.length === 1 && finished[0].success === true, "Missing Cargo build-success record");
    const artifacts: Artifact[] = messages.filter(message => message.reason === "compiler-artifact");
    const local = artifacts.filter(artifact => relative(manifest, artifact.manifest_path) === "");
    const bins = local.filter(artifact => artifact.target.name === "zeo" && artifact.target.kind.includes("bin"));
    const libs = local.filter(artifact => artifact.target.name === "zeo" && artifact.target.kind.includes("lib"));
    requireBinary(binary);
    assert(bins.length === 1 && bins[0].executable
        && relative(realpathSync(binary), realpathSync(bins[0].executable)) === "", "Cargo did not report the new Zeo executable");
    assert(libs.length === 1, "Cargo did not report the Zeo library artifact");
    assert(libs[0].filenames.some(file => file.endsWith(".rlib") && nonemptyFile(file)), "Missing Zeo library output");
    assert(local.every(artifact => artifact.fresh === false), "Cargo did not rebuild the Zeo package");
    const cargo_profile = { lib: releaseProfile(libs[0], "library"), bin: releaseProfile(bins[0], "binary") };
    const dependencies = artifacts.filter(artifact => !local.includes(artifact));
    const warm = coldDependencies !== undefined;
    assert(dependencies.length > 0 && dependencies.every(artifact => artifact.fresh === warm),
        warm ? "Cargo rebuilt a dependency in the warm sample" : "The empty target reused a dependency");
    const keys = dependencies.map(({ package_id, target, filenames }) =>
        JSON.stringify([package_id, target.name, target.kind, filenames.toSorted()])).sort();
    if (warm) assert(keys.length === coldDependencies.length && keys.every((key, index) => key === coldDependencies[index]),
        "Cargo reported a different set of dependency artifacts in the warm sample");
    return { keys, cargo_profile, rebuilt_zeo_artifacts: local.length, dependency_artifacts: keys.length };
}

const rustOverride = /^(?:RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|CARGO_TARGET_.+_RUSTFLAGS|CARGO_PROFILE_.+|RUSTC_BOOTSTRAP|__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS)$/;
const cargoSetting = /^(?:CARGO_BUILD_.+|CARGO_TARGET_.+|RUSTUP_TOOLCHAIN)$/;
const nativeToolSetting = /^(?:HOST_|TARGET_)?(?:CC|CXX|AR|RANLIB|LD|CFLAGS|CPPFLAGS|CXXFLAGS|LDFLAGS|PKG_CONFIG)(?:_.+)?$/;
const sdkSettings = new Set([
    "PATH", "CROSS_COMPILE", "CL", "_CL_", "LINK", "_LINK_", "INCLUDE", "LIB", "LIBPATH", "LIBRARY_PATH", "CPATH",
    "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "SDKROOT", "DEVELOPER_DIR", "MACOSX_DEPLOYMENT_TARGET", "WINDOWSSDKVERSION", "VCTOOLSVERSION",
]);

function cargoConfigFiles(cwd: string, cargoHome: string, configExists: typeof existsSync) {
    const dirs: string[] = [];
    for (let dir = cwd; ; dir = dirname(dir)) {
        dirs.push(join(dir, ".cargo"));
        if (dir === dirname(dir)) break;
    }
    dirs.push(cargoHome);
    return [...new Set(dirs)].flatMap(dir => {
        const config = [join(dir, "config"), join(dir, "config.toml")].find(configExists);
        return config ? [config] : [];
    });
}

export function validateCargoConfig(contents: string) {
    // Ignore comments and quoted values while retaining the relevant TOML key spellings.
    const syntax = contents.replace(/"""(?:\\[\s\S]|(?!""")[^\\])*"""|'''[\s\S]*?'''|"(?:\\.|[^"\\\r\n])*"|'[^'\r\n]*'|#[^\r\n]*/g, token => {
        if (token.startsWith("#")) return "";
        const quotes = token.startsWith('"""') || token.startsWith("'''") ? 3 : 1;
        let value = token.slice(quotes, -quotes);
        if (token.startsWith('"')) value = value.replace(/\\(?:u([\da-fA-F]{4})|U([\da-fA-F]{8}))/g,
            (escape, short, long) => {
                const code = Number.parseInt(short ?? long, 16);
                return code <= 0x10ffff ? String.fromCodePoint(code) : escape;
            });
        if (quotes === 1 && (value === "profile" || value === "rustflags")) return value;
        return value.length ? '"value"' : '""';
    });
    assert(!/^\s*(?:\[\[?[^\S\r\n]*)?profile[^\S\r\n]*[.=\]]/m.test(syntax), "Cargo config sets a profile override");
    for (const [, value] of syntax.matchAll(/(?:^|[.{,])[^\S\r\n]*rustflags[^\S\r\n]*=[^\S\r\n]*(\[\s*\]|""|.)/gm)) {
        assert(value === '""' || /^\[\s*\]$/.test(value), "Cargo config sets nonempty rustflags");
    }
}

export function configurationFingerprint(environment: NodeJS.ProcessEnv, cwd = repo, caseInsensitive = windows,
    configExists = existsSync) {
    const entries = Object.entries(environment).map(([name, value]) => [caseInsensitive ? name.toUpperCase() : name, value] as const);
    for (const [name, value] of entries) assert(!value || !rustOverride.test(name), `Unset ${name} for the compiler benchmark`);
    const cargoHome = entries.find(([name, value]) => name === "CARGO_HOME" && value)?.[1] ?? join(homedir(), ".cargo");
    const files = cargoConfigFiles(cwd, resolve(cwd, cargoHome), configExists);
    const cargo_config_sha256 = files.map(file => {
        const contents = readFileSync(file);
        validateCargoConfig(contents.toString("utf8"));
        return sha256(contents);
    });
    return {
        cargo_config_sha256,
        // Cargo resolves file-relative settings from the parent of the config directory.
        cargo_config_resolution_sha256: files.map(file => sha256(dirname(dirname(file)))),
        environment_sha256: Object.fromEntries(entries.filter(([name, value]) => value !== undefined
            && (cargoSetting.test(name) || nativeToolSetting.test(name) || sdkSettings.has(name)))
            .sort(([a], [b]) => a.localeCompare(b)).map(([name, value]) => [name, sha256(value!)])),
    };
}

function compilerIdentity(stdout: string, binary: string) {
    const match = /^zeo ([\w.+-]+)\r?\nmanifest parser: ([0-9a-f]+)\r?\nlanguage surface: ([0-9a-f]+)\r?\nexecutable: ([^\r\n]+)\r?\n?$/.exec(stdout);
    assert(match && relative(realpathSync(binary), realpathSync(match[4])) === "", "Unexpected Zeo build identity");
    return { version: match[1], manifest_parser: match[2], language_surface: match[3] };
}

function toolIdentity(stdout: string, name: "cargo" | "rustc") {
    const version = /^release: ([\w.+-]+)$/m.exec(stdout)?.[1];
    const commit = /^commit-hash: ([0-9a-f]+)$/m.exec(stdout)?.[1];
    const target = /^host: ([\w.-]+)$/m.exec(stdout)?.[1];
    assert(version && commit && target, `Incomplete ${name} version information`);
    return { version, commit, target };
}

const logLimit = 8_192;
function excerpt(text: string) {
    return text.length <= logLimit ? text
        : text.slice(0, logLimit / 2) + "\n[output clipped]\n" + text.slice(-logLimit / 2);
}

function failureMessage(error: unknown) {
    return error instanceof Error && "path" in error && "code" in error ? `Filesystem error (${error.code})`
        : error instanceof Error ? excerpt(error.message) : "Benchmark failed";
}

type Options = { output: string; samples: number; jobs: number; timeout: number };
type Sample = {
    pair: number; state: "empty-target" | "dependency-warm"; wall_seconds: number; exit: number | null;
    rebuilt_zeo_artifacts?: number; dependency_artifacts?: number; compiler_sha256?: string;
    cargo_profile?: { lib: Profile; bin: Profile };
    build_info?: ReturnType<typeof compilerIdentity>; atomics_exit?: number;
};

type Dependencies = { environment?: NodeJS.ProcessEnv; remove?: typeof rmSync; configExists?: typeof existsSync };

export async function runRustCompiler({ output, samples, jobs, timeout }: Options, execute = command,
    { environment = process.env, remove = rmSync, configExists = existsSync }: Dependencies = {}) {
    newDirectory(output);
    output = realpathSync(output);
    const outputFromRepo = relativePath(realpathSync(repo), output);
    const sourceScope = ["."];
    if (!isAbsolute(outputFromRepo) && outputFromRepo !== ".." && !outputFromRepo.startsWith("../")) {
        sourceScope.push(`:(exclude,literal)${outputFromRepo}`);
    }
    const buildArgs = [...build, "--jobs", String(jobs)];
    const report = {
        schema: "zeo.rust-compiler-benchmark.v1", status: "running", host: host(),
        pairs_requested: samples, jobs, timeout_seconds: timeout,
        build_argv: [...buildArgs, "--target-dir", "<owned-target>"], clean_argv: [...clean, "--target-dir", "<owned-target>"],
        source: null as { revision: string; manifest_sha256: string; lock_sha256: string; atomics_sha256: string } | null,
        tools: { node: process.version } as Record<string, string | ReturnType<typeof toolIdentity>>,
        configuration: null as ReturnType<typeof configurationFingerprint> | null,
        cleanup_failures: [] as { pair: number; message: string }[],
        samples: [] as Sample[], failure: null as { step: string; message: string; log: string | null } | null,
    };
    const baseEnv = { ...environment };
    let last: { label: string; result?: CommandResult } | undefined;
    const step = async (label: string, args: string[], limit: number, env = baseEnv,
        { expected = 0, record }: { expected?: number; record?: (result: CommandResult) => void } = {}) => {
        last = { label };
        const result = await execute(args, limit, env, undefined, { cwd: repo, recordInterrupt: true });
        last.result = result;
        record?.(result);
        const status = result.interrupted ? "interrupted" : result.timeout ? "timed out"
            : result.launch_error ? "launch failed" : result.exit !== expected ? `exit ${result.exit}, expected ${expected}` : null;
        if (status) throw new Error(status);
        return result;
    };
    const source = async () => {
        const { stdout: status } = await step("git-status", ["git", "status", "--porcelain=v1", "--untracked-files=normal", "--", ...sourceScope], 30);
        assert(!status.trim(), "Use a clean checkout");
        const { stdout } = await step("git-revision", ["git", "rev-parse", "HEAD"], 30);
        const revision = stdout.trim();
        assert(/^[a-f0-9]{40}$/.test(revision), "Missing source revision");
        return {
            revision, manifest_sha256: digest(manifest), lock_sha256: digest(join(repo, "Cargo.lock")),
            atomics_sha256: digest(join(repo, oracle)),
        };
    };
    try {
        last = { label: "cargo-configuration" };
        report.configuration = configurationFingerprint(baseEnv, repo, windows, configExists);
        report.source = await source();
        for (const tool of ["cargo", "rustc"] as const) {
            report.tools[tool] = toolIdentity((await step(tool + "-version", [tool, "-Vv"], 30)).stdout, tool);
        }
        let identity: ReturnType<typeof compilerIdentity> | undefined;
        for (let pair = 1; pair <= samples; pair++) {
            const work = join(output, `pair-${pair}`);
            const target = join(work, "target");
            last = { label: `pair-${pair}-setup` };
            mkdirSync(work);
            const env = {
                ...baseEnv, CARGO_TARGET_DIR: target, CARGO_BUILD_BUILD_DIR: target, CARGO_INCREMENTAL: "0",
                RUSTC: "rustc", RUSTC_WRAPPER: "", RUSTC_WORKSPACE_WRAPPER: "",
            };
            const binary = join(target, "release", "zeo" + exeSuffix);
            let failed = false;
            try {
                mkdirSync(target);
                let coldDependencies: string[] | undefined;
                for (const state of ["empty-target", "dependency-warm"] as const) {
                    const name = `pair-${pair}-${state}`;
                    assert(relative(target, realpathSync(target)) === "", "Cargo target directory escaped the owned path");
                    if (state === "dependency-warm") await step(name + "-clean", [...clean, "--target-dir", target], 120, env);
                    assert(!lstatSync(binary, { throwIfNoEntry: false }), "Stale Zeo executable before build");
                    console.log(`Pair ${pair}/${samples} ${state}`);
                    const sample: Sample = { pair, state, wall_seconds: 0, exit: null };
                    const result = await step(name + "-build", [...buildArgs, "--target-dir", target], timeout, env, {
                        record(result) {
                            sample.wall_seconds = result.seconds;
                            sample.exit = result.exit;
                            report.samples.push(sample);
                        },
                    });
                    const { keys, ...counts } = cargoArtifacts(result.stdout, binary, coldDependencies);
                    coldDependencies ??= keys;
                    Object.assign(sample, counts);
                    sample.compiler_sha256 = digest(binary);
                    const info = await step(name + "-build-info", [binary, "--build-info"], 30, env);
                    sample.build_info = compilerIdentity(info.stdout, binary);
                    identity ??= sample.build_info;
                    assert.deepEqual(sample.build_info, identity, "Zeo build identity changed between samples");
                    const program = join(work, state + "-atomics" + exeSuffix);
                    assert(!lstatSync(program, { throwIfNoEntry: false }), "Stale atomics executable before build");
                    await step(name + "-atomics-build", [binary, "build", oracle, "--profile", "iteration",
                        "--runtime-checks", "on", "--cache-dir", join(work, state + "-cache"), "-o", program], 120, env);
                    requireBinary(program);
                    await step(name + "-atomics-run", [program], 30, env, { expected: expectedExit });
                    sample.atomics_exit = expectedExit;
                }
            } catch (error) {
                failed = true;
                throw error;
            } finally {
                try {
                    const ownedWork = realpathSync(work);
                    assert(relative(work, ownedWork) === "", "Pair directory escaped the benchmark output");
                    remove(ownedWork, { recursive: true, maxRetries: 3, retryDelay: 100 });
                } catch (error) {
                    report.cleanup_failures.push({ pair, message: failureMessage(error) });
                    if (!failed) {
                        last = { label: `pair-${pair}-cleanup` };
                        throw error;
                    }
                }
            }
        }
        assert.deepEqual(await source(), report.source, "Source changed during the benchmark");
        last = { label: "cargo-configuration" };
        assert.deepEqual(configurationFingerprint(baseEnv, repo, windows, configExists), report.configuration,
            "Cargo configuration changed during the benchmark");
        report.status = "passed";
    } catch (error) {
        report.status = "failed";
        const label = last?.label ?? "setup";
        const log = last?.result ? "failure.log" : null;
        if (log && last?.result) {
            writeFileSync(join(output, log), `${label}\nstdout\n${excerpt(last.result.stdout)}\nstderr\n${excerpt(last.result.stderr)}\n`);
        }
        report.failure = { step: label, message: failureMessage(error), log };
        throw new Error(`${label} failed (${report.failure.message}). See report.json in the output directory`);
    } finally {
        save(join(output, "report.json"), report);
    }
    return report;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/self-host/rust_compiler.ts --output NEW_DIR [--samples 3] [--jobs 1] [--timeout 1800]", {
        output: textOption, samples: countOption(3), jobs: countOption(1), timeout: countOption(1800, 1, 86_400),
    });
    if (!args) return 0;
    await runRustCompiler({ output: resolve(args.required("output")), samples: Number(args.required("samples")),
        jobs: Number(args.required("jobs")), timeout: Number(args.required("timeout")) });
    return 0;
});
