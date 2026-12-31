import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, isAbsolute, join, resolve } from "node:path";

const packageVersion = "22.1.8~++20260613092327+e80beda6e255-1~exp1~20260613092437.81";
const packageBase = "https://apt.llvm.org/jammy/pool/main/l/llvm-toolchain-22";
// These are the amd64 entries from the signed llvm-toolchain-jammy-22 package index.
const packages = [
    ["libllvm22", "4bd592cab11e90e5b8625b5e3a1ceb5936e843c63bf7394f6f6506aa41302164"],
    ["libclang1-22", "00c093f3028f821df6272d74b66bdcd4a8db474d1b4d22769a0ba166d5864e79"],
    ["libclang-common-22-dev", "d3a8cd0089d4756f045aea2f320c35dd372ca88c774e3e90c9645b6a404110f7"],
    ["libclang-cpp22", "819cccae27885e70ecb23c4a42065ce50bba8c62740b6728f637698de76faa3d"],
    ["clang-22", "0153d60799f66344f4b1d13e0de28edaf25aed384453b3ac2e5dd15e06ba70e7"],
] as const;

export function requireUbuntuJammy(platform: string, arch: string, osRelease: string) {
    if (platform !== "linux" || arch !== "x64" || !/^ID=(ubuntu|"ubuntu"|'ubuntu')$/m.test(osRelease)
        || !/^VERSION_ID=(22\.04|"22\.04"|'22\.04')$/m.test(osRelease)) {
        throw Error("LLVM interop setup requires Ubuntu 22.04 x86_64 (including inside WSL2)");
    }
}

function llvmRoot(installation: string) {
    return join(installation, "usr/lib/llvm-22");
}

export function llvmEnvironment(installation: string, env = process.env) {
    const llvm = llvmRoot(installation);
    const cc = join(llvm, "bin/clang");
    const cxx = join(llvm, "bin/clang++");
    const libclang = join(llvm, "lib");
    if (!existsSync(cc) || !existsSync(cxx) || !existsSync(join(libclang, "libclang.so"))) {
        const recovery = existsSync(installation) ? "Move the incomplete directory aside, then run" : "Run";
        throw Error(`LLVM interop tools missing in ${installation}. ${recovery} mise run deps:llvm-interop.`);
    }
    const prepend = (path: string, previous: string | undefined) => previous ? path + delimiter + previous : path;
    const childEnv = { ...env, CC: cc, CXX: cxx, LIBCLANG_PATH: libclang,
        PATH: prepend(join(llvm, "bin"), env.PATH),
        LD_LIBRARY_PATH: prepend(join(installation, "usr/lib/x86_64-linux-gnu"), env.LD_LIBRARY_PATH) };
    const probe = spawnSync(cc, ["-print-resource-dir"], { env: childEnv, encoding: "utf8" });
    if (probe.status !== 0) throw probe.error ?? Error(`Clang resource directory probe failed: ${probe.stderr.trim()}`);
    const resourceDir = probe.stdout.trim();
    const includes = join(resourceDir, "include");
    if (!isAbsolute(resourceDir) || !existsSync(join(includes, "stddef.h"))) {
        throw Error(`Clang resource headers missing in ${includes}`);
    }
    return { ...childEnv, CPATH: prepend(includes, env.CPATH) };
}

export async function installLlvm(installation: string) {
    if (existsSync(installation)) {
        llvmEnvironment(installation);
        return;
    }
    const parent = dirname(installation);
    mkdirSync(parent, { recursive: true });
    const stage = mkdtempSync(join(parent, ".llvm-interop-"));
    const extracted = join(stage, "sys");
    try {
        for (const [name, expected] of packages) {
            const file = `${name}_${packageVersion}_amd64.deb`;
            const response = await fetch(`${packageBase}/${file}`, { signal: AbortSignal.timeout(120_000) });
            if (!response.ok) {
                await response.body?.cancel();
                throw Error(`Downloading ${file} returned HTTP ${response.status}`);
            }
            const bytes = Buffer.from(await response.arrayBuffer());
            if (createHash("sha256").update(bytes).digest("hex") !== expected) {
                throw Error(`SHA-256 mismatch for ${file}`);
            }
            const archive = join(stage, file);
            writeFileSync(archive, bytes);
            const result = spawnSync("dpkg-deb", ["-x", archive, extracted], { stdio: "inherit" });
            if (result.status !== 0) throw result.error ?? Error(`Extracting ${file} failed`);
        }
        const libclang = join(llvmRoot(extracted), "lib/libclang.so");
        if (!existsSync(libclang)) symlinkSync("libclang-22.so.1", libclang);
        llvmEnvironment(extracted);
        try {
            renameSync(extracted, installation);
        } catch (error) {
            const code = (error as NodeJS.ErrnoException).code;
            if (code !== "EEXIST" && code !== "ENOTEMPTY") throw error;
            llvmEnvironment(installation);
        }
    } finally {
        rmSync(stage, { recursive: true, force: true });
    }
}

async function main([action, command, ...args]: string[]) {
    if (!(action === "install" && !command) && !(action === "exec" && command)) {
        throw Error("Use mise run deps:llvm-interop or mise run toolchain:llvm-interop -- COMMAND [ARGS...]");
    }
    const osRelease = process.platform === "linux" && existsSync("/etc/os-release")
        ? readFileSync("/etc/os-release", "utf8") : "";
    requireUbuntuJammy(process.platform, process.arch, osRelease);
    const cache = process.env.XDG_CACHE_HOME;
    const installation = resolve(cache && isAbsolute(cache) ? cache : join(homedir(), ".cache"),
        "zeo-tools", `llvm-interop-jammy-${packageVersion}`);
    if (action === "install") {
        await installLlvm(installation);
        console.log(`LLVM interop tools ready in ${installation}`);
        return 0;
    }
    const result = spawnSync(command, args, { env: llvmEnvironment(installation), stdio: "inherit" });
    if (result.error) throw result.error;
    return result.status ?? 1;
}

if (import.meta.main) {
    try {
        process.exitCode = await main(process.argv.slice(2));
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}
