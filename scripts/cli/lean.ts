import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
    accessSync, constants, createReadStream, createWriteStream, lstatSync, mkdirSync, mkdtempSync,
    readFileSync, realpathSync, renameSync, rmSync, statSync, writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { Readable, Writable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { parseArgs } from "node:util";
import { createZstdDecompress } from "node:zlib";
import { compiler, configureNativeTools, root } from "./runtime.ts";
import { classifyResult, execute as executeTest } from "./test-process.ts";
import { liveCases, nativeLiveCases } from "../../tests/verify-cli/live.ts";
import { runCases, selectCases } from "../../tests/verify-cli/suite.ts";

const hosts = {
    "linux-x64": "linux-x64",
    "linux-arm64": "linux-arm64",
    "darwin-arm64": "macos-arm64",
    "win32-x64": "windows-x64",
    "win32-arm64": "windows-arm64",
} as const;
type Host = (typeof hosts)[keyof typeof hosts];
type ArchivePin = { sha256: string; directory: string };
type LeanPin = { version: string; tag: string; commit: string; archives: Record<Host, ArchivePin> };

export function readLeanPin(repoRoot = root): LeanPin {
    const toolchainFile = "verification/lean/lean-toolchain";
    const toolchain = readFileSync(join(repoRoot, toolchainFile), "utf8");
    const version = /^leanprover\/lean4:v(\d+\.\d+\.\d+)(?:\r?\n)?$/.exec(toolchain)?.[1];
    if (!version) throw Error(`Invalid Lean toolchain in ${toolchainFile}: expected leanprover/lean4:v<version>`);

    const archiveFile = "scripts/self-hosted-release/lean.json";
    const archiveSource = readFileSync(join(repoRoot, archiveFile), "utf8");
    let data: Record<string, ArchivePin>;
    try {
        data = JSON.parse(archiveSource);
    } catch (error) {
        throw Error(`Invalid Lean archive JSON in ${archiveFile}`, { cause: error });
    }
    const supported = Object.values(hosts);
    if (!data || typeof data !== "object" || Object.keys(data).length !== supported.length) {
        throw Error(`Invalid Lean archive map in ${archiveFile}: expected ${supported.join(", ")}`);
    }
    const entries = supported.map(host => {
        const pin = data[host];
        if (!pin || Object.keys(pin).length !== 2 ||
            typeof pin.sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(pin.sha256) ||
            typeof pin.directory !== "string" ||
            !pin.directory.startsWith(`lean-${version}-`) ||
            !/^[A-Za-z0-9_]+$/.test(pin.directory.slice(`lean-${version}-`.length))) {
            throw Error(`Invalid Lean archive pin for ${host} in ${archiveFile}: expected a SHA-256 and distribution directory for ${version}`);
        }
        return [host, { sha256: pin.sha256.toLowerCase(), directory: pin.directory }];
    });

    const commitFile = "verification/lean/lean-commit";
    const commit = /^([0-9a-f]{40})(?:\r?\n)?$/.exec(readFileSync(join(repoRoot, commitFile), "utf8"))?.[1];
    if (!commit) throw Error(`Invalid Lean commit in ${commitFile}: expected one 40-digit lowercase commit hash`);
    return { version, tag: `v${version}`, commit, archives: Object.fromEntries(entries) };
}

export function hostFor(platform: string, arch: string, pins: LeanPin) {
    const host = hosts[`${platform}-${arch}` as keyof typeof hosts];
    if (!host) throw Error(`Unsupported Lean host ${platform}/${arch}. Supported hosts: Linux x64/arm64, macOS arm64, Windows x64/arm64`);
    const { directory, sha256 } = pins.archives[host];
    const archiveExt = platform === "win32" ? ".zip" : ".tar.zst";
    const archiveName = directory + archiveExt;
    return {
        host, directory, sha256, archiveExt, archiveName,
        exeSuffix: platform === "win32" ? ".exe" : "",
        url: `https://github.com/leanprover/lean4/releases/download/${pins.tag}/${archiveName}`,
    };
}

function nonempty(value: string, name: string) {
    if (!value.trim()) throw Error(`${name} must be nonempty`);
    return value;
}

export function defaultInstallRoot(platform: string, env: NodeJS.ProcessEnv, home: string) {
    if (env.ZEO_LEAN_TOOLCHAIN_DIR !== undefined) {
        return resolve(nonempty(env.ZEO_LEAN_TOOLCHAIN_DIR, "ZEO_LEAN_TOOLCHAIN_DIR"));
    }
    if (platform === "win32") {
        return join(nonempty(env.LOCALAPPDATA ?? "", "LOCALAPPDATA"), "zeo-tools");
    }
    return join(env.XDG_CACHE_HOME?.trim() ? env.XDG_CACHE_HOME : join(nonempty(home, "home directory"), ".cache"), "zeo-tools");
}

function envValue(env: NodeJS.ProcessEnv, key: string, platform: string) {
    if (env[key] !== undefined || platform !== "win32") return env[key];
    const variant = Object.keys(env).find(name => name.toUpperCase() === key);
    return variant === undefined ? undefined : env[variant];
}

function withPath(env: NodeJS.ProcessEnv, path: string, platform: string) {
    const result = { ...env };
    if (platform === "win32") {
        for (const key of Object.keys(result)) {
            if (key.toUpperCase() === "PATH") delete result[key];
        }
    }
    result.PATH = path;
    return result;
}

function pathSeparator(platform: string) {
    return platform === "win32" ? ";" : ":";
}

function pathEntries(env: NodeJS.ProcessEnv, platform: string) {
    const path = envValue(env, "PATH", platform);
    if (path === undefined) return [];
    if (platform !== "win32") return path.split(":");
    const entries: string[] = [];
    for (let start = 0; start <= path.length;) {
        const quote = path[start] === '"' ? path.indexOf('"', start + 1) : -1;
        const end = quote >= 0 && (quote + 1 === path.length || path[quote + 1] === ";")
            ? quote + 1
            : path.indexOf(";", start);
        if (end === -1) {
            entries.push(path.slice(start));
            break;
        }
        entries.push(path.slice(start, end));
        start = end + 1;
    }
    return entries;
}

function leanDirectory(entry: string, env: NodeJS.ProcessEnv, platform: string) {
    const dir = (platform === "win32" ? entry.replace(/^"(.*)"$/, "$1") : entry) || ".";
    const extensions = platform === "win32"
        ? new Set([".exe", ...(envValue(env, "PATHEXT", platform) ?? ".COM;.BAT;.CMD")
            .toLowerCase().split(";").filter(Boolean)])
        : [""];
    for (const extension of extensions) {
        const path = join(dir, "lean" + extension);
        try {
            if (platform !== "win32") accessSync(path, constants.X_OK);
            if (statSync(path).isFile()) return dir;
        } catch {/* Keep looking for an executable. */}
    }
}

function requirePathDirectory(dir: string, platform: string) {
    if (platform !== "win32" && dir.includes(":")) {
        throw Error(`Lean bin directory contains ':' and cannot be added to POSIX PATH: ${dir}`);
    }
}

export function prependPath(env: NodeJS.ProcessEnv, dir: string, platform: string) {
    requirePathDirectory(dir, platform);
    const separator = pathSeparator(platform);
    const entry = dir.includes(separator) ? `"${dir}"` : dir;
    return withPath(env, [entry, ...pathEntries(env, platform)].join(separator), platform);
}

export function stripLeanFromPath(env: NodeJS.ProcessEnv, platform: string) {
    const entries = pathEntries(env, platform).filter(entry => !leanDirectory(entry, env, platform));
    return withPath(env, entries.join(pathSeparator(platform)), platform);
}

function requireFile(path: string) {
    if (!statSync(path, { throwIfNoEntry: false })?.isFile()) throw Error(`Expected a regular file at ${path}`);
    return path;
}

function versionOutput(path: string) {
    const result = spawnSync(path, ["--version"], { encoding: "utf8", timeout: 30_000, windowsHide: true });
    if (result.error || result.status !== 0) {
        throw Error(`${path} --version failed: ${result.error?.message ?? (result.stderr.trim() || result.signal || result.status)}`);
    }
    const version = result.stdout.trim();
    if (/[\r\n]/.test(version)) throw Error(`${path} --version returned multiline output`);
    return version;
}

export function verifyLeanBin(binDir: string, pin: LeanPin, exeSuffix: string) {
    const absolute = realpathSync(binDir);
    requirePathDirectory(absolute, process.platform);
    const leanPath = requireFile(join(absolute, "lean" + exeSuffix));
    const lakePath = requireFile(join(absolute, "lake" + exeSuffix));
    const leanVersion = versionOutput(leanPath);
    if (!leanVersion.startsWith(`Lean (version ${pin.version}, `) || !leanVersion.includes(`, commit ${pin.commit}, `)) {
        throw Error(`Lean version mismatch at ${leanPath}: expected ${pin.version} (commit ${pin.commit}), got ${leanVersion || "no version output"}`);
    }
    const lakeVersion = versionOutput(lakePath);
    if (!lakeVersion.includes(`(Lean version ${pin.version})`)) {
        throw Error(`Lake version mismatch at ${lakePath}: expected Lean ${pin.version}, got ${lakeVersion || "no version output"}`);
    }
    return { binDir: absolute, leanPath, lakePath, leanVersion, lakeVersion };
}

export function resolveLeanBin(env = process.env, repoRoot = root) {
    const pin = readLeanPin(repoRoot);
    const host = hostFor(process.platform, process.arch, pin);
    if (env.ZEO_LEAN_BIN !== undefined) {
        const bin = resolve(nonempty(env.ZEO_LEAN_BIN, "ZEO_LEAN_BIN"));
        try {
            return verifyLeanBin(bin, pin, host.exeSuffix);
        } catch (error) {
            throw Error(`ZEO_LEAN_BIN is invalid: ${error.message}`);
        }
    }
    const installRoot = defaultInstallRoot(process.platform, env, homedir());
    const managed = resolve(installRoot, host.directory, "bin");
    if (lstatSync(join(managed, "lean" + host.exeSuffix), { throwIfNoEntry: false })) {
        try {
            return verifyLeanBin(managed, pin, host.exeSuffix);
        } catch (error) {
            throw Error(`Managed Lean installation is invalid: ${error.message}. Run mise run lean:setup -- --force`);
        }
    }
    for (const entry of pathEntries(env, process.platform)) {
        const bin = leanDirectory(entry, env, process.platform);
        if (bin === undefined) continue;
        try {
            return verifyLeanBin(bin, pin, host.exeSuffix);
        } catch (error) {
            throw Error(`Lean on PATH does not match the pin: ${error.message}. Run mise run lean:setup`);
        }
    }
    throw Error(`Pinned Lean ${pin.version} not found. Run mise run lean:setup or node scripts/dev.ts lean setup`);
}

export async function extractArchive(archivePath: string, destDir: string) {
    if (archivePath.endsWith(".zip")) {
        const tar = spawnSync("tar", ["-xf", resolve(archivePath), "-C", destDir], { encoding: "utf8" });
        if (tar.error) throw tar.error;
        if (tar.status === 0) return;
        // GNU tar does not read ZIP archives. Lean installs on Linux use .tar.zst.
        if (process.platform === "linux") {
            const { archiveFiles } = await import("../examples/vendor_archive.ts");
            try {
                for (const [member, contents] of archiveFiles("zip", readFileSync(archivePath))) {
                    if (!contents) throw Error(`Unsupported ZIP member ${member}`);
                    const path = join(destDir, member);
                    mkdirSync(dirname(path), { recursive: true });
                    writeFileSync(path, contents(), { flag: "wx" });
                }
                return;
            } catch (error) {
                throw Error(`Could not extract ${archivePath}: ${tar.stderr.trim()}\n${error.message}`);
            }
        }
        throw Error(`tar could not extract ${archivePath} (${tar.signal ?? tar.status}): ${tar.stderr.trim()}`);
    }
    if (!archivePath.endsWith(".tar.zst")) throw Error(`Unsupported Lean archive extension: ${archivePath}`);

    const tar = spawn("tar", ["-xf", "-", "-C", destDir], { stdio: ["pipe", "ignore", "pipe"] });
    let stderr = "";
    tar.stderr.setEncoding("utf8").on("data", chunk => stderr += chunk);
    let tarClosed = false;
    let stdinError: Error | undefined;
    tar.stdin.on("close", () => { tarClosed = true; });
    tar.stdin.on("error", (error: NodeJS.ErrnoException) => {
        tarClosed = true;
        if (error.code !== "EPIPE" && error.code !== "ERR_STREAM_DESTROYED") stdinError ??= error;
    });
    // GNU tar exits after the end-of-archive marker without draining trailing zero padding;
    // keep draining the zstd stream so corrupt trailers still fail extraction.
    const sink = new Writable({
        write(chunk, encoding, callback) {
            if (tarClosed || tar.stdin.destroyed) return callback();
            const done = (error?: Error | null) => {
                tar.stdin.off("drain", onDrain);
                tar.stdin.off("close", onClose);
                tar.stdin.off("error", onError);
                callback(error && !isClosedStdinError(error) ? error : undefined);
            };
            const onDrain = () => done();
            const onClose = () => done();
            const onError = (error: NodeJS.ErrnoException) => done(error);
            if (tar.stdin.write(chunk, encoding)) return callback();
            tar.stdin.on("drain", onDrain);
            tar.stdin.on("close", onClose);
            tar.stdin.on("error", onError);
        },
        final(callback) {
            if (tarClosed || tar.stdin.destroyed) return callback();
            const done = (error?: Error | null) => {
                tar.stdin.off("finish", onFinish);
                tar.stdin.off("close", onClose);
                tar.stdin.off("error", onError);
                callback(error && !isClosedStdinError(error) ? error : undefined);
            };
            const onFinish = () => done();
            const onClose = () => done();
            const onError = (error: NodeJS.ErrnoException) => done(error);
            tar.stdin.on("finish", onFinish);
            tar.stdin.on("close", onClose);
            tar.stdin.on("error", onError);
            tar.stdin.end();
        },
    });
    const [exit, input] = await Promise.allSettled([
        once(tar, "close"),
        pipeline(createReadStream(archivePath), createZstdDecompress(), sink).finally(() => {
            if (!tarClosed && !tar.stdin.destroyed) tar.stdin.destroy();
        }),
    ]);
    const errors: string[] = [];
    if (exit.status === "rejected") errors.push(exit.reason.message);
    else if (exit.value[0] !== 0) errors.push(`tar exited with ${exit.value[1] ?? exit.value[0]}`);
    if (input.status === "rejected") errors.push(input.reason.message);
    if (stdinError) errors.push(stdinError.message);
    if (errors.length) throw Error(`Could not extract ${archivePath}: ${[...errors, stderr.trim()].filter(Boolean).join("\n")}`);
}

function isClosedStdinError(error: NodeJS.ErrnoException) {
    return error.code === "EPIPE" || error.code === "ERR_STREAM_DESTROYED";
}

type SetupOptions = { archive?: string; force?: boolean };

async function download(url: string) {
    const response = await fetch(url, { redirect: "follow" });
    if (new URL(response.url).protocol !== "https:" || !response.ok || !response.body) {
        await response.body?.cancel();
        throw Error(`Could not download Lean from ${response.url}: expected an HTTPS response with an archive (HTTP ${response.status})`);
    }
    return Readable.fromWeb(response.body);
}

async function stageArchive(input: Readable, path: string) {
    const hash = createHash("sha256");
    await pipeline(input, async function* (chunks) {
        for await (const chunk of chunks) {
            hash.update(chunk);
            yield chunk;
        }
    }, createWriteStream(path, { flags: "wx" }));
    return hash.digest("hex");
}

function includesPath(parent: string, child: string) {
    const subpath = relative(parent, child);
    return subpath === "" || (!isAbsolute(subpath) && subpath !== ".." && !subpath.startsWith(".." + sep));
}

function printLean({ binDir, leanVersion, lakeVersion }: ReturnType<typeof verifyLeanBin>) {
    console.log(`Lean bin: ${binDir}\n${leanVersion}\n${lakeVersion}`);
}

export async function setupLean({ archive, force }: SetupOptions, env = process.env, repoRoot = root) {
    const pin = readLeanPin(repoRoot);
    const host = hostFor(process.platform, process.arch, pin);
    const installRoot = resolve(defaultInstallRoot(process.platform, env, homedir()));
    const destination = join(installRoot, host.directory);
    if (!force && archive === undefined) {
        let existing: ReturnType<typeof verifyLeanBin> | undefined;
        try {
            existing = verifyLeanBin(join(destination, "bin"), pin, host.exeSuffix);
        } catch {/* Setup can replace a missing or invalid installation. */}
        if (existing) {
            printLean(existing);
            return 0;
        }
    }

    const local = archive === undefined ? undefined : requireFile(resolve(nonempty(archive, "--archive")));
    if (local && (includesPath(destination, local) ||
        (statSync(destination, { throwIfNoEntry: false }) && includesPath(realpathSync(destination), realpathSync(local))))) {
        throw Error("Move the caller's archive outside the managed Lean distribution before setup");
    }
    mkdirSync(installRoot, { recursive: true });
    const staging = mkdtempSync(join(installRoot, ".lean-setup-"));
    const backup = join(staging, "previous");
    let preserveBackup = false;
    try {
        const stagedArchive = join(staging, host.archiveName);
        const input = local ? createReadStream(local) : await download(host.url);
        const sha256 = await stageArchive(input, stagedArchive);
        if (sha256 !== host.sha256) {
            throw Error(`Lean archive SHA-256 mismatch for ${local ?? host.archiveName}: expected ${host.sha256}, got ${sha256}`);
        }
        const extracted = join(staging, "extract");
        mkdirSync(extracted);
        await extractArchive(stagedArchive, extracted);
        const candidate = join(extracted, host.directory);
        const checked = verifyLeanBin(join(candidate, "bin"), pin, host.exeSuffix);

        const lock = join(installRoot, `.${host.directory}.publish`);
        try {
            mkdirSync(lock);
        } catch (error) {
            if (error.code === "EEXIST") throw Error(`Lean installation is being published: ${lock}`);
            throw error;
        }
        try {
            const replacing = lstatSync(destination, { throwIfNoEntry: false });
            if (replacing) renameSync(destination, backup);
            try {
                renameSync(candidate, destination);
            } catch (error) {
                if (replacing) {
                    try {
                        renameSync(backup, destination);
                    } catch (rollback) {
                        preserveBackup = true;
                        throw Error(`Lean setup failed: ${error.message}. Could not restore previous installation from ${backup}: ${rollback.message}`);
                    }
                }
                throw error;
            }
        } finally {
            rmSync(lock, { recursive: true, force: true });
        }
        printLean({ ...checked, binDir: realpathSync(join(destination, "bin")) });
        return 0;
    } finally {
        if (preserveBackup) {
            rmSync(join(staging, host.archiveName), { force: true });
            rmSync(join(staging, "extract"), { recursive: true, force: true });
        } else {
            rmSync(staging, { recursive: true, force: true });
        }
    }
}

const suiteNames = ["cli", "integers", "parity", "witnesses", "laws"] as const;
type Suite = (typeof suiteNames)[number];
const usage = {
    setup: "lean setup [--archive PATH] [--force]",
    doctor: "lean doctor",
    bin: "lean bin",
    exec: "lean exec [--toolchain] [--default-test-threads] [--] COMMAND [ARGS...]",
    verify: `lean verify [--zeo PATH] [--only ${suiteNames.join(",")}] [--crlf] [--self-hosted-models] | lean verify --zeo PATH --only cli --case NAME`,
};

function execute(command: string, args: string[], env: NodeJS.ProcessEnv, cwd = root) {
    const result = spawnSync(command, args, { cwd, env, stdio: "inherit" });
    if (result.error) throw result.error;
    return result.status ?? 1;
}

function leanExec(args: string[]) {
    let native = false;
    let defaultTestThreads = false;
    while (args[0]?.startsWith("-")) {
        const option = args.shift();
        if (option === "--") break;
        if (option === "--help" || option === "-h") return console.log(`Usage: ${usage.exec}`);
        if (option === "--toolchain") native = true;
        else if (option === "--default-test-threads") defaultTestThreads = true;
        else throw Error(`Unknown lean exec option ${option}`);
    }
    const [command, ...rest] = args;
    if (!command) throw Error(`Expected a command. Usage: ${usage.exec}`);
    const { binDir } = resolveLeanBin();
    if (native) configureNativeTools();
    let childEnv = prependPath(process.env, binDir, process.platform);
    if (defaultTestThreads) childEnv = leanCliTestEnv(childEnv, process.platform);
    return execute(command, rest, childEnv, process.cwd());
}

export function leanTestEnv() {
    const { binDir } = resolveLeanBin();
    configureNativeTools();
    return leanCliTestEnv(prependPath(process.env, binDir, process.platform));
}

function selectSuites(only: string | undefined) {
    if (only === undefined) return suiteNames;
    const names = nonempty(only, "--only").split(",");
    for (const name of names) {
        if (!suiteNames.includes(name as Suite)) throw Error(`Unknown Lean suite "${name}". Choose from ${suiteNames.join(", ")}`);
    }
    const selected = new Set(names);
    if (selected.size !== names.length) throw Error("Duplicate Lean suite in --only");
    return suiteNames.filter(name => selected.has(name));
}

export function leanCliTestEnv(env: NodeJS.ProcessEnv, platform = process.platform): NodeJS.ProcessEnv {
    const existing = envValue(env, "RUST_TEST_THREADS", platform)?.trim();
    const result = { ...env };
    if (platform === "win32") {
        for (const key of Object.keys(result)) {
            if (key.toUpperCase() === "RUST_TEST_THREADS") delete result[key];
        }
    }
    result.RUST_TEST_THREADS = existing || "4";
    return result;
}

type IdentifyLeanCompiler = (digest: string, version: string, native: boolean) => void;

function identifySelfHosted(path: string, env: NodeJS.ProcessEnv, version: string, native: boolean, identify?: IdentifyLeanCompiler) {
    const fixture = join(root, "verification/lean/tests/shared-library/src/app/input.zeo");
    const probe = spawnSync(path, ["source", fixture], { cwd: root, env, timeout: 10_000 });
    if (probe.error || probe.status !== 0 || !probe.stdout.equals(readFileSync(fixture)) || probe.stderr.length) {
        throw Error(`Expected a self-hosted Zeo compiler at ${path}`, { cause: probe.error });
    }
    const digest = createHash("sha256").update(readFileSync(path)).digest("hex");
    identify?.(digest, version, native);
    console.log(`Self-hosted Zeo SHA-256 ${digest}, Lean ${version}`);
}

function selfHostedLeanEnv(binDir: string) {
    const env = prependPath(process.env, binDir, process.platform);
    if (envValue(env, "ZEO_VERIFY_SEMANTICS", process.platform) === undefined) {
        env.ZEO_VERIFY_SEMANTICS = join(root, "verification/lean");
    }
    return env;
}

function prepareSelectedLeanCli(names: string[], zeo: string, identify?: IdentifyLeanCompiler) {
    const selected = selectCases(liveCases, names.map(name => nonempty(name, "--case")), "self-hosted Lean CLI case");
    const path = requireFile(resolve(nonempty(zeo, "--zeo")));
    const pin = readLeanPin();
    const { binDir, leanPath } = resolveLeanBin();
    const native = selected.some(name => nativeLiveCases.has(name));
    if (native) configureNativeTools();
    const env = selfHostedLeanEnv(binDir);
    for (const key of Object.keys(env)) {
        if ((process.platform === "win32" ? key.toUpperCase() : key) === "ZEO_VERIFY_TIMEOUT_MS") delete env[key];
    }
    identifySelfHosted(path, env, pin.version, native, identify);
    return () => runCases(path, liveCases, selected, { env, commit: pin.commit, version: pin.version, executable: leanPath });
}

export function prepareLeanCliTests(args: string[], identify: IdentifyLeanCompiler) {
    const { values } = parseArgs({ args, options: {
        zeo: { type: "string" }, case: { type: "string", multiple: true },
        list: { type: "boolean" }, help: { type: "boolean", short: "h" },
    } });
    const command = "mise run test:verify-lean -- --list | --zeo PATH [--case NAME ...]";
    if (values.help) {
        console.log(`Usage: ${command}`);
        return;
    }
    if (values.list) {
        if (Object.keys(values).length !== 1) throw Error("--list takes no other options");
        for (const name of selectCases(liveCases, [])) console.log(name);
        return;
    }
    if (values.zeo === undefined) throw Error(`Usage: ${command}`);
    return prepareSelectedLeanCli(values.case ?? [], values.zeo, identify);
}

export function prepareLeanVerify(args: string[], identify?: IdentifyLeanCompiler) {
    const { values } = parseArgs({
        args, options: {
            help: { type: "boolean", short: "h" }, zeo: { type: "string" },
            only: { type: "string", multiple: true }, crlf: { type: "boolean" }, case: { type: "string" },
            "self-hosted-models": { type: "boolean" },
        },
    });
    if (values.help) {
        console.log(`Usage: ${usage.verify}`);
        return;
    }
    const zeo = values.zeo === undefined ? undefined : nonempty(values.zeo, "--zeo");
    if (values.only && values.only.length > 1) throw Error("Use --only once with a comma-separated list of Lean suites");
    const suites = selectSuites(values.only?.[0]);
    const selfHostedModels = values["self-hosted-models"];
    if (selfHostedModels && (!zeo || values.case !== undefined)) {
        throw Error("Use --self-hosted-models with --zeo PATH and without --case");
    }
    if (values.case !== undefined) {
        if (zeo === undefined || values.only?.[0] !== "cli" || values.crlf) {
            throw Error("Use --case with --zeo PATH and --only cli");
        }
        return prepareSelectedLeanCli([values.case], zeo, identify);
    }
    const { binDir, lakePath } = resolveLeanBin();
    const needsCompiler = suites.some(suite => suite === "integers" || suite === "parity" || suite === "witnesses");
    const zeoPath = zeo !== undefined ? requireFile(resolve(zeo)) : needsCompiler ? requireFile(compiler()) : undefined;
    configureNativeTools();
    const env = selfHostedModels ? selfHostedLeanEnv(binDir) : prependPath(process.env, binDir, process.platform);
    const selectedCli = selfHostedModels && suites.includes("cli")
        ? prepareSelectedLeanCli([], zeoPath!, identify) : undefined;
    if (selfHostedModels && !selectedCli) identifySelfHosted(zeoPath!, env, readLeanPin().version, true, identify);
    const lakeProject = join(root, "verification/lean");
    async function step(command: string, args: string[], cwd = root, stepEnv = env) {
        const cargo = command === "cargo";
        const result = await executeTest(command, args, { cwd, env: stepEnv, format: cargo ? "cargo" : undefined });
        const invocation = [command, ...args].join(" ");
        const status = classifyResult(result);
        if (status.status === "empty") throw Error(`${invocation} ran zero tests`);
        if (status.exitCode !== 0) throw Error(`${invocation} exited with status ${status.exitCode}`);
        if (cargo && !result.counts) throw Error(`${invocation} did not report test counts`);
    }
    const steps: Record<Suite, () => Promise<void>> = {
        cli: async () => {
            if (!selectedCli) {
                return step("cargo", ["test", "--locked", "--test", "verify_cli", "--", "--ignored"], root, leanCliTestEnv(env, process.platform));
            }
            const { counts } = await selectedCli();
            if (!counts.passed || counts.failed || counts.skipped) throw Error("Incomplete self-hosted Lean CLI suite");
        },
        integers: () => step(process.execPath, ["examples/verified-integers/check.ts", "--zeo", zeoPath!]),
        parity: () => step(process.execPath, ["examples/verified-parity/qualify.ts", "--zeo", zeoPath!,
            "--out", join(root, "target", `verified-parity-${Date.now()}-${process.pid}`),
            "--lean-bin", binDir, ...(values.crlf ? ["--crlf"] : [])], root, stripLeanFromPath(env, process.platform)),
        witnesses: async () => {
            if (selfHostedModels) {
                const { modelWorkspace } = await import("../../verification/lean/model-export.ts");
                const exported = modelWorkspace("lean-export-");
                await step(process.execPath, ["verification/lean/export-comparison.ts", "--zeo", zeoPath!, "--out", exported]);
                await step(process.execPath, ["verification/lean/check.ts", "--zeo", zeoPath!, "--exported", exported,
                    "--runtime-root", root]);
                return;
            }
            await step("cargo", ["test", "--locked", "--lib", "verification::tests::generate_comparison_models", "--", "--ignored"]);
            await step(process.execPath, ["verification/lean/check.ts", "--zeo", zeoPath!, "--exported", "target/lean-export-tests"]);
        },
        laws: async () => {
            if (!selfHostedModels) {
                await step("cargo", ["test", "--locked", "--lib", "verification::tests::law_tests::generate_law_models", "--", "--ignored"]);
            }
            await step(lakePath, ["build"], lakeProject);
            await step(lakePath, ["env", process.execPath, "check-laws.ts", ...(selfHostedModels ? ["--zeo", zeoPath!] : [])], lakeProject);
        },
    };
    return async () => {
        const passed: Suite[] = [];
        const timings: { name: string; seconds: number }[] = [];
        for (const suite of suites) {
            console.log(`Running Lean suite ${suite}`);
            const start = performance.now();
            try {
                await steps[suite]();
                passed.push(suite);
            } catch (error) {
                console.error(`Lean suite ${suite} failed: ${error.message}`);
            } finally {
                timings.push({ name: suite, seconds: (performance.now() - start) / 1000 });
            }
        }
        console.log(`Lean suites passed (${passed.length}/${suites.length}): ${passed.join(", ") || "none"}`);
        return { counts: { passed: passed.length, failed: suites.length - passed.length, skipped: 0 }, timings };
    };
}

export async function main(command: string | undefined, args: string[]) {
    if (!command || command === "--help" || command === "-h") {
        return console.log(["Usage: node scripts/dev.ts lean COMMAND [OPTIONS]", ...Object.values(usage)].join("\n"));
    }
    if (!Object.hasOwn(usage, command)) throw Error(`Unknown Lean command ${command}. Run lean --help`);
    if (command === "exec") return leanExec(args);
    if (command === "verify") {
        const result = await prepareLeanVerify(args)?.();
        return result && Number(result.counts.failed > 0);
    }
    const { values } = parseArgs({
        args,
        options: {
            help: { type: "boolean", short: "h" },
            ...(command === "setup" ? { archive: { type: "string" }, force: { type: "boolean" } } as const : {}),
        },
    });
    if (values.help) return console.log(`Usage: ${usage[command as keyof typeof usage]}`);
    if (command === "setup") return setupLean({ archive: values.archive, force: values.force });
    const lean = resolveLeanBin();
    if (command === "bin") return console.log(lean.binDir);
    printLean(lean);
}
