import { spawnSync } from "node:child_process";
import { globSync } from "node:fs";
import { availableParallelism } from "node:os";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { configureNativeTools, root, suffix, windows } from "./runtime.ts";
import { getSuite, printCatalog } from "./test-catalog.ts";
import {
    acceptBaseline, fingerprint, groupKey, printHistory, recordSample, reportHistory, slowdownPercent,
    type Group,
} from "./test-history.ts";
import { classifyResult, execute, safeLabel, type PhaseStatus, type Result } from "./test-process.ts";
import { wslCommand } from "./toolchain.ts";

type Execution = () => Promise<Result> | Result;
type Prepare = () => Promise<Execution | undefined> | Execution | undefined;

function option(args: string[], ...names: string[]) {
    for (let index = args.length - 1; index >= 0; index--) {
        const [name, ...value] = args[index].split("=");
        if (names.includes(name)) return value.length ? value.join("=") : args[index + 1];
        if (names.includes("-j") && /^-j\d+$/.test(name)) return name.slice(2);
    }
}

const cargoSuites = new Set(["test:rust", "test:linux", "test:verify", "test:verify-lean"]);

function selectsSelfHostedLean(suite: string, args: string[]) {
    if (suite === "test:verify-lean") {
        return (args.length === 1 && ["--help", "-h"].includes(args[0])) ||
            args.some(arg => /^--(?:case|zeo)(?:=|$)/.test(arg) || arg === "--list");
    }
    return suite === "verify:lean" && args.some(arg => /^--case(?:=|$)/.test(arg) || arg === "--self-hosted-models");
}

export function describeRun(suite: string, args: string[], env = process.env, platform = process.platform): Group {
    const selfHostedLean = selectsSelfHostedLean(suite, args);
    const selfHosted = selfHostedLean || suite === "test" || (suite === "precommit" && args[0] === "self-hosted");
    const separator = args.indexOf("--");
    const cargoArgs = suite === "test:verify-lean" ? [] : separator === -1 ? args : args.slice(0, separator);
    const testArgs = suite === "test:verify-lean" ? args : separator === -1 ? [] : args.slice(separator + 1);
    const cargo = cargoSuites.has(suite) && !selfHostedLean;
    const profile = selfHosted ? "iteration" : cargo ? option(cargoArgs, "--profile") ?? (cargoArgs.includes("--release") || cargoArgs.includes("-r") ?
        "release" : "test") : ["test:hosted-quickstart", "examples:verify"].includes(suite) ? "release compiler" :
        (["clippy", "verify:lean"].includes(suite) || (suite === "precommit" && args[0] === "rust")) ? "mixed" : "default";
    const cache = env.ZEO_TEST_CACHE_STATE ?? "unknown";
    if (!["cold", "warm", "unknown"].includes(cache)) throw Error("ZEO_TEST_CACHE_STATE must be cold, warm, or unknown");
    return {
        suite, selection: args.map((arg, index) =>
            ((selfHosted && (args[index - 1] === "--compiler" || arg.startsWith("--compiler="))) ||
                (["test:verify-lean", "verify:lean"].includes(suite) && (args[index - 1] === "--zeo" || arg.startsWith("--zeo=")))) ?
                `#${fingerprint(arg)}` : safeLabel(arg)),
        profile: safeLabel(profile), cache,
        ...(env.NODE_OPTIONS ? { nodeOptions: fingerprint(env.NODE_OPTIONS) } : {}),
        platform: suite === "test:linux" && platform === "win32" ? "linux-wsl2" :
            platform === "linux" && (env.WSL_DISTRO_NAME || env.WSL_INTEROP) ? "linux-wsl2" : platform,
        arch: process.arch, toolchain: "unknown",
        concurrency: {
            cpu: String(availableParallelism()),
            build: safeLabel((cargo && option(cargoArgs, "--jobs", "-j")) || (!selfHosted && env.CARGO_BUILD_JOBS) || "default"),
            tests: safeLabel((cargo && option(testArgs, "--test-threads")) || (!selfHosted && env.RUST_TEST_THREADS) ||
                (selfHostedLean ? "1" : suite === "test:verify-lean" ? "4" : "default")),
            task: safeLabel(env.ZEO_TEST_CONCURRENCY ?? env.MISE_JOBS ?? "default"),
        },
    };
}

function isCargoInspection(id: string, args: string[]) {
    if (!cargoSuites.has(id)) return false;
    const separator = args.indexOf("--");
    const cargoArgs = id === "test:verify-lean" ? [] : separator === -1 ? args : args.slice(0, separator);
    const testArgs = id === "test:verify-lean" ? args : separator === -1 ? [] : args.slice(separator + 1);
    return cargoArgs.some(arg => ["--no-run", "--help", "-h", "--version", "-V"].includes(arg)) ||
        testArgs.some(arg => ["--list", "--help", "-h", "--bench"].includes(arg));
}

function toolVersion(command: string) {
    const result = spawnSync(command, ["--version"], { cwd: root, encoding: "utf8", timeout: 5000 });
    return result.status === 0 ? result.stdout.trim() : "";
}

function identifyToolchain(suite: string, selfHosted?: { digest: string; native: boolean }) {
    const env = process.env;
    const isCargo = !selfHosted && (cargoSuites.has(suite) || ["test:hosted-quickstart", "examples:verify", "verify:lean",
        "fmt:check", "clippy"].includes(suite));
    const rust = isCargo ? toolVersion("rustc") : "";
    const rustVersion = /(?:^|\n)rustc (\S+)/.exec(rust)?.[1] ?? "unknown";
    const native = (isCargo || selfHosted?.native) ? (windows ?
        [env.VCToolsVersion, env.WindowsSDKVersion] : [toolVersion(env.CC || "cc"), toolVersion(env.CXX || "c++")]) : [];
    const settings = (selfHosted ? ["AR", "CC", "CFLAGS", "CXX", "CXXFLAGS", "ZEO_TEST_TOOLCHAIN"] :
        ["AR", "CARGO_ENCODED_RUSTFLAGS", "CARGO_TARGET_DIR", "CC", "CFLAGS", "CXX", "CXXFLAGS",
            "LIBCLANG_PATH", "RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER", "ZEO_BIN", "ZEO_LEAN_BIN", "ZEO_TEST_TOOLCHAIN"])
        .map(name => env[name] ?? "");
    if (selfHosted) return `node ${process.version}, self-hosted Zeo ${selfHosted.digest}; ${fingerprint(JSON.stringify([...native, ...settings]))}`;
    return `node ${process.version}${isCargo ? `, rustc ${safeLabel(rustVersion)}` : ""}; ${fingerprint(JSON.stringify([rust, ...native, ...settings]))}`;
}

class SetupFailure extends Error {
    readonly exitCode: number;

    constructor(exitCode: number) {
        super(`Test setup exited with status ${exitCode}`);
        this.exitCode = exitCode;
    }
}

async function compilerFor(suite: string) {
    if (suite === "examples:verify" && process.env.ZEO_BIN) return resolve(process.env.ZEO_BIN);
    const result = await execute("cargo", ["build", "--release", "--locked",
        ...(suite === "examples:verify" ? ["--bin", "zeo"] : [])]);
    if (result.exitCode) throw new SetupFailure(result.exitCode);
    return resolve(root, process.env.CARGO_TARGET_DIR || "target", "release/zeo" + suffix);
}

export function applyWslProbe(group: Group, args: string[], output: string, env = process.env) {
    const [machine, cpus, jobs, threads, ...toolchain] = output.replaceAll("\0", "").split(/\r?\n/);
    group.arch = { aarch64: "arm64", x86_64: "x64", armv7l: "arm", i686: "ia32" }[machine] ?? safeLabel(machine || "unknown");
    group.concurrency.cpu = /^\d+$/.test(cpus) ? cpus : "unknown";
    // Windows values for Cargo jobs or test threads may not be exported into WSL.
    const guest = describeRun(group.suite, args, { CARGO_BUILD_JOBS: jobs, RUST_TEST_THREADS: threads });
    group.concurrency.build = guest.concurrency.build;
    group.concurrency.tests = guest.concurrency.tests;
    const override = env.ZEO_TEST_TOOLCHAIN ? [{ override: env.ZEO_TEST_TOOLCHAIN }] : [];
    group.toolchain = `wsl ${fingerprint(JSON.stringify([env.ZEO_WSL_DISTRO || "Ubuntu", ...toolchain, ...override]))}`;
}

function prepareWsl(args: string[], group: Group): Execution {
    group.arch = "unknown";
    group.concurrency.cpu = "unknown";
    const probe = spawnSync("wsl.exe", wslCommand(
        'uname -m; getconf _NPROCESSORS_ONLN || printf "unknown\\n"; ' +
        'printf "%s\\n" "${CARGO_BUILD_JOBS:-}" "${RUST_TEST_THREADS:-}"; ' +
        'rustc --version || :; cargo --version || :; "${CC:-cc}" --version || :; "${CXX:-c++}" --version || :; ' +
        'printf "%s\\n" "${CC:-}" "${CXX:-}" "${AR:-}" "${RUSTFLAGS:-}" "${LIBCLANG_PATH:-}"'
    ), { cwd: root, encoding: "utf8" });
    if (probe.error) throw probe.error;
    if (probe.status !== 0) {
        if (probe.stderr) process.stderr.write(probe.stderr);
        throw new SetupFailure(probe.status ?? 1);
    }
    applyWslProbe(group, args, probe.stdout);
    return () => execute("wsl.exe", wslCommand('exec cargo test --locked "$@"', args), { format: "cargo" });
}

async function prepare(id: string, args: string[], group: Group): Promise<Execution | undefined> {
    if (id === "test" || (id === "precommit" && args[0] === "self-hosted")) {
        const { prepareSelfHostedTests } = await import("./self-hosted-tests.ts");
        return prepareSelfHostedTests(id === "test" ? args : args.slice(1), (digest, native) => {
            group.toolchain = identifyToolchain(id, { digest, native });
        });
    }
    if (id === "precommit") {
        const usage = "Usage: mise run precommit -- self-hosted --compiler PATH | rust | editor";
        if (args.length === 1 && ["--help", "-h"].includes(args[0])) {
            console.log(usage);
            return;
        }
        if (args.length !== 1 || !["rust", "editor"].includes(args[0])) throw Error(usage);
        const rust = args[0] === "rust";
        group.toolchain = identifyToolchain(rust ? "clippy" : "editor:check");
        const env = { ...process.env, ZEO_TEST_CONCURRENCY: "precommit:" +
            (process.env.ZEO_TEST_CONCURRENCY ?? process.env.MISE_JOBS ?? "default") };
        const tasks = rust ? ["fmt:check", ":::", "clippy"] : ["editor:check"];
        return () => execute("mise", ["run", ...tasks], { env });
    }
    if (id === "verify:lean" || selectsSelfHostedLean(id, args)) {
        const lean = await import("./lean.ts");
        const identify = (digest: string, version: string, native: boolean) => {
            group.toolchain = identifyToolchain(id, { digest, native }) + `; Lean ${version}`;
        };
        const run = id === "test:verify-lean" ? lean.prepareLeanCliTests(args, identify) : lean.prepareLeanVerify(args, identify);
        if (!run) return;
        if (!selectsSelfHostedLean(id, args)) {
            group.toolchain = identifyToolchain(id) + `; Lean ${lean.readLeanPin().version}`;
        }
        return async () => {
            const { counts, timings } = await run();
            return { exitCode: Number(counts.failed > 0), counts, slowTests: timings.sort((a, b) => b.seconds - a.seconds) };
        };
    }
    if (id === "test:linux" && windows) return prepareWsl(args, group);
    if (["test:rust", "test:verify", "examples:verify", "test:hosted-quickstart"].includes(id)) configureNativeTools();
    let env = process.env;
    if (id === "test:verify-lean") {
        const lean = await import("./lean.ts");
        env = lean.leanTestEnv();
        group.concurrency.tests = describeRun(id, args, env).concurrency.tests;
        group.toolchain = identifyToolchain(id) + `; Lean ${lean.readLeanPin().version}`;
    } else {
        group.toolchain = identifyToolchain(id);
    }
    if (cargoSuites.has(id)) {
        const selection = id === "test:verify" ? ["--test", "verify_cli"] :
            id === "test:verify-lean" ? ["--test", "verify_cli", "--", "--ignored"] : [];
        return () => execute("cargo", ["test", "--locked", ...selection, ...args], { env, format: "cargo" });
    }
    if (id === "fmt:check") return () => execute("cargo", ["fmt", "--all", "--", "--check", ...args]);
    if (id === "clippy") return () => execute("cargo", ["clippy", "--locked", "--workspace", "--all-targets",
        "--all-features", "--", "-D", "warnings", ...args]);
    if (id === "editor:check") {
        const cwd = join(root, "editors/vscode");
        return () => windows ? execute(process.execPath,
            [join(dirname(process.execPath), "node_modules/npm/bin/npm-cli.js"), "test", ...args], { cwd, format: "node" }) :
            execute("npm", ["test", ...args], { cwd, format: "node" });
    }
    const benchmarkCases = {
        "test:bench:self-build": "benchmarks/tests/harness/adapters/self_build.test.ts",
        "test:bench:build-trace": "benchmarks/tests/harness/test_build_trace.ts",
    };
    const benchmarkCase = benchmarkCases[id as keyof typeof benchmarkCases];
    if (benchmarkCase) {
        return () => execute(process.execPath, ["--test", "--test-reporter=tap", ...args, benchmarkCase], { format: "node" });
    }
    if (id === "test:scripts" || id === "test:bench") {
        const harness = "benchmarks/tests/harness";
        const directories = id === "test:bench" ? [harness + "/**"] : ["scripts/*", harness + "/adapters"];
        const tests = globSync(directories.flatMap(dir => [dir + "/test_*.ts", dir + "/*.test.ts"]), {
            cwd: root, exclude: ["scripts/site/**"],
        }).sort();
        if (!tests.length) throw Error(`No repository command tests found for ${id}`);
        return () => execute(process.execPath, ["--test", "--test-reporter=tap", ...args, ...tests], { format: "node" });
    }
    if (id === "test:hosted-quickstart") {
        const zeo = await compilerFor(id);
        return () => execute(process.execPath, ["scripts/dev.ts", "verify", "hosted-init", "--zeo", zeo, ...args], { format: "zeo" });
    }
    if (id === "examples:verify") {
        if (args.length && (args.length !== 1 || !["--loose", "--packages"].includes(args[0]))) {
            throw Error("Expected examples:verify [--loose|--packages]");
        }
        const { verify } = await import("./examples.ts");
        const zeo = await compilerFor(id);
        return async () => {
            const counts = await verify(zeo, args[0]);
            return { exitCode: Number(counts.failed > 0), counts };
        };
    }
    throw Error(`No runner for ${id}`);
}

export async function timeSuite(group: Group, prepare: Prepare, {
    directory, inspection = false, percent = slowdownPercent(),
}: { directory?: string; inspection?: boolean; percent?: number } = {}) {
    const started = performance.now();
    let executionStart: number | undefined;
    let result: Result;
    let status: PhaseStatus;
    try {
        const run = await prepare();
        if (run) executionStart = performance.now();
        result = run ? await run() : { exitCode: 0 };
        status = classifyResult(result, inspection || !run);
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        result = { exitCode: error instanceof SetupFailure ? error.exitCode : 1 };
        status = classifyResult(result);
    }
    const ended = performance.now();
    const setupSeconds = ((executionStart ?? ended) - started) / 1000;
    const executionSeconds = executionStart === undefined ? null : (ended - executionStart) / 1000;
    if (status.status === "empty") console.error(`${group.suite}: no tests executed`);
    try {
        recordSample({ group, setupSeconds, executionSeconds, ...status, counts: result.counts ?? null,
            slowTests: result.slowTests ?? [], slowdownPercent: percent }, directory);
        const current = reportHistory(percent, group.suite, directory)
            .find(report => groupKey(report.group) === groupKey(group));
        if (current?.latestSlowdown) {
            console.error(`${group.suite}: ${current.slowdownCount} runs exceeded baseline p95 plus their slowdown threshold. See test:history ${group.suite}.`);
        }
    } catch (error) {
        console.error(`${group.suite}: could not record or read test timing history: ${error.message}`);
    }
    return status.exitCode;
}

export function runSuite(id: string, args: string[]) {
    if (!getSuite(id).recorded) throw Error(`Use the command shown in test:catalog for ${id}`);
    const group = describeRun(id, args);
    return timeSuite(group, () => prepare(id, args, group), { inspection: isCargoInspection(id, args) ||
        (!cargoSuites.has(id) && id !== "test" && id !== "precommit" && args.some(arg => arg === "--help" || arg === "-h")) });
}

export function testCommand(command: string, args: string[]) {
    if (command !== "catalog" && command !== "history") return runSuite(command, args);
    const { values, positionals } = parseArgs({ args, allowPositionals: true, options: {
        json: { type: "boolean" }, help: { type: "boolean", short: "h" },
        ...(command === "history" ? { accept: { type: "string" } } as const : {}),
    } });
    if (values.help) {
        return console.log(command === "catalog" ? "Usage: mise run test:catalog -- [--json] [SUITE ...]" :
            "Usage: mise run test:history -- [--json] [SUITE] | --accept SAMPLE_ID");
    }
    if (command === "catalog") return printCatalog(positionals, !!values.json);
    if (values.accept !== undefined) {
        if (values.json || positionals.length) throw Error("Use --accept SAMPLE_ID by itself");
        acceptBaseline(values.accept);
        return console.log(`Accepted timing baseline through ${values.accept}`);
    }
    if (positionals.length > 1) throw Error("Select at most one suite for test:history");
    if (positionals[0]) getSuite(positionals[0]);
    return printHistory(positionals[0], !!values.json);
}
