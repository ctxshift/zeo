import { crc32, gunzipSync, inflateRawSync } from "node:zlib";

export const archiveLimit = 256 * 1024 * 1024;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const cp437 =
    "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒ" +
    "áíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐" +
    "└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀" +
    "αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ ";

export function relativePath(value: string, allowDot = false): string {
    if (allowDot && value === ".") return value;
    const parts = value.split("/");
    const device = /^(?:CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[1-9¹²³]) *(?:\.|$)/i;
    if (/[\\:<>"|?*\u0000-\u001f]/u.test(value)
        || parts.some(part => !part || /[. ]$/.test(part) || device.test(part))) {
        throw Error(`unsafe relative path: ${JSON.stringify(value)}`);
    }
    return value;
}

type Entry = { name: string; directory: boolean; read: (() => Buffer) | null };

export function archiveFiles(type: string, data: Buffer): Map<string, Entry["read"]> {
    const entries = type === "zip" ? zipEntries(data) : tarEntries(gunzipSync(data, { maxOutputLength: archiveLimit }));
    const members = new Map<string, Entry["read"]>();
    const seen = new Set<string>();
    for (const { name, directory, read } of entries) {
        const path = relativePath(directory && name.endsWith("/") ? name.slice(0, -1) : name);
        const key = path.toUpperCase().toLowerCase();
        if (seen.has(key)) throw Error(`duplicate archive path: ${name}`);
        seen.add(key);
        if (!directory) members.set(path, read);
    }
    return members;
}

function* zipEntries(data: Buffer): Generator<Entry> {
    // Read names, sizes and file types from the central directory. Local headers
    // locate the bytes, including when the ZIP uses trailing data descriptors.
    let end = data.length - 22;
    const first = Math.max(0, end - 0xffff);
    while (end >= first && (data.readUInt32LE(end) !== 0x06054b50
        || end + 22 + data.readUInt16LE(end + 20) !== data.length)) end--;
    if (end < first) throw Error("missing ZIP central directory");
    const count = data.readUInt16LE(end + 10);
    const size = data.readUInt32LE(end + 12);
    let offset = data.readUInt32LE(end + 16);
    if (data.readUInt32LE(end + 4) || data.readUInt16LE(end + 8) !== count || offset + size !== end) {
        throw Error("unsupported or invalid ZIP central directory");
    }
    for (let index = 0; index < count; index++) {
        if (offset + 46 > end || data.readUInt32LE(offset) !== 0x02014b50) throw Error("invalid ZIP entry");
        const flags = data.readUInt16LE(offset + 8);
        const method = data.readUInt16LE(offset + 10);
        const crc = data.readUInt32LE(offset + 16);
        const compressed = data.readUInt32LE(offset + 20);
        const expanded = data.readUInt32LE(offset + 24);
        const nameLength = data.readUInt16LE(offset + 28);
        const nameBytes = data.subarray(offset + 46, offset + 46 + nameLength);
        const mode = data.readUInt16LE(offset + 40) & 0o170000;
        const local = data.readUInt32LE(offset + 42);
        if (data.readUInt16LE(offset + 34)) throw Error("unsupported split ZIP entry");
        offset += 46 + nameLength + data.readUInt16LE(offset + 30) + data.readUInt16LE(offset + 32);
        if (offset > end) throw Error("truncated ZIP entry");
        const name = flags & 0x800 ? utf8.decode(nameBytes)
            : nameBytes.toString("latin1").replace(/[\x80-\xff]/g, char => cp437[char.charCodeAt(0) - 128]);
        const directory = name.endsWith("/");
        const read = () => {
            const central = data.readUInt32LE(end + 16);
            if (local + 30 > central || data.readUInt32LE(local) !== 0x04034b50) {
                throw Error(`invalid ZIP local header: ${name}`);
            }
            const localName = data.readUInt16LE(local + 26);
            const start = local + 30 + localName + data.readUInt16LE(local + 28);
            if (start + compressed > central || data.readUInt16LE(local + 6) !== flags
                || data.readUInt16LE(local + 8) !== method
                || !data.subarray(local + 30, local + 30 + localName).equals(nameBytes)) {
                throw Error(`invalid ZIP local entry: ${name}`);
            }
            if (flags & 0x41 || (method !== 0 && method !== 8) || expanded > archiveLimit) {
                throw Error(`unsupported ZIP compression or size: ${name}`);
            }
            const bytes = data.subarray(start, start + compressed);
            const contents = method === 0 ? bytes : inflateRawSync(bytes, { maxOutputLength: Math.max(1, expanded) });
            if (contents.length !== expanded || crc32(contents) !== crc) throw Error(`invalid ZIP contents: ${name}`);
            return contents;
        };
        yield { name, directory, read: mode === 0 || mode === 0o100000 ? read : null };
    }
    if (offset !== end) throw Error("invalid ZIP central directory size");
}

function tarText(field: Buffer): string {
    const end = field.indexOf(0);
    return utf8.decode(end === -1 ? field : field.subarray(0, end));
}

function tarNumber(field: Buffer): number {
    if (field[0] === 0x80) {
        const number = field.subarray(1).reduce((value, byte) => value * 256 + byte, 0);
        if (Number.isSafeInteger(number)) return number;
    }
    const octal = tarText(field).trim();
    if (/^[0-7]+$/.test(octal)) return Number.parseInt(octal, 8);
    throw Error("invalid TAR numeric field");
}

function paxFields(bytes: Buffer): Map<string, string> {
    const fields = new Map<string, string>();
    for (let offset = 0; offset < bytes.length;) {
        const space = bytes.indexOf(32, offset);
        const length = bytes.toString("latin1", offset, space);
        const end = offset + Number(length);
        if (space === -1 || !/^[0-9]+$/.test(length) || end <= space + 2
            || end > bytes.length || bytes[end - 1] !== 10) throw Error("invalid TAR PAX record");
        const field = utf8.decode(bytes.subarray(space + 1, end - 1));
        const equals = field.indexOf("=");
        if (equals <= 0) throw Error("invalid TAR PAX field");
        fields.set(field.slice(0, equals), field.slice(equals + 1));
        offset = end;
    }
    return fields;
}

function* tarEntries(data: Buffer): Generator<Entry> {
    const global = new Map<string, string>();
    let local = new Map<string, string>();
    for (let offset = 0; offset + 512 <= data.length;) {
        const header = data.subarray(offset, offset + 512);
        if (header.every(byte => byte === 0)) {
            if (local.size) throw Error("missing TAR entry after extended header");
            return;
        }
        let checksum = 0;
        for (let index = 0; index < 512; index++) checksum += index >= 148 && index < 156 ? 32 : header[index];
        if (checksum !== tarNumber(header.subarray(148, 156))) throw Error("invalid TAR header checksum");
        const type = header[156];
        const metadata = [103, 120, 76, 75].includes(type); // g, x, L, K
        const paxSize = metadata ? undefined : local.get("size") ?? global.get("size");
        if (paxSize !== undefined && !/^[0-9]+$/.test(paxSize)) throw Error("invalid TAR PAX size");
        const size = paxSize === undefined ? tarNumber(header.subarray(124, 136)) : Number(paxSize);
        const start = offset + 512;
        offset = start + Math.ceil(size / 512) * 512;
        if (offset > data.length) throw Error("truncated TAR entry");
        const bytes = data.subarray(start, start + size);
        if (type === 103 || type === 120) {
            const fields = type === 103 ? global : local;
            for (const [key, value] of paxFields(bytes)) {
                if (type === 103 && !value) fields.delete(key);
                else fields.set(key, value);
            }
            continue;
        }
        if (type === 76 || type === 75) {
            if (type === 76) local.set("path", tarText(bytes));
            continue;
        }
        const prefix = header.toString("ascii", 257, 263) === "ustar\0" ? tarText(header.subarray(345, 500)) : "";
        const name = local.get("path") ?? global.get("path")
            ?? (prefix ? prefix + "/" : "") + tarText(header.subarray(0, 100));
        const directory = type === 53 || (type === 0 && name.endsWith("/"));
        const sparse = [...local.keys(), ...global.keys()].some(key => key.startsWith("GNU.sparse."));
        const regular = (type === 0 || type === 48 || type === 55) && !sparse;
        local = new Map();
        yield { name, directory, read: regular ? () => bytes : null };
    }
    throw Error("missing TAR end marker");
}
