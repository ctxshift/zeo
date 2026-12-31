import { createHash } from "node:crypto";
import { closeSync, lstatSync, openSync, readFileSync, readSync, readdirSync, realpathSync, writeFileSync, type Stats } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { isDeepStrictEqual, parseArgs, type ParseArgsConfig } from "node:util";

export const ROOT = resolve(import.meta.dirname, "../..");
export const windows = process.platform === "win32";
export const system = new Map([["win32", "Windows"], ["linux", "Linux"], ["darwin", "Darwin"]])
    .get(process.platform) ?? process.platform;
export const machine = process.arch === "x64" ? (windows ? "AMD64" : "x86_64")
    : process.arch === "arm64" && process.platform === "linux" ? "aarch64" : process.arch;

export const SOURCE = Buffer.from("fn main() -> i32 { return 42; }\n");
export const LSP_INITIALIZE = { jsonrpc: "2.0", id: 1, method: "initialize", params: { capabilities: {} } };
export const LSP_INITIALIZED = { jsonrpc: "2.0", method: "initialized", params: {} };
export const LSP_EXIT = { jsonrpc: "2.0", method: "exit", params: null };
export const LSP_SHUTDOWN_MIN = 1024;
export const RUST_TAG = "v0.3.5";
export const RUST_ARCHIVES = {
    "linux-arm64": "101153efcd2d713b0481a33d78f10e7db892b83831a0a5383562d25f2f6c51bd",
    "linux-x64": "8b8cc70d1038ac9b0949cb1ae689ea0f9002af063138e74a38c4eade18cf412a",
    "macos-arm64": "3e67e6dcf54822c115eb0a6988c110004acb85fc92989c94f2ff1ddbff32eef6",
    "windows-arm64": "5d60aece7995e959070f06656df83f2f601173a719e8bb6896fe1d04dd2b7444",
    "windows-x64": "5ce4e37824ae97016a899cec976b92ed1f2c96891280b71383f10f3c1bff2f8b",
};

export type Host = keyof typeof RUST_ARCHIVES;
export const HOSTS: Record<Host, [system: string, machines: string[], network: string]> = {
    "linux-arm64": ["Linux", ["aarch64", "arm64"], "linux-private-network-namespace"],
    "linux-x64": ["Linux", ["x86_64", "amd64"], "linux-private-network-namespace"],
    "macos-arm64": ["Darwin", ["arm64"], "macos-seatbelt-deny-network"],
    "windows-arm64": ["Windows", ["arm64", "aarch64"], "disconnected-windows-guest"],
    "windows-x64": ["Windows", ["amd64", "x86_64"], "disconnected-windows-guest"],
};
export const WINDOWS_HOSTED = "hosted-windows-wfp-user";
export const STAGES = ["candidate", "rust", "reactivated"] as const;
export const PARITY_CHECKS = ["positive", "negative", "runtime", "interop", "verification",
    "source-tools", "editor", "sdk", "self-build-performance"] as const;

export function require(condition: unknown, reason: string): asserts condition {
    if (!condition) throw Error(reason);
}

export const equal = isDeepStrictEqual;
export const own = Object.hasOwn;
export const isObject = (v: unknown): v is Record<string, unknown> =>
    typeof v === "object" && v !== null && !Array.isArray(v) && !(v instanceof JsonFloat);
export const subset = <T>(values: Iterable<T>, superset: Iterable<T>) => new Set(values).isSubsetOf(new Set(superset));
export const keysAre = (record: object, expected: Iterable<string>) => equal(new Set(Object.keys(record)), new Set(expected));
export const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);
export const errorCode = (error: unknown) => error instanceof Error && "code" in error ? error.code : undefined;
export const escapeRegex = (value: string) => value.replace(/[.*+?^\u0024{}()|[\]\\]/g, "\\$&");
export const fullMatch = (pattern: RegExp, value: unknown) => typeof value === "string"
    && new RegExp("^(?:" + pattern.source + ")(?![\\s\\S])", pattern.flags).test(value);
export const hex = (value: unknown, size = 64): value is string =>
    typeof value === "string" && value.length === size && !/[^0-9a-f]/.test(value);

export function sha(path: string): string {
    const hash = createHash("sha256");
    const fd = openSync(path, "r");
    try {
        const block = Buffer.allocUnsafe(1024 * 1024);
        for (let read = readSync(fd, block); read > 0; read = readSync(fd, block)) {
            hash.update(block.subarray(0, read));
        }
        return hash.digest("hex");
    } finally {
        closeSync(fd);
    }
}

export const shaBytes = (data: string | Buffer) => createHash("sha256").update(data).digest("hex");

export function authenticate(path: string, expected: unknown) {
    require(hex(expected) && sha(path) === expected, basename(path) + ": SHA-256 mismatch");
}

export const utf8 = (data: Buffer) => new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(data);
export function readText(path: string, lossy = false): string {
    const data = readFileSync(path);
    return (lossy ? data.toString("utf8") : utf8(data)).replace(/\r\n?/g, "\n");
}
export function lines(text: string): string[] {
    return text ? text.split(/\r\n|[\n\r\v\f\x1c-\x1e\x85\u2028\u2029]/).slice(0, /[\n\r\v\f\x1c-\x1e\x85\u2028\u2029]$/.test(text) ? -1 : undefined) : [];
}

// Keep the JSON integer/float distinction for typed evidence fields and canonical comparisons.
class JsonFloat extends Number {}

export function parseJson(raw: string | Buffer): any {
    const source = typeof raw === "string" ? raw : utf8(raw).replace(/^\uFEFF/, "");
    const token = /[ \t\r\n]*("(?:[^"\\\x00-\x1f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null|[{}\[\],:])/y;
    let offset = 0;
    const next = () => {
        token.lastIndex = offset;
        const match = token.exec(source);
        require(match, "invalid JSON at offset " + offset);
        offset = token.lastIndex;
        return match[1];
    };
    function value(part: string): unknown {
        if (part === "[") {
            const items: unknown[] = [];
            let item = next();
            if (item === "]") return items;
            for (;;) {
                items.push(value(item));
                const separator = next();
                if (separator === "]") return items;
                require(separator === ",", "invalid JSON array");
                item = next();
            }
        }
        if (part === "{") {
            const entries = new Map<string, unknown>();
            let key = next();
            if (key === "}") return {};
            for (;;) {
                require(key.startsWith('"'), "invalid JSON object key");
                const name: string = JSON.parse(key);
                require(!entries.has(name), "duplicate evidence key " + name);
                require(next() === ":", "invalid JSON object");
                entries.set(name, value(next()));
                const separator = next();
                if (separator === "}") return Object.fromEntries(entries);
                require(separator === ",", "invalid JSON object");
                key = next();
            }
        }
        require(!"{}[],:".includes(part), "invalid JSON value");
        const parsed = JSON.parse(part);
        if (typeof parsed === "number" && /[.eE]/.test(part)) return new JsonFloat(parsed);
        if (typeof parsed === "number" && !Number.isSafeInteger(parsed)) return BigInt(part);
        return Object.is(parsed, -0) ? 0 : parsed;
    }
    const result = value(next());
    require(/^[ \t\r\n]*$/.test(source.slice(offset)), "unexpected JSON suffix");
    return result;
}

export const integer = (v: unknown) => typeof v === "bigint" || Number.isInteger(v);
export const numeric = (v: unknown) => typeof v === "number" || typeof v === "bigint" || v instanceof JsonFloat;

export function jsonBytes(document: unknown, { sorted = false, compact = false } = {}): Buffer {
    const quote = (v: string) => JSON.stringify(v).replace(/[\x7f-\uffff]/g,
        c => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
    const indent = (depth: number) => "  ".repeat(depth);
    const encode = (value: unknown, depth: number): string => {
        if (typeof value === "string") return quote(value);
        if (typeof value === "bigint") return String(value);
        if (value instanceof JsonFloat) {
            const number = Number(value);
            if (!Number.isFinite(number)) return number < 0 ? "-Infinity" : "Infinity";
            if (Object.is(number, -0)) return "-0.0";
            const absolute = Math.abs(number);
            if (absolute !== 0 && (absolute < 0.0001 || absolute >= 1e16)) {
                return number.toExponential().replace(/e([+-])(\d)$/, "e$10$2");
            }
            return Number.isInteger(number) ? String(number) + ".0" : String(number);
        }
        const array = Array.isArray(value);
        if (!array && !isObject(value)) return JSON.stringify(value);
        const key = isObject(value) ? Object.keys(value) : [];
        if (sorted) key.sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
        const entries = array ? value.map(item => encode(item, depth + 1)) :
            key.map(name => quote(name) + (compact ? ":" : ": ") + encode(value[name], depth + 1));
        const open = array ? "[" : "{";
        const close = array ? "]" : "}";
        if (!entries.length || compact) return open + entries.join(",") + close;
        return open + "\n" + indent(depth + 1) + entries.join(",\n" + indent(depth + 1)) + "\n" + indent(depth) + close;
    };
    return Buffer.from(encode(document, 0) + (compact ? "" : "\n"));
}

export function readJson(path: string): any {
    const document = parseJson(readFileSync(path));
    require(isObject(document), basename(path) + ": expected JSON object");
    return document;
}

export function readFields(path: string, nonempty = false): Record<string, string> {
    const fields = new Map<string, string>();
    for (const line of lines(readText(path))) {
        const equal = line.indexOf("=");
        const key = line.slice(0, equal);
        const value = line.slice(equal + 1);
        require(equal >= 0 && (!nonempty || (key && value)) && !fields.has(key), "Invalid receipt line in " + basename(path));
        fields.set(key, value);
    }
    return Object.fromEntries(fields);
}

export function pinnedRustName(host: Host): string {
    return "zeo-" + RUST_TAG + "-" + host + (host.startsWith("windows-") ? ".zip" : ".tar.gz");
}

export function requireCandidate(receipt: Record<string, string>, host: Host, revision: string, archiveSha: string) {
    require(receipt.host === host && receipt.revision === revision && receipt.source_archive_sha256 === archiveSha,
        "installer candidate mismatch");
    for (const key of ["stage0_archive_sha256", "compiler_lock_sha256", "fixed_point_sha256",
        "stage0_sha256", "bridge_sha256", "stage1_sha256", "stage2_sha256"]) {
        require(hex(receipt[key]), "invalid installer digest " + key);
    }
}

export function* walk(root: string, exclude?: string): Generator<[string, Stats]> {
    for (const name of readdirSync(root).sort()) {
        const path = join(root, name);
        if (path === exclude) continue;
        const info = lstatSync(path);
        yield [path, info];
        if (info.isDirectory()) yield* walk(path, exclude);
    }
}

export const posixRelative = (root: string, path: string) => relative(root, path).split(sep).join("/");

export function resolvedOutput(path: string): string {
    const absolute = resolve(path);
    try {
        return realpathSync.native(absolute);
    } catch (error) {
        if (errorCode(error) !== "ENOENT" || absolute === dirname(absolute)) throw error;
        return join(resolvedOutput(dirname(absolute)), basename(absolute));
    }
}

export function isWithin(directory: string, path: string): boolean {
    const tail = relative(directory, path);
    return tail !== ".." && !tail.startsWith(".." + sep) && !isAbsolute(tail);
}

export function writeJson(path: string, document: unknown) {
    writeFileSync(path, jsonBytes(document, { sorted: true }), { flag: "wx" });
}

export function cliOptions(args: string[], usage: string, required: string[], optional: string[] = []) {
    const options: ParseArgsConfig["options"] = Object.fromEntries([...required, ...optional].map(key => [key, { type: "string" }]));
    options.help = { type: "boolean", short: "h" };
    const { values } = parseArgs({ args, options });
    if (values.help) {
        console.log(usage + " " + [...required.map(key => "--" + key + " VALUE"),
            ...optional.map(key => "[--" + key + " VALUE]")].join(" "));
        return null;
    }
    require(required.every(key => values[key] !== undefined), "required options: " + required.map(key => "--" + key).join(", "));
    return Object.fromEntries(Object.entries(values).filter((entry): entry is [string, string] => typeof entry[1] === "string"));
}

export function lspShutdown(id: unknown) {
    require(typeof id === "number" && Number.isInteger(id) && id >= LSP_SHUTDOWN_MIN && id <= 0x7fffffff,
        "invalid LSP shutdown request ID");
    return { jsonrpc: "2.0", id, method: "shutdown", params: null };
}

// A partial frame leaves the buffer untouched until the caller receives more data.
export function readLspFrame(data: Buffer, eof = false): { message: any; size: number } | undefined {
    if (!data.length) return;
    const headers = new Map<string, string>();
    let offset = 0;
    for (let index = 0; index < 16; index++) {
        const newline = data.indexOf(10, offset);
        if (newline === -1 && !eof && data.length - offset < 8192) return;
        require(newline > offset && data[newline - 1] === 13 && newline + 1 - offset <= 8192,
            "invalid or truncated LSP header");
        const line = data.toString("latin1", offset, newline - 1);
        offset = newline + 1;
        if (!line) {
            const length = headers.get("content-length");
            require(fullMatch(/[0-9]{1,7}/, length) && Number(length) > 0 && Number(length) <= 1024 * 1024,
                "invalid or oversized LSP frame");
            const size = offset + Number(length);
            if (data.length < size && !eof) return;
            require(data.length >= size, "truncated LSP response body");
            const message = parseJson(utf8(data.subarray(offset, size)));
            require(isObject(message), "LSP response is not an object");
            return { message, size };
        }
        const colon = line.indexOf(":");
        const key = line.slice(0, colon).toLowerCase();
        require(colon >= 0 && !headers.has(key), "invalid or duplicate LSP header");
        headers.set(key, line.slice(colon + 1).replace(/^[ \t\r\n\v\f]+|[ \t\r\n\v\f]+$/g, ""));
    }
    throw Error("too many LSP headers");
}

export function lspReply(message: any, id: number, version: string) {
    require(message.jsonrpc === "2.0" && Number.isInteger(message.id) && message.id === id && !own(message, "error"),
        "unexpected LSP reply to request " + id);
    if (id === 1) {
        require(equal(message.result?.serverInfo, { name: "zeo-lsp", version })
            && isObject(message.result?.capabilities), "unexpected LSP identity or capabilities");
    } else {
        require(message.result === null, "unexpected LSP shutdown result");
    }
}

export function sourceLspVersion(readSource: (path: string) => Buffer): string {
    // Older candidates declared VERSION in the server. Newer builds share
    // the compiler's identity. Always read from the candidate under review.
    const server = readSource("compiler/src/lsp/server.zeo").toString("latin1");
    const shared = server.includes("build_identity.VERSION");
    const source = shared ? readSource("compiler/src/build_identity/build_identity.zeo").toString("latin1") : server;
    const matches = [...source.matchAll(/^(pub )?const VERSION: Text = "([0-9]+\.[0-9]+\.[0-9]+(?:[-+][\w.+-]+)?)";\r?$/gm)];
    require(matches.length === 1 && Boolean(matches[0][1]) === shared, "candidate source has no unique LSP version");
    return matches[0][2];
}
