import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
    accessSync, constants, copyFileSync, lstatSync, mkdirSync, mkdtempSync,
    readFileSync, readdirSync, rmSync, statSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { parseArgs } from "node:util";
import { parse } from "smol-toml";

export const ROOT = resolve(import.meta.dirname, "../..");
export const SCRIPTS = dirname(import.meta.dirname);
export const WINDOWS = process.platform === "win32";
export const EXE = WINDOWS ? ".exe" : "";
export type Inventory = Record<string, string>;
export type Env = NodeJS.ProcessEnv;

export function require(condition: unknown, message: string): asserts condition {
    if (!condition) throw Error(message);
}

export const read = (path: string) => readFileSync(path, "utf8");
export const bytes = readFileSync;
export const write = writeFileSync;
export const sha = (data: Buffer | string) => createHash("sha256").update(data).digest("hex");
export const digest = (path: string) => sha(bytes(path));
export const json = <T>(path: string): T => JSON.parse(read(path));

export function sortedJson(value: unknown, indent?: number) {
    // Sort during serialization, including property names that look like integers.
    function encode(item: unknown, depth: number): string {
        if (!item || typeof item !== "object") return JSON.stringify(item);
        const list = Array.isArray(item);
        const pieces = list ? item.map(value => encode(value, depth + 1))
            : Object.entries(item).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)
                .map(([key, value]) => JSON.stringify(key) + (indent ? ": " : ":") + encode(value, depth + 1));
        const [open, close] = list ? ["[", "]"] : ["{", "}"];
        if (!indent || !pieces.length) return open + pieces.join(",") + close;
        const pad = " ".repeat(indent * depth);
        const next = pad + " ".repeat(indent);
        return open + "\n" + next + pieces.join(",\n" + next) + "\n" + pad + close;
    }
    return encode(value, 0);
}

export const save = (path: string, value: unknown) => write(path, JSON.stringify(value, null, 2) + "\n");
export const saveSorted = (path: string, value: unknown) => write(path, sortedJson(value, 2) + "\n");
export const normalized = (data: Buffer) => Buffer.from(data.toString("latin1").replaceAll("\r\n", "\n"), "latin1");

export interface PackageManifest {
    package: { "source-root": string };
    c?: Record<string, { sources?: string[] }>;
    "common-sources"?: string[];
    "native-sources"?: string[];
    "native-assets": Record<string, { "link-inputs": string[] }>;
}

export interface LockedPackage {
    name: string;
    id: string;
    version: string;
    source: string;
    path?: string;
    "content-hash": string;
}

export const toml = <T>(path: string) => parse(read(path)) as unknown as T;
export type Lock = { root: string; packages: LockedPackage[] };
export const mkdir = (path: string) => mkdirSync(path);
export const parents = (path: string) => mkdirSync(path, { recursive: true });
export const isFile = (path: string) => statSync(path, { throwIfNoEntry: false })?.isFile() ?? false;
export const copy = copyFileSync;

export function within(root: string, path: string) {
    const rel = relative(root, path);
    return !isAbsolute(rel) && rel !== ".." && !rel.startsWith(".." + sep);
}

export function walk(root: string, visit: (name: string, directory: boolean) => boolean | void, prefix = "") {
    require(!lstatSync(root).isSymbolicLink(), "Unexpected link: " + root);
    for (const base of readdirSync(root).sort()) {
        const name = prefix + base;
        const stat = lstatSync(join(root, base));
        require(!stat.isSymbolicLink(), "Unexpected link: " + name);
        require(stat.isDirectory() || stat.isFile(), "Unexpected input type: " + name);
        if (visit(name, stat.isDirectory()) !== false && stat.isDirectory()) {
            walk(join(root, base), visit, name + "/");
        }
    }
}

export function match(actual: Inventory, expected: Inventory) {
    for (const name of Object.keys(expected).sort()) {
        require(Object.hasOwn(actual, name), "Missing required input: " + name);
        require(actual[name] === expected[name], "Altered required input: " + name);
    }
    for (const name of Object.keys(actual).sort()) require(Object.hasOwn(expected, name), "Unexpected input: " + name);
}

export function same(actual: unknown, expected: unknown) {
    return sortedJson(actual) === sortedJson(expected);
}

export function withTemp<T>(prefix: string, action: (dir: string) => T, base = tmpdir()): T {
    const dir = mkdtempSync(join(base, prefix));
    try {
        return action(dir);
    } finally {
        rmSync(dir, { recursive: true, force: true });
    }
}

export function which(name: string, path = process.env.PATH ?? "") {
    const extensions = WINDOWS && !/\.(exe|cmd|bat|com)$/i.test(name)
        ? (process.env.PATHEXT ?? ".COM;.EXE;.BAT;.CMD").split(";")
        : [""];
    const dirs = /[/\\]/.test(name) ? [""] : path.split(delimiter);
    for (const dir of dirs) {
        for (const ext of extensions) {
            const candidate = resolve(dir, name + ext);
            if (!isFile(candidate)) continue;
            try {
                accessSync(candidate, constants.X_OK);
                return candidate;
            } catch {
                // Continue searching the supplied PATH.
            }
        }
    }
}

export type RunOptions = { cwd: string; env?: Env; codes?: number[]; timeout?: number; input?: Buffer | string };

export function capture([program, ...args]: string[], options: RunOptions) {
    return spawnSync(program, args, {
        cwd: options.cwd, env: options.env, input: options.input,
        stdio: [options.input === undefined ? "ignore" : "pipe", "pipe", "pipe"],
        timeout: (options.timeout ?? 300) * 1000, maxBuffer: 256 * 1024 * 1024, windowsHide: true,
    });
}

export function checked(argv: string[], options: RunOptions) {
    const result = capture(argv, options);
    require(!result.error && (options.codes ?? [0]).includes(result.status!),
        `Command failed (${result.error?.message ?? result.status}): ${argv.join(" ")}\n--- stdout ---\n${result.stdout ?? ""}\n--- stderr ---\n${result.stderr ?? ""}`);
    return result.stdout;
}

export class Evidence {
    directory: string;

    constructor(directory: string) {
        this.directory = directory;
        mkdir(directory);
    }

    record(name: string, value: unknown) {
        save(join(this.directory, name + ".json"), value);
    }

    run(name: string, command: string[], options: RunOptions) {
        console.log(name);
        const result = capture(command, options);
        write(join(this.directory, name + ".stdout"), result.stdout ?? Buffer.alloc(0));
        write(join(this.directory, name + ".stderr"), result.stderr ?? Buffer.alloc(0));
        const cwd = options.cwd;
        if (result.error) {
            this.record(name, { command, cwd, timeout: options.timeout ?? 300, error: result.error.message });
            throw Error(`${name} failed: ${result.error.message}. See ${this.directory}`);
        }
        this.record(name, { command, cwd, exit: result.status });
        require((options.codes ?? [0]).includes(result.status!), `${name} exited ${result.status}. See ${this.directory}`);
        return { stdout: result.stdout, stderr: result.stderr };
    }
}

export function command<T extends string>(
    args: string[], required: readonly T[], optional: string[] = [], switches: string[] = [],
) {
    const options = Object.fromEntries([
        ...[...required, ...optional].map(name => [name, { type: "string" } as const]),
        ...switches.map(name => [name, { type: "boolean" } as const]),
    ]);
    const { values } = parseArgs({ args, options });
    const parsed = values as Record<string, string | boolean | undefined>;
    for (const key of required) require(parsed[key], "Required option: --" + key);
    return parsed as Record<T, string> & Record<string, string | boolean | undefined>;
}

export function jobs(value: unknown, fallback: number) {
    if (value === undefined) return fallback;
    require(typeof value === "string" && /^\d+$/.test(value) && Number.isSafeInteger(Number(value)) && Number(value) > 0,
        "--jobs must be a positive integer");
    return Number(value);
}

export function entry(name: string, usage: string, action: (args: string[]) => void) {
    return (args: string[]) => {
        if (args.includes("--help") || args.includes("-h")) {
            console.log(`Usage: ${name} ${usage}`);
            return 0;
        }
        try {
            action(args);
            return 0;
        } catch (error) {
            console.error(error instanceof Error ? error.message : error);
            return 1;
        }
    };
}

export function direct(meta: ImportMeta, main: (args: string[]) => number | Promise<number>) {
    if (meta.main) Promise.resolve(main(process.argv.slice(2))).then(code => { process.exitCode = code; }, error => {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    });
}

export function assertNewDirectory(path: string) {
    parents(dirname(path));
    mkdir(path);
}
