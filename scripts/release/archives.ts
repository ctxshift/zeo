import { accessSync, chmodSync, constants, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { crc32, gunzipSync, inflateRawSync } from "node:zlib";
import { fullMatch, require, utf8 } from "./evidence.ts";

type TarEntry = { name: string; type: string; mode: number; content: Buffer };

function tarString(bytes: Buffer) {
    const end = bytes.indexOf(0);
    return utf8(end === -1 ? bytes : bytes.subarray(0, end));
}

function tarNumber(bytes: Buffer): number {
    if (bytes[0] === 0x80) {
        let value = 0n;
        for (const byte of bytes.subarray(1)) value = (value << 8n) | BigInt(byte);
        require(value <= BigInt(Number.MAX_SAFE_INTEGER), "oversized tar numeric field");
        return Number(value);
    }
    const digits = tarString(bytes).trim();
    require(fullMatch(/[0-7]*/, digits), "invalid tar numeric field");
    return digits ? Number.parseInt(digits, 8) : 0;
}

function paxFields(data: Buffer) {
    const fields = new Map<string, string>();
    for (let offset = 0; offset < data.length;) {
        const space = data.indexOf(0x20, offset);
        require(space > offset, "invalid PAX record length");
        const lengthText = data.toString("ascii", offset, space);
        const end = offset + Number(lengthText);
        require(fullMatch(/[0-9]+/, lengthText) && end > space + 1 && end <= data.length && data[end - 1] === 10,
            "invalid PAX record");
        const field = utf8(data.subarray(space + 1, end - 1));
        const equal = field.indexOf("=");
        require(equal > 0, "invalid PAX field");
        fields.set(field.slice(0, equal), field.slice(equal + 1));
        offset = end;
    }
    return fields;
}

export function readTar(path: string, gzip: boolean | "auto" = false): TarEntry[] {
    const bytes = readFileSync(path);
    const compressed = gzip === true || (gzip === "auto" && bytes[0] === 0x1f && bytes[1] === 0x8b);
    const data = compressed ? gunzipSync(bytes) : bytes;
    const entries: TarEntry[] = [];
    let offset = 0;
    let extended = new Map<string, string>();
    let global = new Map<string, string>();
    while (offset + 512 <= data.length) {
        const header = data.subarray(offset, offset + 512);
        if (header.every(byte => byte === 0)) {
            require(!extended.size, "tar extension has no following member");
            return entries;
        }
        const checksum = tarNumber(header.subarray(148, 156));
        let unsigned = 0;
        let signed = 0;
        for (const [index, byte] of header.entries()) {
            const value = index >= 148 && index < 156 ? 32 : byte;
            unsigned += value;
            signed += value >= 128 ? value - 256 : value;
        }
        require(checksum === unsigned || checksum === signed, "invalid tar header checksum");
        const type = String.fromCharCode(header[156]);
        const extensions = ["x", "g", "L", "K", "X"];
        const override = extensions.includes(type) ? undefined : (extended.get("size") ?? global.get("size"));
        const size = override === undefined ? tarNumber(header.subarray(124, 136)) : Number(override);
        const start = offset + 512;
        require(Number.isSafeInteger(size) && size >= 0 && start + size <= data.length, "truncated tar entry");
        const content = data.subarray(start, start + size);
        offset = start + Math.ceil(size / 512) * 512;
        if (type === "g") {
            global = new Map([...global, ...paxFields(content)]);
        } else if (type === "x" || type === "X") {
            extended = new Map([...extended, ...paxFields(content)]);
        } else if (type === "L" || type === "K") {
            extended.set(type === "L" ? "path" : "linkpath", tarString(content));
        } else {
            const prefix = header.toString("ascii", 257, 263) === "ustar\0" ? tarString(header.subarray(345, 500)) : "";
            const raw = (prefix ? prefix + "/" : "") + tarString(header.subarray(0, 100));
            const name = (extended.get("path") ?? global.get("path") ?? raw).replace(type === "5" ? /\/+$/ : /(?!)$/, "");
            const mode = tarNumber(header.subarray(100, 108));
            entries.push({ name, type, mode, content });
            extended = new Map();
        }
    }
    require(offset === data.length && !extended.size && entries.length, "truncated tar archive");
    return entries;
}

export function tarRegular(entry: TarEntry | undefined, name: string): TarEntry {
    require(entry && ["0", "\0", "7"].includes(entry.type), name + ": expected regular archive member");
    return entry;
}

export function sourceTar(path: string) {
    const members = new Map(readTar(path).map(entry => [entry.name, entry]));
    return (name: string) => tarRegular(members.get(name), name).content;
}

type ZipEntry = { name: string; read: () => Buffer };

export function readZip(path: string): ZipEntry[] {
    const bytes = readFileSync(path);
    let end = bytes.length - 22;
    while (end >= Math.max(0, bytes.length - 65557)) {
        if (bytes.readUInt32LE(end) === 0x06054b50 && end + 22 + bytes.readUInt16LE(end + 20) === bytes.length) break;
        end--;
    }
    require(end >= Math.max(0, bytes.length - 65557), "missing ZIP central directory");
    const count = bytes.readUInt16LE(end + 10);
    require(bytes.readUInt32LE(end + 4) === 0 && bytes.readUInt16LE(end + 8) === count,
        "split ZIP archive");
    const centralSize = bytes.readUInt32LE(end + 12);
    const centralOffset = bytes.readUInt32LE(end + 16);
    require(centralOffset + centralSize <= end, "invalid ZIP central directory");
    const entries: ZipEntry[] = [];
    let offset = centralOffset;
    for (let index = 0; index < count; index++) {
        require(offset + 46 <= end && bytes.readUInt32LE(offset) === 0x02014b50, "invalid ZIP entry");
        const flags = bytes.readUInt16LE(offset + 8);
        const method = bytes.readUInt16LE(offset + 10);
        const crc = bytes.readUInt32LE(offset + 16);
        const compressed = bytes.readUInt32LE(offset + 20);
        const size = bytes.readUInt32LE(offset + 24);
        const nameLength = bytes.readUInt16LE(offset + 28);
        const rawName = bytes.subarray(offset + 46, offset + 46 + nameLength);
        const name = flags & 0x800 ? utf8(rawName) : rawName.toString("latin1");
        const local = bytes.readUInt32LE(offset + 42);
        offset += 46 + nameLength + bytes.readUInt16LE(offset + 30) + bytes.readUInt16LE(offset + 32);
        require(offset <= centralOffset + centralSize, "truncated ZIP directory");
        entries.push({ name, read: () => {
            require(!(flags & 1) && (method === 0 || method === 8), "unsupported ZIP compression or encryption");
            require(local + 30 <= centralOffset && bytes.readUInt32LE(local) === 0x04034b50, "invalid ZIP local header");
            const localNameLength = bytes.readUInt16LE(local + 26);
            const start = local + 30 + localNameLength + bytes.readUInt16LE(local + 28);
            require(rawName.equals(bytes.subarray(local + 30, local + 30 + localNameLength))
                && start + compressed <= centralOffset, "ZIP member differs from its directory");
            const stored = bytes.subarray(start, start + compressed);
            const content = method === 0 ? stored : inflateRawSync(stored, { maxOutputLength: Math.max(1, size) });
            require(content.length === size && crc32(content) === crc, "ZIP member size or checksum mismatch");
            return content;
        } });
    }
    require(offset === centralOffset + centralSize, "unexpected ZIP central directory data");
    return entries;
}

export function extractPublishedRust(archive: string, destination: string, suffix: string) {
    const names = ["bin/zeo" + suffix, "bin/zeo-lsp" + suffix];
    const files = new Map<string, { content: Buffer; mode?: number }>();
    if (suffix) {
        for (const entry of readZip(archive)) {
            require(names.includes(entry.name) && !files.has(entry.name), "Unexpected or duplicate ZIP entry: " + entry.name);
            files.set(entry.name, { content: entry.read() });
        }
    } else {
        let directory = false;
        for (const entry of readTar(archive, true)) {
            const name = entry.name.replace(/\/+$/, "");
            if (name === "bin") {
                require(entry.type === "5" && !directory, "Expected unique bin directory entry");
                directory = true;
                continue;
            }
            require(names.includes(name) && !files.has(name), "Unexpected or duplicate tar entry: " + name);
            files.set(name, { content: tarRegular(entry, name).content, mode: entry.mode & 0o777 });
        }
    }
    require(names.every(name => files.has(name)), "Missing required binaries in Rust archive");
    mkdirSync(join(destination, "bin"), { recursive: true });
    for (const [name, { content, mode }] of files) {
        const path = join(destination, name);
        writeFileSync(path, content, { flag: "wx" });
        if (mode !== undefined) chmodSync(path, mode);
        if (!suffix) accessSync(path, constants.X_OK);
    }
}
