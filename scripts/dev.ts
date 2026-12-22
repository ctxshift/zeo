import { configureNativeTools, run, suffix } from "./cli/runtime.ts";
import { clean } from "./cli/build.ts";
import { packageCommand, runFile, verify } from "./cli/examples.ts";

const help = [
    "mise run dev -- site build",
    "mise run dev -- bench run|acceptance|history [OPTIONS]",
    "mise run dev -- examples verify [--loose|--packages]",
    "mise run dev -- examples run FILE [--profile debug|iteration|shipping]",
    "mise run dev -- build clean [--dry-run]",
    "node ../../scripts/dev.ts examples package ACTION [--target NAME]",
].join("\n");

function main([group, command, ...args]: string[]) {
    if (!group || group === "--help") return console.log(help);
    if (group === "build" && command === "clean" &&
        (!args.length || (args.length === 1 && args[0] === "--dry-run"))) return clean(args.length === 1);
    if (group === "site" && command === "build" && !args.length) {
        return run("uv", ["run", "scripts/site/build-site-reference.py"]);
    }
    if (group === "bench") {
        if (command === "history") return run("python", ["scripts/benchmarks/benchmark_history.py", ...args]);
        if (command === "run" || command === "acceptance") {
            configureNativeTools();
            run("python", ["scripts/benchmarks/run_benchmark.py", ...(command === "acceptance" ? ["--acceptance"] : []),
                "--compiler", "target/release/zeo" + suffix, ...args]);
            return;
        }
    }
    if (group === "examples") {
        if (command === "verify" && (!args.length || (args.length === 1 && ["--loose", "--packages"].includes(args[0])))) return verify(args[0]);
        if (command === "package" && args.length) return packageCommand(args);
        if (command === "run" && (args.length === 1 || (args.length === 3 && args[1] === "--profile"))) {
            return runFile(args[0], args[2] ?? "debug");
        }
    }
    throw Error(help);
}

try {
    main(process.argv.slice(2));
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}
