import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

export const root = resolve(import.meta.dirname, "../..");
export const windows = process.platform === "win32";
export const suffix = windows ? ".exe" : "";
export const output = join(root, "build/examples");

export function run(command: string, args: string[], cwd = root, expected = 0) {
    const result = spawnSync(command, args, { cwd, stdio: "inherit" });
    if (result.error) throw result.error;
    if (result.status !== expected) {
        throw Error([command, ...args].join(" ") + " expected " + expected + " got " + (result.signal ?? result.status));
    }
}

export function compiler(): string {
    if (process.env.ZEO_BIN) return resolve(process.env.ZEO_BIN);
    run("cargo", ["build", "--release", "--locked", "--bin", "zeo"]);
    return resolve(root, process.env.CARGO_TARGET_DIR || "target", "release/zeo" + suffix);
}

export function configureLibclang() {
    if (!windows) return;
    const llvm = join(process.env.ProgramFiles!, "LLVM/bin");
    if ((!process.env.LIBCLANG_PATH || process.env.LIBCLANG_PATH.toLowerCase().includes("esp-clang"))
        && existsSync(join(llvm, "libclang.dll"))) process.env.LIBCLANG_PATH = llvm;
}

export function configureNativeTools() {
    if (!windows) return;
    configureLibclang();
    const setup = spawnSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command",
        ". ./scripts/setup-msvc.ps1; if (!$?) { exit 1 }; [Console]::OutputEncoding = [Text.Encoding]::UTF8; [Environment]::GetEnvironmentVariables() | ConvertTo-Json -Compress"],
        {cwd: root, encoding: "utf8"});
    if (setup.status !== 0) throw setup.error ?? Error(setup.stderr);
    Object.assign(process.env, JSON.parse(setup.stdout));
}
