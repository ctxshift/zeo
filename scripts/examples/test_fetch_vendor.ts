import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { crc32, deflateRawSync, gzipSync } from "node:zlib";

const script = fileURLToPath(new URL("./fetch_vendor.ts", import.meta.url));
const files: Files = { "upstream/file.c": "original\n", "upstream/subdir/file.h": "header\n" };
type Files = Record<string, string>;

function contentHash(entries: Files): string {
    const digest = createHash("sha256");
    for (const name of Object.keys(entries).sort()) {
        const contents = Buffer.from(entries[name]);
        const length = Buffer.alloc(8);
        length.writeBigUInt64LE(BigInt(contents.length));
        digest.update(name + "\0").update(length).update(contents);
    }
    return digest.digest("hex");
}

function zip(entries: Files): Buffer {
    const local: Buffer[] = [];
    const central: Buffer[] = [];
    let offset = 0;
    for (const [name, value] of Object.entries(entries)) {
        const path = Buffer.from(name);
        const bytes = Buffer.from(value);
        const compressed = deflateRawSync(bytes);
        const header = Buffer.alloc(30);
        header.writeUInt32LE(0x04034b50);
        header.writeUInt16LE(20, 4);
        header.writeUInt16LE(0x800, 6);
        header.writeUInt16LE(8, 8);
        header.writeUInt32LE(crc32(bytes), 14);
        header.writeUInt32LE(compressed.length, 18);
        header.writeUInt32LE(bytes.length, 22);
        header.writeUInt16LE(path.length, 26);
        const record = Buffer.alloc(46);
        record.writeUInt32LE(0x02014b50);
        record.writeUInt16LE(20, 4);
        header.copy(record, 6, 4);
        record.writeUInt32LE(offset, 42);
        local.push(header, path, compressed);
        central.push(record, path);
        offset += header.length + path.length + compressed.length;
    }
    const directory = Buffer.concat(central);
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50);
    end.writeUInt16LE(central.length / 2, 8);
    end.writeUInt16LE(central.length / 2, 10);
    end.writeUInt32LE(directory.length, 12);
    end.writeUInt32LE(offset, 16);
    return Buffer.concat([...local, directory, end]);
}

function tarEntry(name: string, value: string, type = "0", link = ""): Buffer {
    const header = Buffer.alloc(512);
    const bytes = Buffer.from(value);
    header.write(name, 0, 100);
    header.write("0000644\0", 100);
    header.write(bytes.length.toString(8).padStart(11, "0") + "\0", 124);
    header.fill(32, 148, 156);
    header.write(type, 156);
    header.write(link, 157, 100);
    header.write("ustar\0", 257);
    header.write(header.reduce((sum, byte) => sum + byte, 0).toString(8).padStart(6, "0") + "\0 ", 148);
    return Buffer.concat([header, bytes, Buffer.alloc((512 - bytes.length % 512) % 512)]);
}

function tar(entries: Files): Buffer {
    return gzipSync(Buffer.concat([
        ...Object.entries(entries).map(([name, value]) => tarEntry(name, value)),
        Buffer.alloc(1024),
    ]));
}

function workspace(t: TestContext) {
    const cwd = mkdtempSync(join(tmpdir(), "zeo-vendor-"));
    t.after(() => rmSync(cwd, { recursive: true, force: true }));
    const vendor = join(cwd, "src/vendor");
    const dest = join(vendor, "library");
    const archive = join(cwd, "fixture.archive");
    return {
        cwd, vendor, dest, archive,
        fixture(kind = "zip", entries = files) {
            const bytes = kind === "zip" ? zip(entries) : tar(entries);
            writeFileSync(archive, bytes);
            return {
                url: pathToFileURL(archive).href,
                archive_type: kind,
                archive_sha256: createHash("sha256").update(bytes).digest("hex"),
                content_sha256: contentHash({ "file.c": files["upstream/file.c"] }),
                dest: "src/vendor/library",
                files: [{ from: "upstream/file.c", to: "file.c" }],
            };
        },
        manifest(source: object, name = "vendor.json") {
            writeFileSync(join(cwd, name), JSON.stringify({ schema: 1, sources: [source] }));
        },
        invoke(args: string[] = [], expected = 0) {
            const result = spawnSync(process.execPath, [script, "--json", ...args], { cwd, encoding: "utf8" });
            assert.ifError(result.error);
            assert.equal(result.status, expected, result.stdout + result.stderr);
            return JSON.parse(result.stdout);
        },
    };
}

test("fetch ZIP and verify", t => {
    const w = workspace(t);
    w.manifest(w.fixture(), "pinned.json");
    const args = ["--manifest", "pinned.json"];
    const stamp = w.invoke(args);
    assert.equal(stamp.status, "installed");
    assert.deepEqual(stamp.sources[0].files, ["file.c"]);
    assert.equal(readFileSync(join(w.dest, "file.c"), "utf8"), files["upstream/file.c"]);
    assert.equal(w.invoke([...args, "--verify-only"]).status, "verified");
    writeFileSync(join(w.dest, "file.c"), "tampered");
    w.invoke([...args, "--verify-only"], 1);
});

test("filter TAR directory copies by extension and exclusion", t => {
    const w = workspace(t);
    const source = w.fixture("tar.gz", { ...files, "upstream/skip.h": "skip", "upstream/README": "skip" });
    w.manifest({
        ...source,
        files: [],
        dir_copies: [{ from: "upstream", to: ".", include_ext: [".c", ".h"], exclude: ["skip.h"] }],
        content_sha256: contentHash({ "file.c": files["upstream/file.c"], "subdir/file.h": files["upstream/subdir/file.h"] }),
    });
    assert.deepEqual(w.invoke().sources[0].files, ["file.c", "subdir/file.h"]);
    assert.equal(readFileSync(join(w.dest, "subdir/file.h"), "utf8"), files["upstream/subdir/file.h"]);
});

test("reject an archive hash mismatch", t => {
    const w = workspace(t);
    w.manifest({ ...w.fixture(), archive_sha256: "0".repeat(64) });
    assert.match(w.invoke([], 1).error, /archive SHA-256 mismatch/);
    assert.equal(existsSync(w.vendor), false);
});

test("preserve the previous install when content validation fails", t => {
    const w = workspace(t);
    const source = w.fixture();
    w.manifest(source);
    w.invoke();
    const stampPath = join(w.vendor, ".vendor-stamp.json");
    const stamp = readFileSync(stampPath);
    w.manifest({ ...source, content_sha256: "0".repeat(64) });
    assert.match(w.invoke([], 1).error, /content SHA-256 mismatch/);
    assert.deepEqual(readFileSync(stampPath), stamp);
    assert.equal(readFileSync(join(w.dest, "file.c"), "utf8"), files["upstream/file.c"]);
});

test("apply byte replacements and validate match counts", t => {
    const w = workspace(t);
    const source = {
        ...w.fixture(), content_sha256: contentHash({ "file.c": "patched\n" }),
        replacements: [{ file: "file.c", old: "original", new: "patched", count: 1 }],
    };
    w.manifest(source);
    w.invoke();
    assert.equal(readFileSync(join(w.dest, "file.c"), "utf8"), "patched\n");
    source.replacements[0].count = 2;
    w.manifest(source);
    assert.match(w.invoke([], 1).error, /replacement count 1, expected 2/);
});

test("reuse and verify an installation without the archive", t => {
    const w = workspace(t);
    w.manifest(w.fixture());
    w.invoke();
    unlinkSync(w.archive);
    assert.equal(w.invoke().status, "up to date");
    assert.equal(w.invoke(["--verify-only"]).status, "verified");
    w.invoke(["--force"], 1);
    unlinkSync(join(w.dest, "file.c"));
    w.invoke([], 1);
});

test("reject archive traversal", t => {
    const w = workspace(t);
    w.manifest(w.fixture("zip", { ...files, "../escaped.c": "invalid" }));
    assert.match(w.invoke([], 1).error, /unsafe relative path/);
    assert.equal(existsSync(w.vendor), false);
});

test("reject a selected archive symlink", t => {
    const w = workspace(t);
    w.manifest({ ...w.fixture("tar.gz"), archive_sha256: undefined });
    writeFileSync(w.archive, gzipSync(Buffer.concat([
        tarEntry("upstream/file.c", "", "2", "../../outside"),
        Buffer.alloc(1024),
    ])));
    assert.match(w.invoke([], 1).error, /non-regular archive member/);
});

test("clean vendor, build and cache directories", t => {
    const w = workspace(t);
    w.manifest(w.fixture());
    w.invoke();
    const paths = ["build", ".zeo-cache"].map(name => join(w.cwd, name));
    for (const path of paths) mkdirSync(path);
    assert.equal(w.invoke(["--clean"]).status, "cleaned");
    for (const path of [w.vendor, ...paths]) assert.equal(existsSync(path), false);
    assert.equal(existsSync(join(w.cwd, "vendor.json")), true);
});

test("reject case-insensitive duplicates and reserved names in archives", t => {
    const w = workspace(t);
    w.manifest(w.fixture("zip", { ...files, "UPSTREAM/FILE.C": "duplicate" }));
    assert.match(w.invoke([], 1).error, /duplicate archive path/);
    w.manifest(w.fixture("zip", { ...files, "upstream/COM¹.txt": "reserved" }));
    assert.match(w.invoke([], 1).error, /unsafe relative path/);
});

test("validate ZIP member CRC even without an archive hash", t => {
    const w = workspace(t);
    w.manifest({ ...w.fixture(), archive_sha256: undefined });
    const bytes = readFileSync(w.archive);
    const central = bytes.readUInt32LE(bytes.length - 6);
    bytes.writeUInt32LE(0, central + 16);
    writeFileSync(w.archive, bytes);
    assert.match(w.invoke([], 1).error, /invalid ZIP contents/);
});

test("install TAR members named by a PAX extended header", t => {
    const w = workspace(t);
    const source = w.fixture("tar.gz");
    const record = " path=upstream/file.c\n";
    writeFileSync(w.archive, gzipSync(Buffer.concat([
        tarEntry("PaxHeader", (record.length + 2) + record, "x"),
        tarEntry("short-name", files["upstream/file.c"]),
        Buffer.alloc(1024),
    ])));
    w.manifest({ ...source, archive_sha256: undefined });
    assert.equal(w.invoke().status, "installed");
});

test("extract license markup and decode upstream HTML entities", t => {
    const w = workspace(t);
    const source = w.fixture("zip", {
        ...files, "upstream/license.html": "before<blockquote><b>License</b> &amp; &#169; 2000&ndash;2026</blockquote>after",
    });
    w.manifest({
        ...source,
        extract_license_html: { from: "upstream/license.html", to: "LICENSE", start: "<blockquote>", end: "</blockquote>" },
        content_sha256: contentHash({ LICENSE: "License & (c) 2000-2026\n", "file.c": files["upstream/file.c"] }),
    });
    assert.equal(w.invoke().status, "installed");
    assert.equal(readFileSync(join(w.dest, "LICENSE"), "utf8"), "License & (c) 2000-2026\n");
});

test("reject linked vendor paths before installing or cleaning", t => {
    const w = workspace(t);
    w.manifest(w.fixture());
    const target = join(w.cwd, "target");
    mkdirSync(target);
    mkdirSync(join(w.cwd, "build"));
    symlinkSync(target, join(w.cwd, "src"), process.platform === "win32" ? "junction" : "dir");
    assert.match(w.invoke([], 1).error, /unexpected link/);
    assert.match(w.invoke(["--clean"], 1).error, /unexpected link/);
    assert.equal(existsSync(join(target, "vendor")), false);
    assert.equal(existsSync(join(w.cwd, "build")), true);
});
