import { join } from "node:path";
import { wasi } from "./cli/wasi.ts";
import { configureNativeTools, root, suffix } from "./cli/runtime.ts";
import { clean } from "./cli/build.ts";
import { environment, toolchain, tsan } from "./cli/toolchain.ts";
import { manageSkills } from "./cli/skills.ts";

// Load only the requested workflow. Bootstrap bundles and ordinary builds don't
// need the site renderer or its dependencies installed.
const commands = new Map([
    ["compiler build-identity", "./cli/build_identity.ts"],
    ...["compiler-driver", "compiler-prerequisites", "compiler-prerequisite-workload", "differential", "hosted-init", "native-cross", "wasi-http-init"]
        .map(name => ["verify " + name, "./verify/" + name + ".ts"] as const),
    ["bootstrap host-io", "./bootstrap/bootstrap-host-io.ts"],
    ["bootstrap snapshot", "./bootstrap/bootstrap-snapshot.ts"],
    ["bootstrap qualify", "./bootstrap/qualify-bootstrap-snapshot.ts"],
    ["bootstrap package", "./bootstrap/package-bootstrap-release.ts"],
    ["release package", "./bootstrap/package-self-hosted-release.ts"],
    ["release archive", "./bootstrap/release_archive.ts"],
    ...["check-cutover", "qualify-fixed-point", "rehearse-rollback"]
        .map(name => ["release " + name, "./release/" + name + ".ts"] as const),
    ["bench history", "./benchmarks/benchmark_history.ts"],
    ["examples vendor", "./examples/fetch_vendor.ts"],
]);

const help = [
    "Usage: mise run dev -- COMMAND [OPTIONS]",
    "  toolchain COMMAND [ARGS...]",
    "  env",
    "  lean setup|doctor|bin|exec|verify",
    "  release version",
    "  verify wasm-clang|wasi-explicit",
    "  test catalog|history|scripts|linux|tsan",
    "  test test --compiler PATH [--case NAME ...] | --list",
    "  test test:rust [CARGO_ARGS...]",
    "  test precommit self-hosted --compiler PATH | rust | editor",
    "  skills sync|check [--dest PATH]",
    "  site build --lsp PATH",
    "  bench run|acceptance|build-equivalence|optimizer|self-build [OPTIONS]",
    "  examples verify [--loose|--packages]",
    "  examples run FILE [--profile debug|iteration|shipping]",
    "  examples package ACTION [--target NAME]",
    "  build clean [--dry-run]",
    ...Array.from(commands.keys(), name => "  " + name +
        (name === "compiler build-identity" ? " [--check] [--source-root PATH]" : "")),
].join("\n");

async function main([group, command, ...args]: string[]) {
    if (!group || group === "--help" || group === "-h") return console.log(help);
    if (group === "toolchain") return toolchain(command ? [command, ...args] : []);
    if (group === "env" && !command) return environment();
    if (group === "lean") return (await import("./cli/lean.ts")).main(command, args);
    if (group === "test" && command === "tsan" && !args.length) return tsan();
    if (group === "test" && command) {
        const { testCommand } = await import("./cli/test-runner.ts");
        return testCommand({ scripts: "test:scripts", linux: "test:linux" }[command] ?? command, args);
    }
    if (group === "skills" && (command === "sync" || command === "check")) return manageSkills(command, args);
    if (group === "build" && command === "clean" &&
        (!args.length || (args.length === 1 && args[0] === "--dry-run"))) return clean(args.length === 1);
    if (group === "site" && command === "build") {
        if (args.length !== 2 || args[0] !== "--lsp" || !args[1]) {
            throw Error("Usage: site build --lsp PATH_TO_SELF_HOSTED_ZEO_LSP");
        }
        return (await import("./site/build.ts")).build(args[1]);
    }
    if (group === "verify" && !args.length && ["wasm-clang", "wasi-explicit"].includes(command)) return wasi(command);
    if (group === "release" && command === "version" && !args.length) {
        const { readPackageVersion } = await import("./bootstrap/release_archive.ts");
        return console.log(readPackageVersion(join(root, "Cargo.toml")));
    }
    const module = commands.get(group + " " + command);
    if (module) {
        const { main } = await import(module);
        if (group === "examples") return main(args, process.cwd());
        const native = (group === "verify" && command !== "differential") ||
            (group === "bootstrap" && command === "host-io" && args[0] === "stage") ||
            (group === "bootstrap" && command === "qualify" && args[0] === "replay") ||
            (group === "release" && ["qualify-fixed-point", "rehearse-rollback"].includes(command)) ||
            (group === "release" && command === "archive" && args[0] === "verify");
        if (native && !args.includes("--help")) configureNativeTools();
        return main(args);
    }
    if (group === "bench" && command === "self-build") {
        if (!args.includes("--help") && !args.includes("-h")) configureNativeTools();
        const { runHarness } = await import("./benchmarks/run_benchmark.ts");
        return runHarness(join(root, "benchmarks/src/self-host/self_build.ts"), args, root);
    }
    if (group === "bench" && ["run", "acceptance", "build-equivalence", "optimizer"].includes(command)) {
        configureNativeTools();
        const compiler = (process.env.CARGO_TARGET_DIR || "target") + "/release/zeo" + suffix;
        const { main: benchmark, runHarness } = await import("./benchmarks/run_benchmark.ts");
        if (command === "optimizer") return runHarness(join(root, "benchmarks/src/interop/optimizer_quality.ts"), ["--compiler", compiler, ...args], root);
        if (command === "build-equivalence") return runHarness(join(root, "benchmarks/src/build/build_equivalence.ts"), ["run", "--compiler", compiler, ...args], root);
        return benchmark([
            ...(command === "acceptance" ? ["--acceptance"] : []), "--compiler", compiler, ...args]);
    }
    if (group === "examples") {
        if (command === "verify") return (await import("./cli/test-runner.ts")).runSuite("examples:verify", args);
        const { packageCommand, runFile } = await import("./cli/examples.ts");
        if (command === "package" && args.length) return packageCommand(args);
        if (command === "run" && (args.length === 1 || (args.length === 3 && args[1] === "--profile"))) {
            return runFile(args[0], args[2] ?? "debug");
        }
    }
    throw Error(help);
}

try {
    const status = await main(process.argv.slice(2));
    if (typeof status === "number") process.exitCode = status;
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
