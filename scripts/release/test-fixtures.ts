import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { TestContext } from "node:test";
import { crc32 } from "node:zlib";
import { LSP_EXIT, LSP_INITIALIZE, LSP_INITIALIZED, lspShutdown, shaBytes, type Host } from "./evidence.ts";

export const VERSION = "0.3.5";
export const SHUTDOWN_ID = 3819473;
export const PROOF_NAMES = ["verify-laws", "verify-contracts"] as const;
export const PROVENANCE = ["manifest-producer", "report-producer", "manifest-digest"];
export const PROOF_CONTROLS = [...PROVENANCE, "proof-metadata", "proof-json-bytes", "lean-bytes"];

export function scratch(t: TestContext) {
    const root = mkdtempSync(join(process.env.ZEO_TEST_TMPDIR ?? tmpdir(), "zeo-release-test-"));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    return root;
}

export function write(path: string, value: Buffer | string) {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, value);
    return shaBytes(value);
}

export const document = (path: string, value: unknown) => write(path, JSON.stringify(value));
export const fields = (path: string, value: Record<string, string>) =>
    write(path, Object.entries(value).map(([key, item]) => key + "=" + item + "\n").join(""));

export function packTar(path: string, files: Record<string, Buffer>) {
    const blocks: Buffer[] = [];
    for (const [name, body] of Object.entries(files)) {
        const header = Buffer.alloc(512);
        header.write(name);
        header.write("0000644", 100, "ascii");
        header.write(body.length.toString(8).padStart(11, "0"), 124, "ascii");
        header.fill(32, 148, 156);
        header.write("0", 156, "ascii");
        header.write("ustar\0", 257, "ascii");
        header.write(header.reduce((sum, byte) => sum + byte, 0).toString(8).padStart(6, "0") + "\0 ", 148, "ascii");
        blocks.push(header, body, Buffer.alloc((512 - body.length % 512) % 512));
    }
    return write(path, Buffer.concat([...blocks, Buffer.alloc(1024)]));
}

export function packZip(path: string, files: Record<string, Buffer>) {
    const local: Buffer[] = [];
    const central: Buffer[] = [];
    let offset = 0;
    for (const [name, body] of Object.entries(files)) {
        const entry = Buffer.from(name);
        const header = Buffer.alloc(30);
        header.writeUInt32LE(0x04034b50);
        header.writeUInt32LE(crc32(body), 14);
        header.writeUInt32LE(body.length, 18);
        header.writeUInt32LE(body.length, 22);
        header.writeUInt16LE(entry.length, 26);
        local.push(header, entry, body);
        const directory = Buffer.alloc(46);
        directory.writeUInt32LE(0x02014b50);
        header.copy(directory, 16, 14, 28);
        directory.writeUInt32LE(offset, 42);
        central.push(directory, entry);
        offset += header.length + entry.length + body.length;
    }
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50);
    end.writeUInt16LE(central.length / 2, 8);
    end.writeUInt16LE(central.length / 2, 10);
    end.writeUInt32LE(central.reduce((sum, entry) => sum + entry.length, 0), 12);
    end.writeUInt32LE(offset, 16);
    return write(path, Buffer.concat([...local, ...central, end]));
}

export function executableFixture(host: Host) {
    const data = Buffer.alloc(1024);
    if (host.startsWith("linux-")) {
        data.write("\x7fELF\x02\x01\x01", "latin1");
        data.writeUInt16LE(3, 16);
        data.writeUInt16LE(host === "linux-arm64" ? 183 : 62, 18);
        data.writeUInt32LE(1, 20);
        data.writeBigUInt64LE(256n, 24);
        data.writeBigUInt64LE(64n, 32);
        data.writeUInt16LE(64, 52);
        data.writeUInt16LE(56, 54);
        data.writeUInt16LE(1, 56);
        data.writeUInt32LE(1, 64);
        data.writeUInt32LE(5, 68);
        data.writeBigUInt64LE(512n, 96);
        data.writeBigUInt64LE(512n, 104);
        data.writeBigUInt64LE(4096n, 112);
    } else if (host.startsWith("windows-")) {
        data.write("MZ");
        data.writeUInt32LE(64, 60);
        data.write("PE\0\0", 64, "latin1");
        data.writeUInt16LE(host === "windows-arm64" ? 0xaa64 : 0x8664, 68);
        data.writeUInt16LE(1, 70);
        data.writeUInt16LE(112, 84);
        data.writeUInt16LE(2, 86);
        data.writeUInt16LE(0x20b, 88);
        data.writeUInt32LE(4096, 104);
        data.writeUInt32LE(8192, 144);
        data.writeUInt32LE(512, 148);
        [512, 4096, 512, 512].forEach((value, index) => data.writeUInt32LE(value, 208 + 4 * index));
        data.writeUInt32LE(0x20000000, 236);
    } else {
        [0xfeedfacf, 0x100000c, 0, 2, 2, 96, 0, 0, 0x19, 72]
            .forEach((value, index) => data.writeUInt32LE(value, 4 * index));
        data.write("__TEXT", 40, "ascii");
        data.writeBigUInt64LE(1024n, 64);
        data.writeBigUInt64LE(1024n, 80);
        data.writeUInt32LE(7, 88);
        data.writeUInt32LE(5, 92);
        data.writeUInt32LE(0x80000028, 104);
        data.writeUInt32LE(24, 108);
        data.writeBigUInt64LE(256n, 112);
    }
    return data;
}

export const initializeReply = { jsonrpc: "2.0", id: 1, result: {
    serverInfo: { name: "zeo-lsp", version: VERSION }, capabilities: {},
} };

export function frame(body: Buffer) {
    return Buffer.concat([Buffer.from("Content-Length: " + body.length + "\r\n\r\n"), body]);
}

export function lspFixture() {
    const shutdown = { jsonrpc: "2.0", id: SHUTDOWN_ID, result: null };
    return {
        events: [{ sent: LSP_INITIALIZE }, { received: structuredClone(initializeReply) }, { sent: LSP_INITIALIZED },
            { sent: lspShutdown(SHUTDOWN_ID) }, { received: shutdown }, { sent: LSP_EXIT }, { exit: 0, stdin_open: true }],
        stdout: Buffer.concat([initializeReply, shutdown].map(reply => frame(Buffer.from(JSON.stringify(reply))))),
    };
}
