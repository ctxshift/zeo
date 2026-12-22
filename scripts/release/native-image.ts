import { readFileSync } from "node:fs";
import { require, type Host } from "./evidence.ts";

export function checkNativeImage(path: string, host: Host) {
    const data = readFileSync(path);
    let valid = false;
    try {
        valid = host.startsWith("linux-") ? elfImage(data, host === "linux-arm64" ? 183 : 62)
            : host.startsWith("windows-") ? peImage(data, host === "windows-arm64" ? 0xaa64 : 0x8664)
            : machoImage(data);
    } catch (error) {
        if (!(error instanceof RangeError)) throw error;
    }
    require(valid, host + ": retained image is not a complete native executable");
}

function elfImage(data: Buffer, machine: number): boolean {
    if (!data.subarray(0, 7).equals(Buffer.from("\x7fELF\x02\x01\x01", "latin1"))) return false;
    const kind = data.readUInt16LE(16);
    const entry = data.readBigUInt64LE(24);
    const offset = data.readBigUInt64LE(32);
    const count = data.readUInt16LE(56);
    if ((kind !== 2 && kind !== 3) || data.readUInt16LE(18) !== machine || data.readUInt32LE(20) !== 1
        || entry === 0n || (machine === 183 && entry % 4n !== 0n)
        || data.readUInt16LE(52) !== 64 || data.readUInt16LE(54) !== 56 || count === 0
        || offset < 64n || offset + BigInt(56 * count) > BigInt(data.length)) return false;
    let mapped = false;
    for (let i = 0; i < count; i++) {
        const header = Number(offset) + i * 56;
        if (data.readUInt32LE(header) !== 1) continue;
        const flags = data.readUInt32LE(header + 4);
        const start = data.readBigUInt64LE(header + 8);
        const address = data.readBigUInt64LE(header + 16);
        const size = data.readBigUInt64LE(header + 32);
        if (size > data.readBigUInt64LE(header + 40) || start + size > BigInt(data.length)) return false;
        if ((flags & 1) && address <= entry && entry < address + size) mapped = true;
    }
    return mapped;
}

function peImage(data: Buffer, machine: number): boolean {
    if (data.toString("latin1", 0, 2) !== "MZ") return false;
    const pe = data.readUInt32LE(60);
    if (pe < 64 || data.toString("latin1", pe, pe + 4) !== "PE\0\0") return false;
    const count = data.readUInt16LE(pe + 6);
    const size = data.readUInt16LE(pe + 20);
    const flags = data.readUInt16LE(pe + 22);
    const optional = pe + 24;
    const sections = optional + size;
    const end = sections + count * 40;
    if (data.readUInt16LE(pe + 4) !== machine || count === 0 || count > 96 || !(flags & 2)
        || (flags & 0x2000) || size < 112 || end > data.length) return false;
    const entry = data.readUInt32LE(optional + 16);
    const imageSize = data.readUInt32LE(optional + 56);
    const headerSize = data.readUInt32LE(optional + 60);
    const directories = data.readUInt32LE(optional + 108);
    if (data.readUInt16LE(optional) !== 0x20b || !entry || (machine === 0xaa64 && entry % 4)
        || headerSize < end || headerSize > data.length || 112 + directories * 8 > size) return false;
    let mapped = false;
    for (let i = 0; i < count; i++) {
        const section = sections + i * 40;
        const virtualSize = data.readUInt32LE(section + 8);
        const address = data.readUInt32LE(section + 12);
        const rawSize = data.readUInt32LE(section + 16);
        const rawStart = data.readUInt32LE(section + 20);
        const attributes = data.readUInt32LE(section + 36);
        if (address + Math.max(virtualSize, rawSize) > imageSize
            || (rawSize && (headerSize > rawStart || rawStart + rawSize > data.length))) return false;
        if ((attributes & 0x20000000) && address <= entry && entry < address + rawSize) mapped = true;
    }
    return mapped;
}

function machoImage(data: Buffer): boolean {
    const count = data.readUInt32LE(16);
    const size = data.readUInt32LE(20);
    const end = 32 + size;
    if (data.readUInt32LE(0) !== 0xfeedfacf || data.readUInt32LE(4) !== 0x100000c
        || data.readUInt32LE(12) !== 2 || !count || count > size / 8 || end > data.length) return false;
    let offset = 32;
    let entry: bigint | undefined;
    const segments: [bigint, bigint][] = [];
    for (let i = 0; i < count; i++) {
        const command = data.readUInt32LE(offset);
        const length = data.readUInt32LE(offset + 4);
        if (length < 8 || length % 8 || offset + length > end) return false;
        if (command === 0x19) {
            if (length < 72) return false;
            const vmSize = data.readBigUInt64LE(offset + 32);
            const start = data.readBigUInt64LE(offset + 40);
            const fileSize = data.readBigUInt64LE(offset + 48);
            const protection = data.readUInt32LE(offset + 60);
            const sections = data.readUInt32LE(offset + 64);
            if (72 + sections * 80 !== length || fileSize > vmSize || start + fileSize > BigInt(data.length)) return false;
            if (protection & 4) segments.push([start, start + fileSize]);
        } else if (command === 0x80000028) {
            if (length !== 24 || entry !== undefined) return false;
            entry = data.readBigUInt64LE(offset + 8);
        }
        offset += length;
    }
    return offset === end && entry !== undefined && entry % 4n === 0n && entry >= BigInt(end)
        && segments.some(([start, stop]) => start <= entry && entry < stop);
}
