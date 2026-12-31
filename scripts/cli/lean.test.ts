import assert from "node:assert/strict";
import childProcess, { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import {
    chmodSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync,
} from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { test, type TestContext } from "node:test";
import { pathToFileURL } from "node:url";
import { zstdCompressSync } from "node:zlib";
import {
    defaultInstallRoot, extractArchive, hostFor, leanCliTestEnv, prependPath, readLeanPin, resolveLeanBin, setupLean,
    stripLeanFromPath, verifyLeanBin,
} from "./lean.ts";
import { root, suffix } from "./runtime.ts";

const toolchainFile = "verification/lean/lean-toolchain";
const archiveFile = "scripts/self-hosted-release/lean.json";
const commitFile = "verification/lean/lean-commit";

test("Lean installation scan tracks in-tree shared library aliases", { skip: process.platform === "win32" }, t => {
    const dir = resolve(scratch(t));
    const tool = join(dir, "scan");
    const build = spawnSync("cc", ["-std=c11", "-pthread", "compiler/src/native/payload_path.c",
        "-x", "c", "-", ...(process.platform === "linux" ? ["-ldl"] : []), "-o", tool], {
        encoding: "utf8",
        input: `#include <stdint.h>
#include <stdio.h>
#include <string.h>
uint32_t zdev_lean_scan_install(uint8_t *, uintptr_t, uint8_t *, uintptr_t, uint8_t *);
int main(int argc, char **argv) {
    uint8_t out[65536] = {0}, meta[16];
    if (argc != 2 || zdev_lean_scan_install((uint8_t *)argv[1], strlen(argv[1]), out, sizeof out - 1, meta) != 1)
        return 1;
    return fputs((char *)out, stdout) < 0;
}`,
    });
    assert.equal(build.status, 0, build.error?.message ?? build.stderr);
    const install = join(dir, "lean");
    const lib = join(install, "lib");
    mkdirSync(join(install, "bin"), { recursive: true });
    mkdirSync(join(lib, "lean"), { recursive: true });
    writeFileSync(join(lib, "lean", "Init.olean"), "init");
    const alias = join(lib, "libexample.so");
    const scan = () => spawnSync(tool, [install], { encoding: "utf8", timeout: 5000 });
    function link(target: string) {
        rmSync(alias, { force: true });
        fs.symlinkSync(target, alias);
    }
    for (const name of ["first", "second"]) writeFileSync(join(lib, name), "same");
    link("first");
    const original = scan();
    assert.equal(original.status, 0);
    assert.ok(original.stdout.includes("lib/libexample.so\t" + realpathSync(alias) + "\t"));
    link("second");
    const retargeted = scan();
    assert.equal(retargeted.status, 0);
    assert.notEqual(retargeted.stdout, original.stdout);
    writeFileSync(join(lib, "second"), "changed");
    const changed = scan();
    assert.equal(changed.status, 0);
    assert.notEqual(changed.stdout, retargeted.stdout);
    for (const invalid of ["missing", "lean", tool]) {
        link(invalid);
        assert.equal(scan().status, 1, invalid);
    }
});
const pins = readLeanPin();
const nativeHost = (() => {
    try {
        return hostFor(process.platform, process.arch, pins);
    } catch {
        return undefined;
    }
})();

function scratch(t: TestContext, parent = "target") {
    mkdirSync(parent, { recursive: true });
    const directory = mkdtempSync(join(parent, "lean-test-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    return directory;
}

function write(path: string, text: string | Buffer) {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
    return path;
}

test("readLeanPin matches the toolchain, release archive map and commit pin", () => {
    assert.equal(readFileSync(join(root, toolchainFile), "utf8").trim(), `leanprover/lean4:${pins.tag}`);
    assert.equal(pins.tag, `v${pins.version}`);
    assert.deepEqual(pins.archives, JSON.parse(readFileSync(join(root, archiveFile), "utf8")));
    assert.equal(readFileSync(join(root, commitFile), "utf8").trim(), pins.commit);
});

test("readLeanPin rejects malformed version, JSON, archive pins and commit", t => {
    const repo = scratch(t);
    const toolchain = join(repo, toolchainFile);
    const archives = join(repo, archiveFile);
    const commit = join(repo, commitFile);
    write(toolchain, "leanprover/lean4:v4.24.0-extra\n");
    assert.throws(() => readLeanPin(repo), /Invalid Lean toolchain/);

    write(toolchain, `leanprover/lean4:${pins.tag}\r\n`);
    write(archives, "{");
    assert.throws(() => readLeanPin(repo), /Invalid Lean archive JSON/);
    write(archives, "{}");
    assert.throws(() => readLeanPin(repo), /Invalid Lean archive map/);
    for (const invalid of [{ sha256: "a" }, { directory: "../lean" }]) {
        write(archives, JSON.stringify({ ...pins.archives, "linux-x64": { ...pins.archives["linux-x64"], ...invalid } }));
        assert.throws(() => readLeanPin(repo), /Invalid Lean archive pin for linux-x64/);
    }

    write(archives, JSON.stringify(pins.archives));
    for (const invalid of ["invalid", pins.commit.toUpperCase(), `${pins.commit}\n${pins.commit}\n`, `${pins.commit}\n\n`]) {
        write(commit, invalid);
        assert.throws(() => readLeanPin(repo), /Invalid Lean commit/);
    }
    write(commit, `${pins.commit}\r\n`);
    assert.deepEqual(readLeanPin(repo), pins);
});

test("hostFor selects all five supported release artifacts", () => {
    for (const [platform, arch, id, ext, exe] of [
        ["linux", "x64", "linux-x64", ".tar.zst", ""],
        ["linux", "arm64", "linux-arm64", ".tar.zst", ""],
        ["darwin", "arm64", "macos-arm64", ".tar.zst", ""],
        ["win32", "x64", "windows-x64", ".zip", ".exe"],
        ["win32", "arm64", "windows-arm64", ".zip", ".exe"],
    ] as const) {
        const { directory, sha256 } = pins.archives[id];
        assert.deepEqual(hostFor(platform, arch, pins), {
            host: id, directory, sha256, archiveExt: ext, archiveName: directory + ext, exeSuffix: exe,
            url: `https://github.com/leanprover/lean4/releases/download/${pins.tag}/${directory}${ext}`,
        });
    }
    for (const [platform, arch] of [["darwin", "x64"], ["linux", "ia32"], ["freebsd", "x64"]]) {
        assert.throws(() => hostFor(platform, arch, pins), /Linux x64\/arm64, macOS arm64, Windows x64\/arm64/);
    }
});

test("defaultInstallRoot honors explicit, Windows and Unix cache roots", () => {
    const home = resolve("home");
    const cache = resolve("cache");
    for (const platform of ["win32", "linux", "darwin"]) {
        assert.equal(defaultInstallRoot(platform, { ZEO_LEAN_TOOLCHAIN_DIR: "lean-cache" }, ""), resolve("lean-cache"));
        for (const value of ["", "  "]) {
            assert.throws(() => defaultInstallRoot(platform, { ZEO_LEAN_TOOLCHAIN_DIR: value }, home), /ZEO_LEAN_TOOLCHAIN_DIR/);
        }
    }
    assert.equal(defaultInstallRoot("win32", { LOCALAPPDATA: cache, XDG_CACHE_HOME: home }, ""), join(cache, "zeo-tools"));
    for (const value of [undefined, "", " "]) {
        assert.throws(() => defaultInstallRoot("win32", { LOCALAPPDATA: value }, home), /LOCALAPPDATA/);
        for (const platform of ["linux", "darwin"]) {
            assert.equal(defaultInstallRoot(platform, { XDG_CACHE_HOME: cache }, ""), join(cache, "zeo-tools"));
            assert.equal(defaultInstallRoot(platform, { XDG_CACHE_HOME: value }, home), join(home, ".cache", "zeo-tools"));
            assert.throws(() => defaultInstallRoot(platform, { XDG_CACHE_HOME: value }, ""), /home directory/);
        }
    }
});

test("prependPath canonicalizes Windows PATH keys and preserves POSIX environment keys", () => {
    const env = { PATH: '"quoted path";second', Path: "duplicate", pAtH: "another duplicate", HOME: "home" };
    assert.deepEqual(prependPath(env, "lean;bin", "win32"), { PATH: '"lean;bin";"quoted path";second', HOME: "home" });
    assert.deepEqual(prependPath({ pAtH: "tools" }, "lean", "win32"), { PATH: "lean;tools" });
    assert.deepEqual(prependPath({ PATH: "tools", Path: "unchanged" }, "lean", "linux"), { PATH: "lean:tools", Path: "unchanged" });
    assert.equal(env.Path, "duplicate");
});

test("prependPath rejects a colon in POSIX Lean directories", () => {
    for (const platform of ["linux", "darwin"]) {
        assert.throws(() => prependPath({}, "lean:bin", platform), /cannot be added to POSIX PATH/);
    }
});

test("stripLeanFromPath handles PATHEXT, quoted entries and Windows PATH key variants", t => {
    const dir = scratch(t);
    const shim = join(dir, "lean;shim");
    const tools = join(dir, "other tools");
    write(join(shim, "lean.cmd"), "shim");
    mkdirSync(join(tools, "lean.cmd"), { recursive: true });
    write(join(tools, "lean.not-executable"), "ignored");
    const env = { Path: `"${shim}";"${tools}"`, pAtHeXt: ".CMD;.BAT" };
    assert.deepEqual(stripLeanFromPath(env, "win32"), { PATH: `"${tools}"`, pAtHeXt: ".CMD;.BAT" });
    assert.deepEqual(stripLeanFromPath({ ...env, PATH: env.Path, path: "duplicate" }, "win32"), {
        PATH: `"${tools}"`, pAtHeXt: ".CMD;.BAT",
    });
    assert.equal(stripLeanFromPath({ ...env, Path: `"${shim}";"unpaired;tools` }, "win32").PATH, '"unpaired;tools');
});

test("stripLeanFromPath uses regular executable files on POSIX", { skip: process.platform === "win32" }, t => {
    const dir = scratch(t, tmpdir());
    const lean = join(dir, "a lean");
    const tools = join(dir, "other tools");
    const directory = join(dir, "directory");
    chmodSync(write(join(lean, "lean"), "executable"), 0o755);
    chmodSync(write(join(tools, "lean"), "non-executable"), 0o644);
    mkdirSync(join(directory, "lean"), { recursive: true });
    assert.deepEqual(stripLeanFromPath({ PATH: `${lean}:"${lean}":${tools}:${directory}`, Path: "unchanged" }, "linux"), {
        PATH: `"${lean}":${tools}:${directory}`, Path: "unchanged",
    });
});

test("stripLeanFromPath detects Windows lean.exe when PATHEXT omits .EXE", t => {
    const dir = scratch(t);
    write(join(dir, "lean.exe"), "");
    for (const PATHEXT of ["", ".BAT", ".EXE;.exe"]) {
        assert.deepEqual(stripLeanFromPath({ Path: `${dir};other`, PATHEXT }, "win32"), { PATH: "other", PATHEXT });
    }
});

test("extractArchive extracts actual zstd-compressed tar and ZIP fixtures", { timeout: 15_000 }, async t => {
    const dir = scratch(t);
    const tarPath = resolve(dir, "fixture.tar");
    const zstdPath = join(dir, "fixture.tar.zst");
    const zipPath = join(dir, "fixture.zip");
    const filename = "proof.txt";
    const contents = "Lean fixture";
    write(join(dir, filename), contents);
    const tar = spawnSync("tar", ["-cf", tarPath, "-C", dir, filename], { encoding: "utf8" });
    assert.equal(tar.status, 0, tar.error?.message ?? tar.stderr);
    write(zstdPath, zstdCompressSync(readFileSync(tarPath)));
    // A ZIP containing proof.txt with the same contents, including its data descriptor.
    const zip = "UEsDBBQACAAIAOSYmV0AAAAAAAAAAAAAAAAJACAAcHJvb2YudHh0dXgLAAEEAAAAAAQAAAAAVVQNAAc8Ey9rPBMvazwTL2vzSU3MU0jLrCgpLUoFAFBLBwjazkSkDgAAAAwAAABQSwECFAMUAAgACADkmJld2s5EpA4AAAAMAAAACQAYAAAAAAAAAAAAtoEAAAAAcHJvb2YudHh0dXgLAAEEAAAAAAQAAAAAVVQFAAE8Ey9rUEsFBgAAAAABAAEATwAAAGUAAAAAAA==";
    write(zipPath, Buffer.from(zip, "base64"));
    for (const [archive, name] of [[zstdPath, "zstd"], [zipPath, "zip"]]) {
        const out = join(dir, name);
        mkdirSync(out);
        await extractArchive(archive, out);
        assert.equal(readFileSync(join(out, filename), "utf8"), contents);
    }
});

test("extractArchive reports read, zstd, tar and ZIP errors", { timeout: 15_000 }, async t => {
    const dir = scratch(t);
    await assert.rejects(extractArchive(join(dir, "missing.tar.zst"), dir), /ENOENT/);
    await assert.rejects(extractArchive(write(join(dir, "invalid.tar.zst"), "not zstd"), dir), /Could not extract/);
    await assert.rejects(extractArchive(write(join(dir, "invalid-tar.tar.zst"), zstdCompressSync("not tar")), dir), /tar exited/);
    const validTar = join(dir, "valid.tar");
    write(join(dir, "proof.txt"), "Lean fixture");
    const made = spawnSync("tar", ["-cf", validTar, "-C", dir, "proof.txt"], { encoding: "utf8" });
    assert.equal(made.status, 0, made.error?.message ?? made.stderr);
    // Repeated padded tar.zst extraction catches premature tar stdin close races.
    const padded = join(dir, "padded.tar.zst");
    write(padded, zstdCompressSync(Buffer.concat([readFileSync(validTar), Buffer.alloc(64 * 1024)])));
    for (let i = 0; i < 20; i++) {
        const out = join(dir, `repeat-${i}`);
        mkdirSync(out);
        await extractArchive(padded, out);
        assert.equal(readFileSync(join(out, "proof.txt"), "utf8"), "Lean fixture");
    }
    const corruptTrailer = join(dir, "corrupt-trailer.tar.zst");
    const corruptBytes = Buffer.from(readFileSync(padded));
    corruptBytes[corruptBytes.length - 1] ^= 0xff;
    write(corruptTrailer, corruptBytes);
    const corruptOut = join(dir, "corrupt-out");
    mkdirSync(corruptOut);
    await assert.rejects(extractArchive(corruptTrailer, corruptOut), /Could not extract/);
    await assert.rejects(extractArchive(write(join(dir, "invalid.zip"), "not zip"), dir), /extract/);
    await assert.rejects(extractArchive(join(dir, "unsupported.tar.gz"), dir), /Unsupported Lean archive extension/);
});

test("setupLean rejects a SHA-256 mismatch before extraction and preserves the caller's archive", async t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    const archive = write(join(dir, "local.zip"), "not an archive");
    const install = join(dir, "install");
    const { directory } = nativeHost;
    const previous = write(join(install, directory, "keep.txt"), "previous install");
    await assert.rejects(setupLean({ archive, force: true }, { ZEO_LEAN_TOOLCHAIN_DIR: install }), /SHA-256 mismatch/);
    assert.deepEqual(readdirSync(install), [directory]);
    assert.equal(readFileSync(archive, "utf8"), "not an archive");
    assert.equal(readFileSync(previous, "utf8"), "previous install");
});

test("setupLean restores a previous install after publication fails and reuses a verified install", async t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = resolve(scratch(t));
    const { directory, host, archiveExt } = nativeHost;
    const source = join(dir, "source");
    write(join(source, directory, "bin", "lean" + suffix), "lean fixture");
    write(join(source, directory, "bin", "lake" + suffix), "lake fixture");
    const archive = join(dir, "fixture" + archiveExt);
    const tarPath = archiveExt === ".zip" ? archive : join(dir, "fixture.tar");
    const tar = spawnSync("tar", [...(archiveExt === ".zip" ? ["-a"] : []), "-cf", tarPath, "-C", source, directory],
        { encoding: "utf8" });
    assert.equal(tar.status, 0, tar.error?.message ?? tar.stderr);
    if (tarPath !== archive) write(archive, zstdCompressSync(readFileSync(tarPath)));
    const sha256 = createHash("sha256").update(readFileSync(archive)).digest("hex");
    write(join(dir, toolchainFile), `leanprover/lean4:${pins.tag}\n`);
    write(join(dir, commitFile), `${pins.commit}\n`);
    write(join(dir, archiveFile), JSON.stringify({ ...pins.archives, [host]: { directory, sha256 } }));

    const install = join(dir, "install");
    const destination = join(install, directory);
    const previous = write(join(destination, "keep.txt"), "previous install");
    const env = { ZEO_LEAN_TOOLCHAIN_DIR: install };
    const spawn = childProcess.spawnSync;
    const rename = fs.renameSync;
    let failPublication = true;
    const probes = t.mock.method(childProcess, "spawnSync", (command, args, options) => {
        if (args[0] === "--version" && basename(command) === "lean" + suffix) {
            return { status: 0, stdout: `Lean (version ${pins.version}, fixture, commit ${pins.commit}, Release)\n` };
        }
        if (args[0] === "--version" && basename(command) === "lake" + suffix) {
            return { status: 0, stdout: `Lake fixture (Lean version ${pins.version})\n` };
        }
        return spawn(command, args, options);
    });
    const publication = t.mock.method(fs, "renameSync", (from, to) => {
        if (failPublication && to === destination && basename(dirname(from)) === "extract") {
            throw Error("simulated failure publishing candidate");
        }
        rename(from, to);
    });
    t.mock.method(globalThis, "fetch", () => assert.fail("local setups must not fetch"));
    t.mock.method(console, "log", () => {});
    syncBuiltinESMExports();
    try {
        await assert.rejects(setupLean({ archive, force: true }, env, dir), /simulated failure publishing candidate/);
        assert.equal(readFileSync(previous, "utf8"), "previous install");
        assert.deepEqual(readdirSync(install), [directory]);
        failPublication = false;
        assert.equal(await setupLean({ archive, force: true }, env, dir), 0);
        assert.equal(await setupLean({}, env, dir), 0);
        assert.deepEqual(readdirSync(install), [directory]);
        assert.deepEqual(readdirSync(destination), ["bin"]);
        assert.equal(createHash("sha256").update(readFileSync(archive)).digest("hex"), sha256);
    } finally {
        probes.mock.restore();
        publication.mock.restore();
        syncBuiltinESMExports();
    }
});

function cli(args: string[], env = process.env, preload?: string) {
    const result = spawnSync(process.execPath, [
        ...(preload ? ["--import", pathToFileURL(resolve(preload)).href] : []), join(root, "scripts/dev.ts"), ...args,
    ], { env, encoding: "utf8", timeout: 30_000 });
    assert.ifError(result.error);
    return result;
}

test("Lean CLI help is available at every entry point", () => {
    for (const [args, help] of [
        [["--help"], /lean setup\|doctor\|bin\|exec\|verify/],
        [["lean", "--help"], /lean setup \[--archive PATH\] \[--force\]/],
        ...["setup", "doctor", "bin", "exec", "verify"].map(command => [
            ["lean", command, "--help"], new RegExp(`Usage: lean ${command}`),
        ] as const),
    ] as const) {
        const result = cli([...args]);
        assert.equal(result.status, 0, result.stderr);
        assert.match(result.stdout, help);
    }
});

test("Lean CLI validates options before resolving Lean", () => {
    for (const [args, message] of [
        [["setup", "--archive="], /--archive must be nonempty/],
        [["setup", "--bad"], /Unknown option/],
        [["setup", "archive.zip"], /Unexpected argument/],
        [["verify", "--zeo="], /--zeo must be nonempty/],
        [["verify", "--only="], /--only must be nonempty/],
        [["verify", "--only=invalid"], /Unknown Lean suite/],
        [["verify", "--only=cli,cli"], /Duplicate Lean suite/],
        [["verify", "--only=cli", "--only=cli"], /Use --only once/],
        [["verify", "--case=unknown", "--zeo=zeo"], /Use --case with --zeo PATH and --only cli/],
        [["verify", "--only=cli", "--case=unknown", "--zeo=zeo"], /Unknown self-hosted Lean CLI case/],
        [["verify", "--only=laws", "--self-hosted-models"], /Use --self-hosted-models with --zeo/],
        [["verify", "--only=cli", "--case=unknown", "--zeo=zeo", "--self-hosted-models"], /Use --self-hosted-models with --zeo/],
        [["verify", "--only=cli,laws", "--self-hosted-models"], /Use --self-hosted-models with --zeo/],
        [["verify", "--bad"], /Unknown option/],
        [["exec", "--"], /Expected a command/],
    ] as const) {
        const result = cli(["lean", ...args], { ...process.env, ZEO_LEAN_BIN: "" });
        assert.equal(result.status, 1);
        assert.match(result.stderr, message);
    }
});

test("Lean doctor reports an actionable missing installation and an invalid explicit override", t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const install = scratch(t);
    const env = Object.fromEntries(Object.entries(process.env)
        .filter(([key]) => !["PATH", "ZEO_LEAN_BIN"].includes(key.toUpperCase())));
    env.ZEO_LEAN_TOOLCHAIN_DIR = install;
    env.PATH = resolve(install);
    const missing = cli(["lean", "doctor"], env);
    assert.equal(missing.status, 1);
    assert.match(missing.stderr, /mise run lean:setup/);
    const empty = cli(["lean", "doctor"], { ...env, ZEO_LEAN_BIN: "" });
    assert.equal(empty.status, 1);
    assert.match(empty.stderr, /ZEO_LEAN_BIN must be nonempty/);
});

test("Lean discovery rejects an explicit POSIX bin directory containing a colon", { skip: process.platform === "win32" }, t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const leanBin = join(scratch(t, tmpdir()), "lean:bin");
    mkdirSync(leanBin);
    const env = { ...process.env, ZEO_LEAN_BIN: leanBin };
    assert.throws(() => resolveLeanBin(env), /ZEO_LEAN_BIN is invalid: .*cannot be added to POSIX PATH/);
    const result = cli(["lean", "exec", "--", "lean", "--version"], env);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /ZEO_LEAN_BIN is invalid: .*cannot be added to POSIX PATH/);
});

function fakeLean(dir: string) {
    const leanBin = join(dir, "pinned Lean bin");
    write(join(leanBin, "lean" + suffix), "");
    write(join(leanBin, "lake" + suffix), "");
    // Stub only version probes so the CLI and command still run as real subprocesses.
    const mockProbes = write(join(dir, "version-probes.mjs"), `
        import cp from "node:child_process";
        import { syncBuiltinESMExports } from "node:module";
        import { basename } from "node:path";
        const spawnSync = cp.spawnSync;
        cp.spawnSync = (command, args, options) => {
            if (args.length === 1 && args[0] === "--version") {
                const name = basename(command);
                if (name === "lean${suffix}") return { status: 0, stdout: "Lean (version ${pins.version}, fixture, commit ${pins.commit}, Release)\\n" };
                if (name === "lake${suffix}") return { status: 0, stdout: "Lake fixture (Lean version ${pins.version})\\n" };
            }
            return spawnSync(command, args, options);
        };
        syncBuiltinESMExports();
    `);
    return { leanBin, mockProbes };
}

test("self-hosted Lean verification propagates live CLI case failures without Cargo", t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    const { leanBin, mockProbes } = fakeLean(dir);
    const preload = write(join(dir, "live-cli.mjs"), `
        import ${JSON.stringify(pathToFileURL(mockProbes).href)};
        import { liveCases } from ${JSON.stringify(pathToFileURL(join(root, "tests/verify-cli/live.ts")).href)};
        import cp from "node:child_process";
        import { readFileSync } from "node:fs";
        import { syncBuiltinESMExports } from "node:module";
        const original = cp.spawnSync;
        cp.spawnSync = (command, args, options) => args[0] === "source"
            ? { status: 0, stdout: readFileSync(args[1]), stderr: Buffer.alloc(0) }
            : original(command, args, options);
        cp.spawn = () => { throw Error("unexpected external test runner"); };
        syncBuiltinESMExports();
        for (const name of Object.keys(liveCases)) delete liveCases[name];
        liveCases.control = () => {};
        liveCases.mutation = () => { if (process.env.ZEO_FIXTURE_FAIL === "1") throw Error("mutation"); };
    `);
    for (const status of [0, 1]) {
        const result = cli(["lean", "verify", "--only", "cli", "--zeo", process.execPath, "--self-hosted-models"],
            { ...process.env, ZEO_LEAN_BIN: leanBin, ZEO_FIXTURE_FAIL: String(status) }, preload);
        assert.equal(result.status, status, result.stderr);
        assert.ok(result.stdout.includes(`${2 - status}/2 passed, 2 executed`), result.stdout);
        assert.ok(result.stdout.includes(`Lean suites passed (${1 - status}/1)`));
    }
});

test("Lean verification refuses empty Cargo steps before checking proofs", t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    const { leanBin, mockProbes } = fakeLean(dir);
    const preload = write(join(dir, "verify-probes.mjs"), `
        import ${JSON.stringify(pathToFileURL(mockProbes).href)};
        import cp from "node:child_process";
        import { syncBuiltinESMExports } from "node:module";
        const spawn = cp.spawn;
        cp.spawn = (command, args, options) => {
            const code = Number(process.env.ZEO_LEAN_FIXTURE_STATUS);
            const text = command === "cargo"
                ? "test result: ok. " + process.env.ZEO_LEAN_FIXTURE_PASSES + " passed; 0 failed; 0 ignored; 0 measured; 12 filtered out;"
                : "proof step ran";
            return spawn(process.execPath, ["-e", "console.log(process.argv[1]); process.exit(Number(process.argv[2]))",
                text, command === "cargo" ? String(code) : "0"], options);
        };
        syncBuiltinESMExports();
    `);
    const args = ["lean", "verify", "--only", "cli,witnesses,laws", "--zeo", process.execPath];
    for (const [passes, status, expected] of [["0", "0", 1], ["0", "19", 1], ["1", "0", 0]] as const) {
        const env = { ...process.env, ZEO_LEAN_BIN: leanBin,
            ZEO_LEAN_FIXTURE_STATUS: status, ZEO_LEAN_FIXTURE_PASSES: passes };
        const result = cli(args, env, preload);
        assert.equal(result.status, expected, result.stderr);
        if (expected === 0) {
            assert.match(result.stdout, /Lean suites passed \(3\/3\)/);
            assert.equal(result.stdout.match(/proof step ran/g)?.length, 3);
        } else {
            const diagnostic = status === "0" ? /ran zero tests/g : /exited with status 19/g;
            assert.equal(result.stderr.match(diagnostic)?.length, 3);
            assert.match(result.stdout, /Lean suites passed \(0\/3\)/);
            assert.doesNotMatch(result.stdout, /proof step ran/);
        }
    }
});

test("Windows PATH discovery finds lean.exe when PATHEXT omits .EXE", { skip: process.platform !== "win32" }, t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    const { leanBin, mockProbes } = fakeLean(dir);
    const env = Object.fromEntries(Object.entries(process.env)
        .filter(([key]) => !["PATH", "PATHEXT", "ZEO_LEAN_BIN", "ZEO_LEAN_TOOLCHAIN_DIR"].includes(key.toUpperCase())));
    for (const PATHEXT of ["", ".BAT"]) {
        const result = cli(["lean", "bin"], {
            ...env, PATH: resolve(leanBin), PATHEXT, ZEO_LEAN_TOOLCHAIN_DIR: join(dir, "absent install"),
        }, mockProbes);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(result.stdout.trim(), realpathSync(leanBin));
    }
});

test("verifyLeanBin rejects extra lines in the Lean and Lake version banners", t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    write(join(dir, "lean" + suffix), "");
    write(join(dir, "lake" + suffix), "");
    const versions = {
        ["lean" + suffix]: `Lean (version ${pins.version}, fixture, commit ${pins.commit}, Release)`,
        ["lake" + suffix]: `Lake fixture (Lean version ${pins.version})`,
    };
    let extra = "lean" + suffix;
    const mock = t.mock.method(childProcess, "spawnSync", (command: string) => {
        const name = basename(command);
        const stdout = versions[name] + (name === extra ? "\r\nextra line\r\n" : "\r\n");
        return { status: 0, stdout };
    });
    syncBuiltinESMExports();
    try {
        assert.throws(() => verifyLeanBin(dir, pins, suffix), /lean(?:\.exe)? --version returned multiline output/);
        extra = "lake" + suffix;
        assert.throws(() => verifyLeanBin(dir, pins, suffix), /lake(?:\.exe)? --version returned multiline output/);
    } finally {
        mock.mock.restore();
        syncBuiltinESMExports();
    }
});

test("Lean exec forwards argument boundaries, help and exit code to a real child", t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    const { leanBin, mockProbes } = fakeLean(dir);
    const probe = write(join(dir, "args.cjs"), `
        console.log(JSON.stringify({
            args: process.argv.slice(2),
            first: process.env.PATH.split(require("node:path").delimiter)[0]
        }));
        process.exitCode = 23;
    `);
    const env = { ...process.env, ZEO_LEAN_BIN: resolve(leanBin) };
    const args = ["--help", "a b", "", "two&three", "--toolchain"];
    const result = cli(["lean", "exec", "--", process.execPath, resolve(probe), ...args], env, mockProbes);
    assert.equal(result.status, 23, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout), { args, first: realpathSync(leanBin) });
    const bin = cli(["lean", "bin"], env, mockProbes);
    assert.equal(bin.status, 0, bin.stderr);
    assert.equal(bin.stdout.trim(), realpathSync(leanBin));
});

test("leanCliTestEnv bounds default Cargo test threads without overriding explicit values", () => {
    for (const platform of ["win32", "linux"] as const) {
        assert.equal(leanCliTestEnv({}, platform).RUST_TEST_THREADS, "4");
        assert.equal(leanCliTestEnv({ RUST_TEST_THREADS: "  " }, platform).RUST_TEST_THREADS, "4");
        assert.equal(leanCliTestEnv({ RUST_TEST_THREADS: " 2 " }, platform).RUST_TEST_THREADS, "2");
    }
    const lower = { rust_test_threads: "2", KEEP: "1" };
    assert.deepEqual(leanCliTestEnv(lower, "win32"), { RUST_TEST_THREADS: "2", KEEP: "1" });
    assert.equal(lower.rust_test_threads, "2");
    assert.deepEqual(leanCliTestEnv({ RUST_TEST_THREADS: "2", rust_test_threads: "9" }, "win32"), { RUST_TEST_THREADS: "2" });
    assert.deepEqual(leanCliTestEnv({ RUST_TEST_THREADS: "  ", rust_test_threads: "9" }, "win32"), { RUST_TEST_THREADS: "4" });
    assert.deepEqual(leanCliTestEnv(lower, "linux"), { rust_test_threads: "2", RUST_TEST_THREADS: "4", KEEP: "1" });
});

test("Lean exec --default-test-threads normalizes RUST_TEST_THREADS including Windows case variants", t => {
    if (!nativeHost) return t.skip("Lean release does not support this host");
    const dir = scratch(t);
    const { leanBin, mockProbes } = fakeLean(dir);
    const probe = write(join(dir, "threads.cjs"), "console.log(process.env.RUST_TEST_THREADS ?? '');");
    const base: NodeJS.ProcessEnv = { ...process.env, ZEO_LEAN_BIN: resolve(leanBin) };
    for (const key of Object.keys(base)) {
        if (key.toUpperCase() === "RUST_TEST_THREADS") delete base[key];
    }
    const cases: [NodeJS.ProcessEnv, string][] = [
        [{}, "4"],
        [{ RUST_TEST_THREADS: "  " }, "4"],
        [{ RUST_TEST_THREADS: "2" }, "2"],
        ...(process.platform === "win32"
            ? [[{ rust_test_threads: "  " }, "4"], [{ rust_test_threads: "2" }, "2"]] as [NodeJS.ProcessEnv, string][]
            : []),
    ];
    for (const [overrides, expected] of cases) {
        const result = cli(["lean", "exec", "--default-test-threads", "--", process.execPath, resolve(probe)],
            { ...base, ...overrides }, mockProbes);
        assert.equal(result.status, 0, result.stderr);
        assert.equal(result.stdout.trim(), expected);
    }
});
