import { createHash } from "node:crypto";
import {
    createReadStream, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync,
} from "node:fs";
import { dirname, join, posix, resolve } from "node:path";
import { parseArgs } from "node:util";
import { archiveFiles, archiveLimit, relativePath } from "./vendor_archive.ts";

const vendorPath = "src/vendor";
const stampName = ".vendor-stamp.json";
const utf8 = new TextDecoder("utf-8", { fatal: true });

type Selection = { from: string; to: string; directory?: boolean; include_ext?: string[]; exclude?: string[] };
type Source = {
    url: string;
    archive_type: string;
    archive_sha256?: string;
    content_sha256: string;
    dest: string;
    files?: Selection[];
    dir_copies?: Selection[];
    extract_license_html?: { from: string; to: string; start: string; end: string };
    replacements?: { file: string; old: string; new: string; count?: number }[];
};
type InstalledSource = { dest: string; files: string[]; content_sha256: string };
type Stamp = { manifest_sha256: string; sources: InstalledSource[] };

function checkedPath(root: string, path: string): string {
    for (const part of path.split("/")) {
        root = join(root, part);
        if (lstatSync(root, { throwIfNoEntry: false })?.isSymbolicLink()) throw Error(`unexpected link: ${root}`);
    }
    return root;
}

function requireHash(value: string): void {
    if (typeof value !== "string" || value.length !== 64 || !/^[0-9a-f]+$/.test(value)) {
        throw Error(`invalid SHA-256: ${JSON.stringify(value)}`);
    }
}

function sha256(bytes: Buffer): string {
    return createHash("sha256").update(bytes).digest("hex");
}

function inventory(root: string): { files: string[]; digest: string } {
    const files: string[] = [];
    function walk(dir: string, prefix: string) {
        for (const name of readdirSync(dir)) {
            relativePath(name);
            const path = checkedPath(dir, name);
            const rel = prefix + name;
            const metadata = lstatSync(path);
            if (metadata.isDirectory()) walk(path, rel + "/");
            else if (metadata.isFile()) files.push(rel);
        }
    }
    walk(root, "");
    // UTF-8 byte order preserves the Python inventory's Unicode code point order.
    files.sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
    const digest = createHash("sha256");
    const length = Buffer.alloc(8);
    for (const name of files) {
        const bytes = readFileSync(checkedPath(root, name));
        length.writeBigUInt64LE(BigInt(bytes.length));
        digest.update(name + "\0").update(length).update(bytes);
    }
    return { files, digest: digest.digest("hex") };
}

function sourceDir(source: Source): string {
    const path = relativePath(source.dest);
    const dest = path.slice(vendorPath.length + 1);
    if (!path.startsWith(vendorPath + "/") || dest.split("/")[0].toLowerCase() === stampName) {
        throw Error(`expected a source directory under ${vendorPath}`);
    }
    return dest;
}

function matchStamp(vendor: string, manifestHash: string, sources: Source[], verify: boolean): Stamp | undefined {
    try {
        const stamp: Stamp = JSON.parse(utf8.decode(readFileSync(checkedPath(vendor, stampName))));
        if (stamp.manifest_sha256 !== manifestHash || !Array.isArray(stamp.sources) || stamp.sources.length !== sources.length) return;
        for (const [index, source] of sources.entries()) {
            const installed = stamp.sources[index];
            const { files } = installed;
            if (installed.dest !== source.dest || installed.content_sha256 !== source.content_sha256
                || !Array.isArray(files) || !files.length) return;
            const root = checkedPath(vendor, sourceDir(source));
            if (!files.every(name => lstatSync(checkedPath(root, relativePath(name)), { throwIfNoEntry: false })?.isFile())) return;
            if (verify) {
                const actual = inventory(root);
                if (actual.digest !== source.content_sha256 || actual.files.length !== files.length
                    || !actual.files.every((file, position) => file === files[position])) return;
            }
        }
        return { manifest_sha256: stamp.manifest_sha256, sources: stamp.sources };
    } catch (error) {
        const code = (error as NodeJS.ErrnoException).code;
        if (code && code !== "ENOENT" && code !== "ENOTDIR" && code !== "EISDIR") throw error;
        return;
    }
}

function extractLicense(data: Buffer, start: string, end: string): Buffer {
    const document = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(data);
    const first = document.indexOf(start);
    const begin = first + start.length;
    const last = document.indexOf(end, begin);
    if (!start || !end || first < 0 || document.includes(start, begin) || last < 0) {
        throw Error("license markers did not match upstream HTML");
    }
    const named: Record<string, string> = {
        amp: "&", apos: "'", copy: "©", gt: ">", lt: "<", nbsp: "\u00a0", quot: '"', reg: "®",
        ndash: "–", mdash: "—", lsquo: "‘", rsquo: "’", ldquo: "“", rdquo: "”", trade: "™",
    };
    const plain = document.slice(begin, last).replace(/<[^>]+>/g, "").replace(/&(#x[\da-f]+|#\d+|[a-z][a-z\d]*);?/gi,
        (entity, name: string) => {
            if (name[0] !== "#") return Object.hasOwn(named, name) ? named[name] : entity;
            const hex = name[1]?.toLowerCase() === "x";
            const code = Number.parseInt(name.slice(hex ? 2 : 1), hex ? 16 : 10);
            if (code === 0 || code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)) return "\ufffd";
            return String.fromCodePoint(code);
        });
    return Buffer.from(plain.trim().replaceAll("©", "(c)").replaceAll("–", "-") + "\n");
}

function applyReplacement(dest: string, replacement: NonNullable<Source["replacements"]>[number]): void {
    const path = join(dest, relativePath(replacement.file));
    const old = Buffer.from(replacement.old);
    const updated = Buffer.from(replacement.new);
    const bytes = readFileSync(path);
    const chunks: Buffer[] = [];
    let offset = 0;
    let count = 0;
    for (let match = old.length ? bytes.indexOf(old) : -1; match !== -1; match = bytes.indexOf(old, offset)) {
        chunks.push(bytes.subarray(offset, match), updated);
        offset = match + old.length;
        count++;
    }
    if (!old.length || (replacement.count == null ? count === 0 : count !== replacement.count)) {
        throw Error(`${replacement.file}: replacement count ${count}, expected ${replacement.count ?? "at least one"} for ${JSON.stringify(replacement.old)}`);
    }
    chunks.push(bytes.subarray(offset));
    writeFileSync(path, Buffer.concat(chunks));
}

function installArchive(bytes: Buffer, source: Source, dest: string): void {
    const members = archiveFiles(source.archive_type, bytes);
    function read(name: string): Buffer {
        const member = members.get(name);
        if (!member) throw Error(`missing or non-regular archive member: ${name}`);
        return member();
    }
    function write(path: string, data: Buffer) {
        const full = join(dest, path);
        mkdirSync(dirname(full), { recursive: true });
        writeFileSync(full, data, { flag: "wx" });
    }
    const selections = (source.files ?? []).map(entry => ({
        entry, directory: "include_ext" in entry || "exclude" in entry || Boolean(entry.directory),
    }));
    for (const entry of source.dir_copies ?? []) selections.push({ entry, directory: true });
    for (const { entry, directory } of selections) {
        const from = relativePath(entry.from);
        const to = relativePath(entry.to, directory);
        if (!directory) {
            write(to, read(from));
            continue;
        }
        const prefix = from + "/";
        const excludes = (entry.exclude ?? []).map(path => relativePath(path));
        let count = 0;
        for (const member of members.keys()) {
            if (!member.startsWith(prefix)) continue;
            const rel = member.slice(prefix.length);
            if (excludes.some(path => rel === path || rel.startsWith(path + "/"))) continue;
            if (entry.include_ext != null && !entry.include_ext.includes(posix.extname(rel))) continue;
            write(join(to, rel), read(member));
            count++;
        }
        if (!count) throw Error(`no files matched directory: ${from}`);
    }
    const license = source.extract_license_html;
    if (license) write(relativePath(license.to), extractLicense(read(relativePath(license.from)), license.start, license.end));
    for (const replacement of source.replacements ?? []) applyReplacement(dest, replacement);
}

async function* download(url: URL): AsyncGenerator<Buffer | Uint8Array> {
    if (url.protocol === "file:") {
        yield* createReadStream(url);
        return;
    }
    const response = await fetch(url, { signal: AbortSignal.timeout(60_000) });
    if (!response.ok || !response.body) {
        await response.body?.cancel();
        throw Error(`download failed: ${response.status} ${response.statusText}`);
    }
    yield* response.body;
}

async function installSource(source: Source, dest: string): Promise<InstalledSource> {
    if (!["zip", "tar.gz"].includes(source.archive_type)) throw Error(`unsupported archive type: ${source.archive_type}`);
    if (source.archive_sha256 != null) requireHash(source.archive_sha256);
    const chunks: Buffer[] = [];
    let size = 0;
    for await (const chunk of download(new URL(source.url))) {
        size += chunk.length;
        if (size > archiveLimit) throw Error(`archive exceeds size limit: ${source.dest}`);
        chunks.push(Buffer.from(chunk));
    }
    const bytes = Buffer.concat(chunks, size);
    if (source.archive_sha256 != null) {
        const actual = sha256(bytes);
        if (actual !== source.archive_sha256) {
            throw Error(`archive SHA-256 mismatch for ${source.dest}: got ${actual}, expected ${source.archive_sha256}`);
        }
    }
    mkdirSync(dest, { recursive: true });
    installArchive(bytes, source, dest);
    const { files, digest } = inventory(dest);
    if (!files.length || digest !== source.content_sha256) {
        throw Error(`content SHA-256 mismatch for ${source.dest}: got ${digest}, expected ${source.content_sha256}`);
    }
    return { dest: source.dest, files, content_sha256: digest };
}

async function fetchSources(cwd: string, manifest: string, force: boolean, verify: boolean) {
    const vendor = checkedPath(cwd, vendorPath);
    const raw = readFileSync(resolve(cwd, manifest));
    const manifestHash = sha256(raw);
    const { schema, sources }: { schema: number; sources: Source[] } = JSON.parse(utf8.decode(raw));
    if (schema !== 1 || !Array.isArray(sources) || !sources.length) {
        throw Error("expected a schema 1 vendor manifest with at least one source");
    }
    const destinations: string[] = [];
    for (const source of sources) {
        const dest = sourceDir(source).toLowerCase();
        if (destinations.some(other => dest === other || dest.startsWith(other + "/") || other.startsWith(dest + "/"))) {
            throw Error(`overlapping source directory: ${source.dest}`);
        }
        destinations.push(dest);
        requireHash(source.content_sha256);
    }
    const existing = !force && matchStamp(vendor, manifestHash, sources, verify);
    if (existing) return { status: verify ? "verified" : "up to date", ...existing };
    if (verify) throw Error("installed vendor files do not match the manifest");

    mkdirSync(dirname(vendor), { recursive: true });
    const workspace = mkdtempSync(join(dirname(vendor), ".vendor-"));
    const staged = join(workspace, "vendor");
    const backup = join(workspace, "previous");
    let keepBackup = false;
    try {
        const installed: InstalledSource[] = [];
        for (const source of sources) installed.push(await installSource(source, join(staged, sourceDir(source))));
        const stamp: Stamp = { manifest_sha256: manifestHash, sources: installed };
        writeFileSync(join(staged, stampName), JSON.stringify(stamp, null, 2) + "\n", { flag: "wx" });
        // Publish the complete tree only after all sources have been verified.
        checkedPath(cwd, vendorPath);
        const hadVendor = Boolean(lstatSync(vendor, { throwIfNoEntry: false }));
        if (hadVendor) renameSync(vendor, backup);
        try {
            renameSync(staged, vendor);
        } catch (error) {
            if (hadVendor) {
                try {
                    if (lstatSync(vendor, { throwIfNoEntry: false })) throw Error("vendor path is occupied");
                    renameSync(backup, vendor);
                } catch {
                    keepBackup = true;
                    throw Error(`${error}; previous vendor tree preserved at ${backup}`);
                }
            }
            throw error;
        }
        return { status: "installed", ...stamp };
    } finally {
        if (!keepBackup) rmSync(workspace, { recursive: true, force: true });
    }
}

function clean(cwd: string): { status: string } {
    const paths = [vendorPath, "build", ".zeo-cache"].map(path => checkedPath(cwd, path));
    for (const path of paths) {
        const metadata = lstatSync(path, { throwIfNoEntry: false });
        if (!metadata) continue;
        if (!metadata.isDirectory()) throw Error(`expected a directory: ${path}`);
        rmSync(path, { recursive: true });
    }
    return { status: "cleaned" };
}

export async function main(args: string[], cwd: string): Promise<number> {
    let options;
    try {
        options = parseArgs({
            args,
            options: {
                manifest: { type: "string", default: "vendor.json" },
                json: { type: "boolean" },
                force: { type: "boolean" },
                clean: { type: "boolean" },
                "verify-only": { type: "boolean" },
                help: { type: "boolean", short: "h" },
            },
        }).values;
        if (options.help) {
            console.log("Usage: fetch_vendor [--manifest PATH] [--json] [--force | --clean | --verify-only]");
            return 0;
        }
        if ([options.force, options.clean, options["verify-only"]].filter(Boolean).length > 1) {
            throw Error("--force, --clean and --verify-only are mutually exclusive");
        }
    } catch (error) {
        console.error(`fetch_vendor: ${(error as Error).message}`);
        return 2;
    }
    try {
        const result = options.clean ? clean(cwd)
            : await fetchSources(cwd, options.manifest, Boolean(options.force), Boolean(options["verify-only"]));
        console.log(options.json ? JSON.stringify(result) : `Vendor sources ${result.status}.`);
        return 0;
    } catch (error) {
        const message = (error as Error).message;
        if (options.json) console.log(JSON.stringify({ status: "error", error: message }));
        else console.error(`fetch_vendor: ${message}`);
        return 1;
    }
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2), process.cwd());
