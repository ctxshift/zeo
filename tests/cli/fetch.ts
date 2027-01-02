import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { createServer } from "node:http";
import { isMainThread, Worker, workerData } from "node:worker_threads";
import { gzipSync } from "node:zlib";
import { describe, success } from "./support.ts";
import type { Suite } from "./support.ts";

const dependency = (name: string) =>
    `[dependencies]\n${name} = { registry = "fixture", package = "${name}", version = "0.1.0" }\n`;
const manifest = (name: string) =>
    `manifest-version = 1\n[package]\nname = "${name}"\nversion = "0.1.0"\nsource-root = "src"\n`;

function entry(path: string, text: string, type = "0"): Buffer {
    const content = Buffer.from(text);
    const record = Buffer.alloc(512 + 512 * Math.ceil(content.length / 512));
    record.write(path);
    record.write("0000644", 100);
    record.write(content.length.toString(8).padStart(11, "0"), 124);
    record.fill(32, 148, 156);
    record.write(type, 156);
    record.write("ustar", 257);
    record.write(record.subarray(0, 512).reduce((a, b) => a + b).toString(8).padStart(6, "0") + "\0 ", 148);
    content.copy(record, 512);
    return record;
}

if (!isMainThread && workerData?.fetchServer) {
    const state = new Int32Array(workerData.fetchServer);
    const server = createServer((req, res) => {
        Atomics.add(state, 1, 1);
        const route = /^\/(good|changed|escape|link|duplicate|corrupt|checksum)\/fixture\/(leaf|parent)\/0\.1\.0\.tar\.gz$/.exec(req.url ?? "");
        if (!route) return res.writeHead(404).end();
        const [, mode, name] = route;
        const files = [
            entry("package.toml", manifest(name) + (name === "parent" ? dependency("leaf") : "")),
            entry("src/lib.zeo", `pub fn answer() -> i32 { return ${mode === "changed" ? 43 : 42}; }\n`),
        ];
        if (mode === "escape") files.push(entry("../escaped", "bad"));
        if (mode === "link") files.push(entry("src/link", "", "2"));
        if (mode === "duplicate") files.push(files[1]);
        const archive = gzipSync(Buffer.concat([...files, Buffer.alloc(1024)]));
        if (mode === "corrupt") archive[0] ^= 1;
        if (mode === "checksum") archive[archive.length - 8] ^= 1;
        res.end(archive);
    });
    server.listen(0, "127.0.0.1", () => {
        const address = server.address();
        assert.ok(address && typeof address === "object");
        Atomics.store(state, 0, address.port);
        Atomics.notify(state, 0);
    });
}

export const fetchCases: Suite = {
    preserves_existing_project_and_rejects_invalid_options({ zeo, write, path }) {
        success(zeo(["init", "example"]));
        const original = readFileSync(path("example/package.toml"), "utf8");
        assert.match(original, /zeo-std/);
        write("example/keep", "local edits");
        assert.equal(zeo(["init", "example"]).status, 1);
        assert.equal(readFileSync(path("example/package.toml"), "utf8"), original);
        assert.equal(readFileSync(path("example/keep"), "utf8"), "local edits");
        const linker = zeo(["build", "example/package.toml", "--linker", "unknown"]);
        assert.equal(linker.status, 1, describe(linker));
        assert.match(linker.stderr, /unsupported linker 'unknown'; expected auto, system, lld, or mold/);
        const env = zeo(["env", "powershell"]);
        if (process.platform === "win32") {
            assert.match(success(env), /Launch-VsDevShell\.ps1.*-Arch amd64/i);
        } else {
            assert.equal(env.status, 1, describe(env));
            assert.match(env.stderr, /Windows/);
        }
        assert.match(success(zeo(["fetch", "--help"])), /--registry-url URL.*--github-repo OWNER\/REPO/);
    },
    checks_archive_and_lock_before_installing({ zeo, write, path }) {
        const state = new Int32Array(new SharedArrayBuffer(8));
        const worker = new Worker(import.meta.filename, { workerData: { fetchServer: state.buffer } });
        try {
            assert.notEqual(Atomics.wait(state, 0, 0, 10_000), "timed-out");
            const fetch = (mode: string, cache = mode) => zeo(["fetch", "package.toml", "--package-cache", cache,
                "--registry-url", `http://127.0.0.1:${Atomics.load(state, 0)}/${mode}`]);
            write("package.toml", manifest("app") + dependency("parent"));
            write("src/main.zeo", "fn main() -> i32 { return 0; }");
            success(fetch("good"));
            const lock = readFileSync(path("package.lock"), "utf8");
            assert.match(lock, /leaf/);
            assert.equal(Atomics.load(state, 1), 2);
            assert.equal(zeo(["lock", "package.toml", "--package-cache", "empty"]).status, 1);
            assert.equal(readFileSync(path("package.lock"), "utf8"), lock);
            success(zeo(["lock", "package.toml", "--package-cache", "good"]));
            assert.equal(readFileSync(path("package.lock"), "utf8"), lock);
            success(fetch("changed", "good"));
            assert.equal(Atomics.load(state, 1), 2);
            write("good/fixture/leaf/0.1.0/src/lib.zeo", "pub fn answer() -> i32 { return 99; }");
            assert.equal(fetch("good").status, 1);
            assert.equal(Atomics.load(state, 1), 2);
            assert.equal(readFileSync(path("package.lock"), "utf8"), lock);
            for (const mode of ["changed", "escape", "link", "duplicate", "corrupt", "checksum"]) {
                const result = fetch(mode);
                assert.notEqual(result.status, 0, describe(result));
                assert.equal(readFileSync(path("package.lock"), "utf8"), lock);
                const parent = path(`${mode}/fixture/parent`);
                if (existsSync(parent)) assert.deepEqual(readdirSync(parent), []);
                assert.equal(existsSync(path(`${mode}/fixture/parent/0.1.0`)), false);
            }
        } finally {
            void worker.terminate();
        }
    },
};
