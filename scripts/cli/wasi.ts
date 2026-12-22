import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { run, suffix } from "./runtime.ts";

export function wasi(command: string) {
    const managed = process.env.ZEO_WASM_TOOLCHAIN_DIR;
    if (!managed) throw Error("Set ZEO_WASM_TOOLCHAIN_DIR to the managed installation");
    const receipt = JSON.parse(readFileSync(join(managed, "selection.json"), "utf8"));
    if (command === "wasm-clang") {
        if (!receipt.sdk?.path || /[\r\n]/.test(receipt.sdk.path)) throw Error("Invalid SDK path");
        return console.log("WASM_CLANG=" + receipt.sdk.path);
    }
    const zeo = "target/debug/zeo" + suffix;
    process.env.ZEO_WASM_TOOLCHAIN_DIR = join(dirname(managed), "zeo-wasi-explicit");
    run(zeo, ["setup", "wasm", "--sdk-dir", dirname(dirname(receipt.sdk.path)),
        "--runtime", receipt.runtime.path, "--validator", receipt.validator.path, "--bindgen", receipt.bindgen.path]);
    run(zeo, ["doctor", "wasm"]);
    run("cargo", ["test", "--locked", "--test", "integration", "wasi_cli::wasi_031_command_builds_with_patched_startup"]);
}
