import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync } from "node:fs";
import { constants as osConstants, cpus, machine, release, type } from "node:os";
import { basename, dirname, extname, join, relative, sep } from "node:path";
import type { Dirent } from "node:fs";

export { benchmarkRoot as root } from "./paths.ts";
const windows = process.platform === "win32";
const signals = osConstants.signals;
export const now = () => performance.now() / 1000;
let interrupt: AbortController | undefined;

export type CommandResult = {
    exit: number | null;
    seconds: number;
    stdout: string;
    stderr: string;
    launch_error?: string;
    timeout?: true;
    interrupted?: true;
    launch_seconds?: number;
    origin_to_launch_seconds?: number | null;
    command?: string[];
    timings?: unknown;
};

export const maxBuffer = 64 * 1024 * 1024;
type CommandOptions = { cwd?: string; recordInterrupt?: boolean };

export function command(args: string[], timeout = 300, env?: NodeJS.ProcessEnv, origin?: number,
    options: CommandOptions = {}): Promise<CommandResult> {
    const signal = interrupt?.signal;
    signal?.throwIfAborted();
    const started = now();
    return new Promise((resolve, reject) => {
        const launchFailure = (error: unknown): CommandResult => {
            const message = String(error);
            return { exit: null, launch_error: message, seconds: now() - started, stdout: "", stderr: message };
        };
        let child;
        try {
            child = spawn(args[0], args.slice(1), {
                env, cwd: options.cwd, detached: !windows, stdio: ["ignore", "pipe", "pipe"], windowsHide: true,
            });
        } catch (error) {
            resolve(launchFailure(error));
            return;
        }
        const launched = now();
        const out: Buffer[] = [], err: Buffer[] = [];
        let launchError: string | undefined, timedOut = false;
        let captured = 0;
        const killTree = () => terminateChild(child);
        const capture = (chunks: Buffer[]) => (chunk: Buffer) => {
            captured += chunk.length;
            if (captured <= maxBuffer) chunks.push(chunk);
            else if (!launchError) {
                launchError = `command output exceeded ${maxBuffer} bytes`;
                killTree();
            }
        };
        child.stdout.on("data", capture(out));
        child.stderr.on("data", capture(err));
        const timer = Number.isFinite(timeout) ? setTimeout(() => {
            timedOut = true;
            killTree();
        }, Math.min(timeout * 1000, 2 ** 31 - 1)) : undefined;
        signal?.addEventListener("abort", killTree, { once: true });
        child.once("error", error => { launchError = String(error); });
        child.once("close", (exit, exitSignal) => {
            clearTimeout(timer);
            signal?.removeEventListener("abort", killTree);
            if (signal?.aborted && !options.recordInterrupt) {
                reject(signal.reason);
                return;
            }
            const result = {
                exit, seconds: now() - started, stdout: Buffer.concat(out).toString("utf8"),
                stderr: Buffer.concat(err).toString("utf8"),
            };
            if (signal?.aborted) {
                resolve({ ...result, interrupted: true });
            } else if (launchError !== undefined) {
                resolve({ ...result, exit: null, launch_error: launchError, stderr: launchError });
            } else if (timedOut) {
                resolve({ ...result, exit: null, timeout: true });
            } else {
                const signalNumber = exitSignal ? signals[exitSignal] : undefined;
                resolve({
                    ...result, exit: signalNumber ? -signalNumber : result.exit,
                    launch_seconds: launched - started, origin_to_launch_seconds: origin === undefined ? null : launched - origin,
                });
            }
        });
    });
}

export function terminateChild(child: ReturnType<typeof spawn>): void {
    if (!child.pid) return;
    if (windows) {
        const result = spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
            stdio: "ignore", windowsHide: true, timeout: 5_000, maxBuffer,
        });
        if (result.error || result.status !== 0) child.kill();
    } else {
        try {
            process.kill(-child.pid, "SIGKILL");
        } catch (error) {
            if ((error as NodeJS.ErrnoException).code !== "ESRCH") throw error;
        }
    }
}

export function benchmarkSignal(): AbortSignal | undefined {
    return interrupt?.signal;
}

export const sha256 = (data: Buffer | string) => createHash("sha256").update(data).digest("hex");
export const digest = (path: string) => sha256(readFileSync(path));
export const readJson = <T>(path: string): T => JSON.parse(readFileSync(path, "utf8"));
export const utc = () => new Date().toISOString().replace(/\.\d{3}Z$/, "Z");

export function newDirectory(path: string): void {
    mkdirSync(dirname(path), { recursive: true });
    mkdirSync(path);
}

export function files(directory: string, exclude?: (entry: Dirent) => boolean): string[] {
    if (!existsSync(directory)) return [];
    return readdirSync(directory, { withFileTypes: true }).sort((a, b) => a.name < b.name ? -1 : Number(a.name > b.name))
        .flatMap(entry => {
            if (exclude?.(entry)) return [];
            const path = join(directory, entry.name);
            if (entry.isDirectory()) return files(path, exclude);
            return entry.isFile() || (entry.isSymbolicLink() && statSync(path, { throwIfNoEntry: false })?.isFile())
                ? [path] : [];
        });
}

export const relativePath = (base: string, path: string) => relative(base, path).split(sep).join("/");

export function lineCount(text: string): number {
    if (!text) return 0;
    const lines = text.split(/\r\n|[\r\n]/);
    return lines.length - Number(lines.at(-1) === "");
}

export function sourceScale(fixture: string) {
    const paths = files(fixture).filter(path => extname(path) === ".zeo");
    return {
        files: paths.length, lines: paths.reduce((lines, path) => lines + lineCount(readFileSync(path, "utf8")), 0),
        modules: new Set(paths.map(path => dirname(path))).size,
        sha256: Object.fromEntries(paths.map(path => [relativePath(fixture, path), digest(path)])),
    };
}

export function median(values: number[]): number | null {
    if (!values.length) return null;
    const sorted = values.toSorted((a, b) => a - b);
    const middle = Math.floor(sorted.length / 2);
    return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

export const nativeCompiler = () => process.env.CC ?? (windows ? "cl" : "cc");
export const msvcStyle = (compiler: string) => ["cl", "clang-cl"].includes(basename(compiler, extname(compiler)).toLowerCase());

export async function environment(compiler: string, notes: string) {
    const cc = nativeCompiler();
    const identity = {
        platform: `${type()}-${release()}-${machine()}`, machine: machine(),
        logical_cpus: cpus().length || null, compiler, compiler_sha256: digest(compiler), notes, cc,
        environment: Object.fromEntries(["CL", "_CL_", "CFLAGS", "INCLUDE", "LIB"].map(key => [key, process.env[key] ?? null])),
    };
    if (windows) {
        const query = "@{cpu=(Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors); ram=(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory; disks=(Get-PhysicalDisk | Select-Object FriendlyName,MediaType,BusType,Size); volume=(Get-Volume -DriveLetter C | Select-Object FileSystemType,Size,SizeRemaining); power=(powercfg /getactivescheme)} | ConvertTo-Json -Depth 4";
        return {
            ...identity, host: await command(["powershell", "-NoProfile", "-Command", query]),
            native_version: await command([cc, "/Bv"]),
        };
    }
    return {
        ...identity, native_version: await command([cc, "--version"]),
        host: {
            cpu: await command(["lscpu", "--json"]),
            disks: await command(["lsblk", "--json", "-o", "NAME,MODEL,ROTA,SIZE,TRAN"]),
            filesystem: await command(["df", "-T", process.cwd()]),
            ram: existsSync("/proc/meminfo") ? readFileSync("/proc/meminfo", "utf8") : null,
            power: "unavailable; operator must describe in notes",
        },
    };
}

export async function build(compiler: string, source: string, output: string, cache: string,
    profile: string, timeout: number, linkInputs: string[] = [], timings = true, execute = command): Promise<CommandResult> {
    const args = [compiler, "build", source, "-o", output, "--cache-dir", cache, "--profile", profile,
        "--runtime-checks", "on", "--explain"];
    if (timings) args.push("--timings");
    for (const path of linkInputs) args.push("--link-input", path);
    const result = await execute(args, timeout);
    result.command = args;
    for (const line of result.stderr.split(/\r?\n/)) {
        if (line.startsWith('{"')) {
            const value = JSON.parse(line);
            if (value.kind === "zeo.timings.v1") result.timings = value;
        }
    }
    return result;
}

type Option = { type: "boolean" } | {
    type: "string"; default?: string; multiple?: true; validate?: (value: string, name: string) => void;
};

export class UsageError extends Error {}

export function integer(value: string): number {
    if (!/^[+-]?\d+$/.test(value.trim()) || !Number.isSafeInteger(Number(value))) {
        throw new UsageError(`invalid integer: ${value}`);
    }
    return Number(value);
}

export function cli(usage: string, options: Record<string, Option>, allowPositionals = false, argv = process.argv.slice(2)) {
    const values: Record<string, string | undefined> = Object.create(null);
    const lists: Record<string, string[] | undefined> = Object.create(null);
    const flags = new Set<string>();
    const positionals: string[] = [];
    for (const [name, option] of Object.entries(options)) {
        if (option.type === "string") values[name] = option.default;
    }
    let positionalOnly = false;
    const looksLikeOption = (argument: string) => argument.startsWith("-") && !/^-\d+$/.test(argument);
    for (let index = 0; index < argv.length; index++) {
        const argument = argv[index];
        if (!positionalOnly && argument === "--") {
            positionalOnly = true;
            continue;
        }
        if (!positionalOnly && ["-h", "--help"].includes(argument)) {
            console.log(`Usage: node benchmarks/${usage}`);
            return null;
        }
        if (positionalOnly || !looksLikeOption(argument)) {
            if (!allowPositionals) throw new UsageError(`unexpected argument: ${argument}`);
            positionals.push(argument);
            continue;
        }
        const equal = argument.indexOf("=");
        const flag = equal === -1 ? argument : argument.slice(0, equal);
        const name = flag.slice(2);
        if (!flag.startsWith("--") || !Object.hasOwn(options, name)) throw new UsageError(`unknown option: ${flag}`);
        const option = options[name];
        const inline = equal === -1 ? undefined : argument.slice(equal + 1);
        if (option.type === "boolean") {
            if (inline !== undefined) throw new UsageError(`${flag} takes no value`);
            flags.add(name);
            continue;
        }
        const items = inline === undefined ? [] : [inline];
        while (argv[index + 1] !== undefined && !looksLikeOption(argv[index + 1]) && (items.length === 0 || option.multiple)) {
            items.push(argv[++index]);
        }
        if (!items.length) throw new UsageError(`${flag} requires a value`);
        if (items.includes("")) throw new UsageError(`${flag} requires a nonempty value`);
        for (const item of items) option.validate?.(item, name);
        values[name] = items[0];
        lists[name] = items;
    }
    return {
        values, flags, positionals,
        list: (name: string, fallback: string[] = []) => lists[name] ?? fallback,
        required(name: string) {
            const value = values[name];
            if (value === undefined) throw new UsageError(`--${name} is required`);
            return value;
        },
    };
}

export async function runCli(isMain: boolean, main: () => Promise<number>): Promise<void> {
    if (!isMain) return;
    const controller = new AbortController();
    interrupt = controller;
    const interrupted = () => controller.abort(new Error("benchmark interrupted"));
    const message = (value: unknown) => { if (value === "benchmark-interrupt") interrupted(); };
    process.on("SIGINT", interrupted);
    if (process.connected) process.on("message", message);
    try {
        process.exitCode = await main();
    } catch (error) {
        if (!controller.signal.aborted) console.error(error instanceof Error ? error.message : error);
        process.exitCode = error instanceof UsageError ? 2 : 1;
    } finally {
        if (controller.signal.aborted) process.exitCode = 130;
        process.off("SIGINT", interrupted);
        process.off("message", message);
        if (process.connected) process.disconnect?.();
        interrupt = undefined;
    }
}
