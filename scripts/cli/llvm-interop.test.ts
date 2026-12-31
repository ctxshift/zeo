import { strict as assert } from "node:assert";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test, type TestContext } from "node:test";
import { installLlvm, llvmEnvironment, requireUbuntuJammy } from "./llvm-interop.ts";

function scratch(t: TestContext) {
    const dir = mkdtempSync(join(tmpdir(), "zeo llvm interop-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    return dir;
}

test("LLVM setup accepts Ubuntu Jammy x86_64 and rejects other hosts", () => {
    const jammy = 'ID=ubuntu\nVERSION_ID="22.04"\n';
    requireUbuntuJammy("linux", "x64", jammy);
    for (const [platform, arch, release] of [
        ["win32", "x64", jammy],
        ["linux", "arm64", jammy],
        ["linux", "x64", jammy.replace("22.04", "24.04")],
        ["linux", "x64", jammy.replace("ID=ubuntu", "ID=debian\nID_LIKE=ubuntu")],
    ]) {
        assert.throws(() => requireUbuntuJammy(platform, arch, release), /requires Ubuntu 22\.04 x86_64/);
    }
});

test("LLVM setup rejects a corrupt download and discards its staging directory", async t => {
    const cache = scratch(t);
    const install = join(cache, "install");
    const download = t.mock.method(globalThis, "fetch", async () => new Response("corrupt package"));
    await assert.rejects(installLlvm(install), /SHA-256 mismatch for libllvm22_/);
    assert.deepEqual(readdirSync(cache), []);
    assert.equal(download.mock.callCount(), 1);
    assert.match(String(download.mock.calls[0].arguments[0]),
        /^https:\/\/apt\.llvm\.org\/jammy\/pool\/main\/l\/llvm-toolchain-22\/libllvm22_22\.1\.8~.*_amd64\.deb$/);
});

test("LLVM command reports missing setup without creating a cache", t => {
    const install = join(scratch(t), "missing");
    assert.throws(() => llvmEnvironment(install), /mise run deps:llvm-interop/);
    assert.equal(existsSync(install), false);
    mkdirSync(install);
    assert.throws(() => llvmEnvironment(install), /Move the incomplete directory aside/);
});

test("LLVM command derives matching paths and preserves the caller environment", { skip: process.platform === "win32" }, async t => {
    const install = scratch(t);
    const llvm = join(install, "usr/lib/llvm-22");
    const bin = join(llvm, "bin");
    const lib = join(llvm, "lib");
    const includes = join(llvm, "probe result/include");
    for (const dir of [bin, lib, includes]) mkdirSync(dir, { recursive: true });
    writeFileSync(join(bin, "clang"), '#!/bin/sh\n[ "$1" = "-print-resource-dir" ] || exit 1\nprintf "%s\\n" "${0%/bin/clang}/probe result"\n', { mode: 0o755 });
    writeFileSync(join(bin, "clang++"), "");
    writeFileSync(join(lib, "libclang.so"), "");
    writeFileSync(join(includes, "stddef.h"), "");

    const original = { CC: "cc", CXX: "c++", LIBCLANG_PATH: "/old/libclang", LD_LIBRARY_PATH: "/old/lib", CPATH: "/old/include" };
    const env = { ...original, PATH: "/usr/bin" };
    assert.deepEqual(llvmEnvironment(install, env), {
        CC: join(bin, "clang"), CXX: join(bin, "clang++"), LIBCLANG_PATH: lib,
        PATH: [bin, "/usr/bin"].join(delimiter),
        LD_LIBRARY_PATH: [join(install, "usr/lib/x86_64-linux-gnu"), original.LD_LIBRARY_PATH].join(delimiter),
        CPATH: [includes, original.CPATH].join(delimiter),
    });
    assert.deepEqual(env, { ...original, PATH: "/usr/bin" });

    const download = t.mock.method(globalThis, "fetch", async () => { throw Error("unexpected download"); });
    await installLlvm(install);
    assert.equal(download.mock.callCount(), 0);
});
