import { chmodSync, closeSync, lstatSync, openSync, readSync, writeSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { gunzipSync } from "node:zlib";
import { Parser } from "tar";
import { bytes, parents, require, sha, walk, write, type Inventory } from "./common.ts";

export function inventory(root: string) {
    const result: Inventory = Object.create(null);
    walk(root, (name, directory) => {
        require(/^[A-Za-z0-9_.-]+$/.test(name.split("/").at(-1)!) && !name.endsWith("."),
            "Nonportable input name: " + name);
        result[name] = directory ? "directory" : sha(bytes(join(root, name)));
    });
    return result;
}

export function safeMember(name: string) {
    require(name !== "" && !/[\\:\x00-\x1f]/.test(name) && name.split("/").every(part =>
        part !== "" && part !== "." && part !== ".." && !/[ .]$/.test(part)
        && !/^(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(part)),
    "Unsafe archive member path: " + JSON.stringify(name));
}

export interface TarMember {
    name: string;
    directory?: boolean;
    data?: Buffer;
    size?: number;
    path?: string;
    mode: number;
    mtime?: number;
}

function header(member: TarMember, size: number) {
    const block = Buffer.alloc(512);
    const put = (value: string, start: number, width: number) => {
        require(Buffer.byteLength(value) <= width, "Tar field is too long: " + value);
        block.write(value, start, width, "utf8");
    };
    const octal = (value: number, start: number, width: number) => {
        require(Number.isSafeInteger(value) && value >= 0, "Invalid tar number: " + value);
        put(value.toString(8).padStart(width - 1, "0") + "\0", start, width);
    };
    const pathname = member.name + (member.directory ? "/" : "");
    let name = pathname;
    let prefix = "";
    if (Buffer.byteLength(name) > 100) {
        // Python's USTAR writer uses the first split that fits both fields.
        const parts = pathname.split("/");
        for (let i = 1; i < parts.length; i++) {
            prefix = parts.slice(0, i).join("/");
            name = parts.slice(i).join("/");
            if (Buffer.byteLength(prefix) <= 155 && Buffer.byteLength(name) <= 100) break;
        }
    }
    put(name, 0, 100);
    octal(member.mode, 100, 8);
    octal(0, 108, 8);
    octal(0, 116, 8);
    octal(size, 124, 12);
    octal(member.mtime ?? 0, 136, 12);
    block.fill(32, 148, 156);
    put(member.directory ? "5" : "0", 156, 1);
    put("ustar\x0000", 257, 8);
    put(prefix, 345, 155);
    const checksum = block.reduce((sum, value) => sum + value, 0);
    put(checksum.toString(8).padStart(6, "0") + "\0 ", 148, 8);
    return block;
}

export function writeTar(members: Iterable<TarMember>, emit: (data: Buffer) => void) {
    let position = 0;
    const buffer = Buffer.alloc(1024 * 1024);
    for (const member of members) {
        const size = member.size ?? member.data?.length ?? 0;
        emit(header(member, size));
        if (member.path) {
            const source = openSync(member.path, "r");
            try {
                let remaining = size;
                while (remaining > 0) {
                    const count = readSync(source, buffer, 0, Math.min(remaining, buffer.length), null);
                    require(count > 0, "Truncated tar input: " + member.name);
                    // The consumer may retain this block (the release gzip writer does).
                    emit(Buffer.from(buffer.subarray(0, count)));
                    remaining -= count;
                }
            } finally {
                closeSync(source);
            }
        } else if (member.data) {
            emit(member.data);
        }
        const padding = (512 - size % 512) % 512;
        if (padding) emit(Buffer.alloc(padding));
        position += 512 + size + padding;
    }
    // Match the v1 tarfile end marker and 20-block record padding.
    position += 1024;
    emit(Buffer.alloc(1024 + (10240 - position % 10240) % 10240));
}

export function archive(root: string, path: string) {
    const files = inventory(root);
    const output = openSync(path, "wx");
    try {
        writeTar(Object.keys(files).sort().map(name => {
            if (files[name] === "directory") return { name, directory: true, mode: 0o755 };
            const source = join(root, name);
            return { name, path: source, size: lstatSync(source).size, mode: 0o644 };
        }), data => {
            let offset = 0;
            while (offset < data.length) offset += writeSync(output, data, offset);
        });
    } finally {
        closeSync(output);
    }
}

export function readTar(data: Buffer) {
    const members = new Map<string, TarMember>();
    const seen = new Set<string>();
    const raw = data[0] === 31 && data[1] === 139
        ? gunzipSync(data, { maxOutputLength: Math.min(data.length * 300, 1024 ** 3) })
        : data;
    const parser = new Parser({ strict: true });
    parser.push(raw);
    parser.end();
    for (let event; (event = parser.next());) {
        if (event.type !== "entry") continue;
        const entry = event.entry;
        const directory = entry.type === "Directory";
        const name = directory ? entry.path.replace(/\/$/, "") : entry.path;
        safeMember(name);
        require(!seen.has(name.toLowerCase()), "Duplicate tar entry: " + name);
        seen.add(name.toLowerCase());
        require(directory || entry.type === "File" || entry.type === "OldFile", "Unexpected tar member type: " + name);
        const start = parser.offset;
        require(entry.size <= raw.length - start, "Truncated tar member: " + name);
        members.set(name, { name, directory, data: raw.subarray(start, start + entry.size), mode: entry.mode ?? 0 });
    }
    return members;
}

export function extractTar(data: Buffer, dest: string) {
    const members = readTar(data);
    for (const member of members.values()) {
        const names = member.name.split("/");
        names.pop();
        while (names.length) {
            const ancestor = members.get(names.join("/"));
            require(!ancestor || ancestor.directory, "Tar member parent is not a directory: " + member.name);
            names.pop();
        }
    }
    for (const member of members.values()) {
        const target = resolve(dest, member.name);
        for (let parent = dirname(target); parent !== dirname(resolve(dest)); parent = dirname(parent)) {
            require(!lstatSync(parent, { throwIfNoEntry: false })?.isSymbolicLink(), "Unexpected link: " + parent);
        }
        const existing = lstatSync(target, { throwIfNoEntry: false });
        require(!existing || (member.directory && existing.isDirectory()), "Tar member already exists: " + member.name);
        if (member.directory) {
            parents(target);
        } else {
            parents(dirname(target));
            write(target, member.data!, { flag: "wx" });
            chmodSync(target, 0o644 | (member.mode & 0o111));
        }
    }
    return members;
}

export function memberData(members: Map<string, TarMember>, name: string) {
    const member = members.get(name);
    require(member && !member.directory, "Missing archive member: " + name);
    return member.data!;
}
