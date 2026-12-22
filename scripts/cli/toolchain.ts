import { spawnSync } from "node:child_process";
import { delimiter } from "node:path";
import { configureNativeTools, root, run, windows } from "./runtime.ts";

function execute(command: string, args: string[]) {
    if (!command) throw Error("Expected a command");
    const result = spawnSync(command, args, {stdio: "inherit"});
    if (result.error) throw result.error;
    return result.status ?? 1;
}

export function toolchain(args: string[]) {
    configureNativeTools();
    return execute(args[0], args.slice(1));
}

export function environment() {
    if (!windows) return console.log("{}");
    configureNativeTools();
    const paths = process.env.PATH!.split(delimiter);
    const variables = ["INCLUDE", "LIB", "LIBPATH", "VSCMD_ARG_TGT_ARCH"];
    const values = Object.fromEntries(variables.map(key => [key, process.env[key]]));
    console.log(JSON.stringify({...values, PATH: paths, Path: paths}));
}

export function linux(args: string[]) {
    if (!windows) return execute("cargo", ["test", "--locked", ...args]);
    // Resolve Linux home and cache paths inside WSL. Forward the argument vector unchanged.
    return execute("wsl.exe", ["--distribution", process.env.ZEO_WSL_DISTRO || "Ubuntu",
        "--cd", root, "--exec", "sh", "-eu", "-c",
        'export PATH="$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin"; ' +
        'export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/zeo/wsl-targets$(pwd -P)}"; ' +
        'exec cargo test --locked "$@"', "zeo-test", ...args]);
}

export function tsan() {
    if (process.platform !== "linux" || process.arch !== "x64") {
        console.error("C++ importer TSan tests require Linux x64");
        return 2;
    }
    process.env.LIBCLANG_PATH ||= "/usr/lib/llvm-14/lib";
    process.env.CARGO_TARGET_DIR ||= "/tmp/zeo-tsan-target";
    process.env.RUSTFLAGS = [process.env.RUSTFLAGS, "-Zsanitizer=thread"].filter(Boolean).join(" ");
    for (const test of [
        ["--lib", "concurrent_cpp_imports_keep_declarations_consistent"],
        ["--lib", "concurrent_cached_cpp_imports_rebuild_after_header_edit"],
        ["--test", "interop", "reuses_package_cpp_objects_without_libclang"],
    ]) run("cargo", ["+nightly", "test", "-Zbuild-std", "--locked", "--target", "x86_64-unknown-linux-gnu", ...test, "--", "--nocapture"]);
}
