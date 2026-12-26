import {
    closeSync, fstatSync, lstatSync, openSync, readFileSync, readSync, realpathSync, statSync,
} from "node:fs";
import { isAbsolute, join, relative, sep, win32 } from "node:path";
import { parseArgs } from "node:util";

const namespace = "wasi_snapshot_preview1";
const i32 = 0x7f;
const i64 = 0x7e;
const signatures = new Map([
    ["path_open", [i32, i32, i32, i32, i32, i64, i64, i32, i32]],
    ["fd_read", [i32, i32, i32, i32]],
    ["fd_close", [i32]],
]);

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
type Request = "required" | "optional";
const manifestError = 'manifest must specify assets = "required" or "optional"';

function tomlString(token: string, multiline: boolean): string {
    const delimiter = multiline ? 3 : 1;
    let value = token.slice(delimiter, -delimiter);
    if (multiline) value = value.replace(/^\n/, "");
    if (token[0] === "'") return value;
    return value.replace(/\\(?:[ \t]*\n[ \t\n]*|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|[\s\S]|$)/g, escape => {
        if (multiline && escape.includes("\n")) return "";
        if (/^\\(?:u.{4}|U.{8})$/.test(escape)) {
            const code = Number.parseInt(escape.slice(2), 16);
            if (code <= 0x10ffff && (code < 0xd800 || code > 0xdfff)) {
                return String.fromCodePoint(code);
            }
        }
        // The request key and values contain only lowercase ASCII letters.
        // Any other TOML escape either produces a different value or is invalid.
        return "\0";
    });
}

export function readRequest(path: string): Request {
    const text = utf8.decode(readFileSync(path)).replaceAll("\r\n", "\n");
    const blankLines = /^(?:[ \t]*(?:#[^\n]*)?\n)*/.exec(text)![0].length;
    const key = /^[ \t]*(assets|"(?:[^"\\\n]|\\[^\n])*"|'[^'\n]*')[ \t]*=[ \t]*/
        .exec(text.slice(blankLines));
    const rest = key ? text.slice(blankLines + key[0].length) : "";
    const multiline = rest.startsWith('"""') || rest.startsWith("'''");
    const value = multiline
        ? /^(?:"""(?:[^"\\]|"{1,2}(?!")|\\[\s\S])*?"""|'''[\s\S]*?''')/.exec(rest)
        : /^(?:"(?:[^"\\\n]|\\[^\n])*"|'[^'\n]*')/.exec(rest);
    if (/[\x00-\x08\x0b-\x1f\x7f]/.test(text) || !key
        || (key[1] !== "assets" && tomlString(key[1], false) !== "assets")
        || !value || !/^[ \t]*(?:#[^\n]*)?(?:\n[ \t]*(?:#[^\n]*)?)*$/.test(rest.slice(value[0].length))) {
        throw new Error(manifestError);
    }
    const request = tomlString(value[0], multiline);
    if (request !== "required" && request !== "optional") {
        throw new Error(manifestError);
    }
    return request;
}

class Reader {
    readonly bytes: Uint8Array;
    offset = 0;

    constructor(bytes: Uint8Array) {
        this.bytes = bytes;
    }

    take(length: number): Uint8Array {
        if (length > this.bytes.length - this.offset) throw new Error("truncated core Wasm section");
        const span = this.bytes.subarray(this.offset, this.offset + length);
        this.offset += length;
        return span;
    }

    byte(): number {
        return this.take(1)[0];
    }

    u32(): number {
        let value = 0;
        for (let shift = 0; shift <= 28; shift += 7) {
            const byte = this.byte();
            if (shift === 28 && byte > 15) throw new Error("invalid Wasm u32 LEB128");
            value += (byte & 127) * 2 ** shift;
            if (byte < 128) return value;
        }
        throw new Error("invalid Wasm u32 LEB128");
    }

    name(): string {
        return utf8.decode(this.take(this.u32()));
    }

    valueType(): number {
        const type = this.byte();
        if (type === 0x63 || type === 0x64) {
            // Typed references also carry a signed heap type. V8 validates its encoding.
            while (this.byte() & 128) { /* consume the heap type */ }
        }
        return type;
    }

    vector<T>(read: () => T): T[] {
        const count = this.u32();
        if (count > this.bytes.length - this.offset) throw new Error("truncated core Wasm vector");
        return Array.from({ length: count }, read);
    }
}

function u32(value: number): Uint8Array {
    const bytes = [];
    while (value >= 128) {
        bytes.push((value & 127) | 128);
        value >>>= 7;
    }
    bytes.push(value);
    return Uint8Array.from(bytes);
}

function section(id: number, payload: Uint8Array): Uint8Array {
    return Buffer.concat([Uint8Array.of(id), u32(payload.length), payload]);
}

function limits(reader: Reader, maximum?: number, resource?: string): Uint8Array {
    const offset = reader.offset;
    const flags = reader.byte();
    if (flags & ~3) throw new Error("unsupported core Wasm limits (expected 32-bit limits)");
    const initial = reader.u32();
    const declared = flags & 1 ? reader.u32() : undefined;
    if (maximum === undefined) return reader.bytes;
    if (initial > maximum || (declared !== undefined && declared > maximum)) {
        throw new Error(`Wasm ${resource} limit exceeds ${maximum}`);
    }
    if (declared !== undefined) return reader.bytes;
    return Buffer.concat([
        reader.bytes.subarray(0, offset), Uint8Array.of(flags | 1),
        u32(initial), u32(maximum), reader.bytes.subarray(reader.offset),
    ]);
}

type Signature = { params: number[]; results: number[] };
type Import = { module: string; name: string; type: number | undefined };
type Export = { kind: number; index: number };

function readImport(reader: Reader): Import {
    const module = reader.name();
    const name = reader.name();
    const kind = reader.byte();
    let type;
    switch (kind) {
        case 0: type = reader.u32(); break;
        case 1: reader.valueType(); limits(reader); break;
        case 2: limits(reader); break;
        case 3: reader.valueType(); reader.byte(); break;
        case 4: reader.byte(); reader.u32(); break;
        default: throw new Error(`unsupported import or signature: ${module}.${name}`);
    }
    return { module, name, type };
}

type Compiled = {
    module: WebAssembly.Module;
    imports: Import[];
    types: Signature[];
    functionTypes: number[];
    exports: Map<string, Export>;
    memoryExport?: string;
    startExport?: string;
};

export function compileModule(path: string): Compiled {
    const contents = readFileSync(path);
    const reader = new Reader(contents);
    const header = reader.take(8);
    if (!Buffer.from(header).equals(Buffer.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]))) {
        throw new Error("expected a version 1 core Wasm module");
    }
    // Validate the original binary before rewriting any section, including start.
    const module = new WebAssembly.Module(contents);
    const compiled: Compiled = { module, imports: [], types: [], functionTypes: [], exports: new Map() };
    const sections: { id: number; bytes: Uint8Array }[] = [];
    let exportEntries: Uint8Array = new Uint8Array();
    let memory = false;
    let start: number | undefined;
    let changed = false;
    while (reader.offset < contents.length) {
        const offset = reader.offset;
        const id = reader.byte();
        const payload = new Reader(reader.take(reader.u32()));
        let bytes: Uint8Array = contents.subarray(offset, reader.offset);
        if (id === 1) {
            compiled.types = payload.vector(() => {
                if (payload.byte() !== 0x60) throw new Error("expected a core Wasm function type");
                return {
                    params: payload.vector(() => payload.valueType()),
                    results: payload.vector(() => payload.valueType()),
                };
            });
        } else if (id === 2) {
            compiled.imports = payload.vector(() => readImport(payload));
            for (const item of compiled.imports) {
                if (item.type !== undefined) compiled.functionTypes.push(item.type);
            }
        } else if (id === 3) {
            for (const type of payload.vector(() => payload.u32())) compiled.functionTypes.push(type);
        } else if (id === 4 || id === 5) {
            const count = payload.u32();
            const resource = id === 4 ? "table" : "memory";
            if (count > 1) throw new Error(`at most one Wasm ${resource} is allowed`);
            if (count === 1) {
                if (id === 4) {
                    // A defined table can carry an explicit initializer after its type.
                    if (payload.bytes[payload.offset] === 0x40) payload.take(2);
                    payload.valueType();
                } else {
                    memory = true;
                }
                const bounded = limits(payload, id === 4 ? 10_000 : 1024, resource);
                if (bounded !== payload.bytes) {
                    bytes = section(id, bounded);
                    changed = true;
                }
            }
        } else if (id === 7) {
            const count = payload.u32();
            exportEntries = payload.bytes.subarray(payload.offset);
            for (let index = 0; index < count; index++) {
                const name = payload.name();
                const item = { kind: payload.byte(), index: payload.u32() };
                compiled.exports.set(name, item);
                if (item.kind === 2 && item.index === 0) compiled.memoryExport = name;
            }
        } else if (id === 8) {
            start = payload.u32();
            continue;
        }
        sections.push({ id, bytes });
    }
    const added: Uint8Array[] = [];
    function addExport(kind: number, index: number, base: string): string {
        let name = base;
        while (compiled.exports.has(name)) name += "_";
        const encoded = Buffer.from(name);
        added.push(Buffer.concat([u32(encoded.length), encoded, Uint8Array.of(kind), u32(index)]));
        return name;
    }
    if (memory && compiled.memoryExport === undefined) {
        compiled.memoryExport = addExport(2, 0, "__zeo_policy_memory");
    }
    if (start !== undefined) {
        // The host needs the instance's memory before the start function can make WASI calls.
        compiled.startExport = addExport(0, start, "__zeo_policy_start");
    }
    if (added.length) {
        const exports = {
            id: 7,
            bytes: section(7, Buffer.concat([u32(compiled.exports.size + added.length), exportEntries, ...added])),
        };
        const existing = sections.findIndex(({ id }) => id === 7);
        if (existing >= 0) {
            sections[existing] = exports;
        } else {
            const later = sections.findIndex(({ id }) => id >= 9 && id <= 12);
            sections.splice(later < 0 ? sections.length : later, 0, exports);
        }
        changed = true;
    }
    if (changed) compiled.module = new WebAssembly.Module(Buffer.concat([header, ...sections.map(item => item.bytes)]));
    return compiled;
}

export function checkImports(compiled: Compiled): void {
    for (const item of compiled.imports) {
        const expected = signatures.get(item.name);
        const type = item.type === undefined ? undefined : compiled.types[item.type];
        if (item.module !== namespace || !expected || !type
            || type.results.length !== 1 || type.results[0] !== i32
            || type.params.length !== expected.length || !type.params.every((param, index) => param === expected[index])) {
            throw new Error(`unsupported import or signature: ${item.module}.${item.name}`);
        }
    }
}

export function prepare(module: string, manifest: string): { request: Request; compiled: Compiled } {
    const request = readRequest(manifest);
    const compiled = compileModule(module);
    checkImports(compiled);
    return { request, compiled };
}

export function checkLaunch(request: Request, compiled: Compiled, assets: string | null, entry: string): void {
    if (request === "required" && assets === null) throw new Error("missing required read-only assets grant");
    const item = compiled.exports.get(entry);
    const index = item?.kind === 0 ? compiled.functionTypes[item.index] : undefined;
    const type = index === undefined ? undefined : compiled.types[index];
    if (!type || type.params.length || (type.results.length && (type.results.length !== 1 || type.results[0] !== i32))) {
        throw new Error(`entry must have type () -> () or () -> i32: ${entry}`);
    }
}

const errno = {
    success: 0, access: 2, badf: 8, fault: 21, inval: 28, io: 29, isdir: 31, loop: 32,
    mfile: 33, noent: 44, notdir: 54, notcapable: 76,
};
const fsErrnos = new Map([
    ["EACCES", errno.access], ["EPERM", errno.access], ["EISDIR", errno.isdir],
    ["ELOOP", errno.loop], ["ENOENT", errno.noent], ["ENOTDIR", errno.notdir],
]);

function fsErrno(error: unknown): number {
    return fsErrnos.get((error as NodeJS.ErrnoException).code ?? "") ?? errno.io;
}

function inAssets(root: string, path: string): boolean {
    const fromRoot = relative(root, path);
    return fromRoot !== ".." && !fromRoot.startsWith(`..${sep}`) && !isAbsolute(fromRoot);
}

function createHost(assets: string | null) {
    const root = assets === null ? null : realpathSync.native(assets);
    if (root !== null && !statSync(root).isDirectory()) throw new Error("assets grant must be a directory");
    const files = new Map<number, { handle: number; offset: number; readable: boolean }>();
    let nextFd = 4;
    let memory: WebAssembly.Memory | undefined;

    function path_open(dirfd: number, lookup: number, pathPtr: number, pathLen: number, oflags: number,
        rights: bigint, inheriting: bigint, fdflags: number, result: number): number {
        if (dirfd !== 3 || root === null) return errno.badf;
        const readRight = 2n; // __WASI_RIGHTS_FD_READ, the only requested right in the probe.
        if (oflags & (1 | 4 | 8) || rights & ~readRight || inheriting !== 0n || fdflags !== 0) {
            return errno.notcapable;
        }
        if (oflags !== 0 || (lookup & ~1) !== 0) return errno.inval;
        const buffer = memory?.buffer;
        const start = pathPtr >>> 0;
        const length = pathLen >>> 0;
        const out = result >>> 0;
        if (!buffer || start + length > buffer.byteLength || out + 4 > buffer.byteLength) return errno.fault;
        let path: string;
        try {
            path = utf8.decode(new Uint8Array(buffer, start, length));
        } catch {
            return errno.inval;
        }
        const parts = path.split("/");
        if (win32.isAbsolute(path) || path.includes("\\") || /[:\0]/.test(path) || parts.includes("..")) {
            return errno.notcapable;
        }
        if (!path) return errno.noent;
        if (nextFd > 0xffffffff) return errno.mfile;
        let handle: number | undefined;
        try {
            let candidate = root;
            for (const [index, part] of parts.entries()) {
                const next = join(candidate, part);
                if (!(lookup & 1) && index === parts.length - 1 && lstatSync(next).isSymbolicLink()) {
                    return errno.loop;
                }
                candidate = realpathSync.native(next);
                if (!inAssets(root, candidate)) return errno.notcapable;
                if (index + 1 < parts.length && !statSync(candidate).isDirectory()) return errno.notdir;
            }
            const info = statSync(candidate);
            if (info.isDirectory()) return errno.isdir;
            if (!info.isFile()) return errno.access;
            handle = openSync(candidate, "r");
            if (!fstatSync(handle).isFile()) return errno.access;
            const fd = nextFd++;
            new DataView(buffer).setUint32(out, fd, true);
            files.set(fd, { handle, offset: 0, readable: (rights & readRight) !== 0n });
            handle = undefined;
            return errno.success;
        } catch (error) {
            return fsErrno(error);
        } finally {
            if (handle !== undefined) closeSync(handle);
        }
    }

    function fd_read(fd: number, iovs: number, count: number, result: number): number {
        const file = files.get(fd >>> 0);
        if (!file) return errno.badf;
        if (!file.readable) return errno.notcapable;
        const buffer = memory?.buffer;
        const start = iovs >>> 0;
        const end = start + (count >>> 0) * 8;
        const out = result >>> 0;
        if (!buffer || end > buffer.byteLength || out + 4 > buffer.byteLength) return errno.fault;
        // Snapshot the descriptors because the read buffers can overlap the iovec array.
        const vectors = new DataView(buffer.slice(start, end));
        for (let offset = 0; offset < vectors.byteLength; offset += 8) {
            if (vectors.getUint32(offset, true) + vectors.getUint32(offset + 4, true) > buffer.byteLength) {
                return errno.fault;
            }
        }
        const destination = new Uint8Array(buffer);
        let total = 0;
        try {
            for (let offset = 0; offset < vectors.byteLength && total < 0xffffffff; offset += 8) {
                const ptr = vectors.getUint32(offset, true);
                const length = Math.min(vectors.getUint32(offset + 4, true), 0xffffffff - total);
                if (!length) continue;
                const bytes = readSync(file.handle, destination, ptr, length, file.offset);
                file.offset += bytes;
                total += bytes;
                if (bytes < length) break;
            }
        } catch (error) {
            return fsErrno(error);
        }
        new DataView(buffer).setUint32(out, total, true);
        return errno.success;
    }

    function fd_close(fd: number): number {
        const file = files.get(fd >>> 0);
        if (!file) return errno.badf;
        files.delete(fd >>> 0);
        try {
            closeSync(file.handle);
            return errno.success;
        } catch (error) {
            return fsErrno(error);
        }
    }

    const imports: WebAssembly.Imports = Object.create(null);
    imports[namespace] = Object.setPrototypeOf({ path_open, fd_read, fd_close }, null);
    return {
        imports,
        bind(instance: WebAssembly.Instance, name: string | undefined) {
            if (name !== undefined) memory = instance.exports[name] as WebAssembly.Memory;
        },
        close() {
            for (const fd of files.keys()) fd_close(fd);
        },
    };
}

export function invoke(instance: WebAssembly.Instance, entry: string): number | undefined {
    const call = instance.exports[entry];
    if (typeof call !== "function") throw new Error(`missing function export: ${entry}`);
    return call();
}

export function instantiate(compiled: Compiled, assets: string | null) {
    const host = createHost(assets);
    try {
        const instance = new WebAssembly.Instance(compiled.module, host.imports);
        host.bind(instance, compiled.memoryExport);
        if (compiled.startExport !== undefined) invoke(instance, compiled.startExport);
        return { instance, close: host.close };
    } catch (error) {
        host.close();
        throw error;
    }
}

export function run(request: Request, compiled: Compiled, assets: string | null, entry = "_start"): number | undefined {
    checkLaunch(request, compiled, assets, entry);
    const { instance, close } = instantiate(compiled, assets);
    try {
        return invoke(instance, entry);
    } finally {
        close();
    }
}

const usage = [
    "Usage: node tools/zeo-policy/zeo_policy.ts inspect <module.wasm> <request.toml>",
    "       node tools/zeo-policy/zeo_policy.ts run <module.wasm> <request.toml> [--assets <dir>] [--invoke <fn>]",
].join("\n");

function main(args: string[]): void {
    if (args.includes("--help") || args.includes("-h")) {
        console.log(usage);
        return;
    }
    const [command, ...rest] = args;
    const { positionals, values } = parseArgs({
        args: rest,
        allowPositionals: true,
        options: { assets: { type: "string" }, invoke: { type: "string" } },
    });
    if ((command !== "inspect" && command !== "run") || positionals.length !== 2) throw new Error(usage);
    if (command === "inspect" && (values.assets !== undefined || values.invoke !== undefined)) throw new Error(usage);
    const { request, compiled } = prepare(positionals[0], positionals[1]);
    if (command === "inspect") {
        console.log(`assets: ${request} (read-only)`);
        for (const item of compiled.imports) console.log(`import: ${item.module}.${item.name}`);
    } else {
        const result = run(request, compiled, values.assets ?? null, values.invoke);
        if (result !== undefined) console.log(result);
    }
}

if (import.meta.main) {
    try {
        main(process.argv.slice(2));
    } catch (error) {
        console.error((error as Error).message);
        process.exitCode = 1;
    }
}
