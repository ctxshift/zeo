import assert from "node:assert/strict";
import { test } from "node:test";
import worker, { handleRequest } from "./site-worker.mjs";

function makeMockEnv(objects = {}) {
    const store = new Map(
        Object.entries(objects).map(([key, spec]) => [
            key,
            {
                bytes: typeof spec.body === "string" ? new TextEncoder().encode(spec.body) : spec.body,
                etag: spec.etag ?? `"etag-${key}"`,
                httpMetadata: spec.contentType ? { contentType: spec.contentType } : {},
            },
        ]),
    );

    const buildMeta = (entry) => ({
        size: entry.bytes.byteLength,
        httpEtag: entry.etag,
        writeHttpMetadata(headers) {
            if (entry.httpMetadata.contentType) {
                headers.set("Content-Type", entry.httpMetadata.contentType);
            }
        },
    });

    const parseRange = (header, size) => {
        const m = /^bytes=(\d+)-(\d*)$/.exec(header.trim());
        if (!m) return null;
        const offset = Number(m[1]);
        const end = m[2] === "" ? size - 1 : Math.min(size - 1, Number(m[2]));
        if (offset > end || offset >= size) return null;
        return { offset, length: end - offset + 1 };
    };

    return {
        ASSETS: {
            async fetch(request) {
                const { pathname } = new URL(request.url);
                if (pathname === "/playground" || pathname === "/playground.html") {
                    return new Response("<h1>Playground</h1>", {
                        status: 200,
                        headers: { "Content-Type": "text/html; charset=utf-8" },
                    });
                }
                return new Response(`asset:${pathname}`, { status: 200 });
            },
        },
        PLAYGROUND_VM: {
            async head(key) {
                const entry = store.get(key);
                return entry ? buildMeta(entry) : null;
            },
            async get(key, options = {}) {
                const entry = store.get(key);
                if (!entry) return null;
                const inm = options.onlyIf?.get?.("if-none-match");
                if (inm && inm === entry.etag) {
                    return { ...buildMeta(entry), body: undefined };
                }
                const rangeHeader = options.range?.get?.("range");
                let slice = entry.bytes;
                let range;
                if (rangeHeader) {
                    range = parseRange(rangeHeader, entry.bytes.byteLength);
                    if (range) {
                        slice = entry.bytes.subarray(range.offset, range.offset + range.length);
                    }
                }
                return {
                    ...buildMeta(entry),
                    range,
                    body: new ReadableStream({
                        start(controller) {
                            controller.enqueue(slice);
                            controller.close();
                        },
                    }),
                };
            },
        },
    };
}

test("default export exposes fetch and adds COOP/COEP to /playground and /playground.html", async () => {
    const env = makeMockEnv();
    for (const path of ["/playground", "/playground.html"]) {
        const res = await worker.fetch(new Request(`https://zeolang.com${path}`), env);
        assert.equal(res.status, 200);
        assert.equal(res.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
        assert.equal(res.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
        assert.equal(await res.text(), "<h1>Playground</h1>");
    }
});

test("non-playground assets fall through untouched", async () => {
    const env = makeMockEnv();
    const res = await handleRequest(new Request("https://zeolang.com/tour.html"), env);
    assert.equal(res.status, 200);
    assert.equal(res.headers.get("Cross-Origin-Opener-Policy"), null);
    assert.equal(await res.text(), "asset:/tour.html");
});

test("/playground/vm redirects 301 to /playground/vm/ preserving query string", async () => {
    const env = makeMockEnv();
    const res = await handleRequest(new Request("https://zeolang.com/playground/vm?distro=desktop"), env);
    assert.equal(res.status, 301);
    assert.equal(res.headers.get("Location"), "/playground/vm/?distro=desktop");
});

test("/playground/vm/ serves index.html, assets/*, and vmlinux.wasm with expected headers", async () => {
    const env = makeMockEnv({
        "playground/vm/index.html": { body: "<!doctype html><title>VM</title>" },
        "playground/vm/assets/wm-test.js": { body: "export const ok = true;" },
        "playground/vm/vmlinux.wasm": { body: new Uint8Array([0x00, 0x61, 0x73, 0x6d]) },
    });

    const idx = await handleRequest(new Request("https://zeolang.com/playground/vm/"), env);
    assert.equal(idx.status, 200);
    assert.equal(idx.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
    assert.equal(idx.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
    assert.equal(idx.headers.get("Cross-Origin-Resource-Policy"), "same-origin");
    assert.equal(idx.headers.get("Content-Type"), "text/html; charset=utf-8");
    assert.equal(idx.headers.get("ETag"), '"etag-playground/vm/index.html"');
    assert.equal(idx.headers.get("Cache-Control"), "public, max-age=300");
    assert.equal(await idx.text(), "<!doctype html><title>VM</title>");

    const asset = await handleRequest(new Request("https://zeolang.com/playground/vm/assets/wm-test.js"), env);
    assert.equal(asset.status, 200);
    assert.equal(asset.headers.get("Content-Type"), "application/javascript; charset=utf-8");
    assert.equal(asset.headers.get("Cache-Control"), "public, max-age=31536000, immutable");
    assert.equal(await asset.text(), "export const ok = true;");

    const wasm = await handleRequest(new Request("https://zeolang.com/playground/vm/vmlinux.wasm"), env);
    assert.equal(wasm.status, 200);
    assert.equal(wasm.headers.get("Content-Type"), "application/wasm");
    assert.deepEqual(new Uint8Array(await wasm.arrayBuffer()), new Uint8Array([0x00, 0x61, 0x73, 0x6d]));
});

test("/playground/vm/ enforces traversal validation, allowed methods, 404, and 503", async () => {
    const env = makeMockEnv({ "playground/vm/index.html": { body: "ok" } });

    const encodedSlash = await handleRequest(new Request("https://zeolang.com/playground/vm/..%2Fsecret"), env);
    assert.equal(encodedSlash.status, 400);

    const emptySeg = await handleRequest(new Request("https://zeolang.com/playground/vm//secret"), env);
    assert.equal(emptySeg.status, 400);

    const backslash = await handleRequest(new Request("https://zeolang.com/playground/vm/a%5Cb"), env);
    assert.equal(backslash.status, 400);

    const post = await handleRequest(
        new Request("https://zeolang.com/playground/vm/index.html", { method: "POST" }),
        env,
    );
    assert.equal(post.status, 405);
    assert.equal(post.headers.get("Allow"), "GET, HEAD");

    const missing = await handleRequest(new Request("https://zeolang.com/playground/vm/missing.bin"), env);
    assert.equal(missing.status, 404);

    const unconfigured = await handleRequest(new Request("https://zeolang.com/playground/vm/"), { ASSETS: env.ASSETS });
    assert.equal(unconfigured.status, 503);
});

test("/playground/vm/ handles HEAD, Range 206, and If-None-Match 304", async () => {
    const env = makeMockEnv({
        "playground/vm/desktop.ext4.gz": { body: "0123456789", etag: '"disk-etag"' },
    });

    const headRes = await handleRequest(
        new Request("https://zeolang.com/playground/vm/desktop.ext4.gz", { method: "HEAD" }),
        env,
    );
    assert.equal(headRes.status, 200);
    assert.equal(headRes.headers.get("Content-Length"), "10");
    assert.equal(headRes.headers.get("Content-Type"), "application/gzip");
    assert.equal(headRes.headers.get("Accept-Ranges"), "bytes");
    assert.equal((await headRes.arrayBuffer()).byteLength, 0);

    const rangeRes = await handleRequest(
        new Request("https://zeolang.com/playground/vm/desktop.ext4.gz", {
            headers: { Range: "bytes=0-3" },
        }),
        env,
    );
    assert.equal(rangeRes.status, 206);
    assert.equal(rangeRes.headers.get("Content-Range"), "bytes 0-3/10");
    assert.equal(rangeRes.headers.get("Content-Length"), "4");
    assert.equal(await rangeRes.text(), "0123");

    const notModified = await handleRequest(
        new Request("https://zeolang.com/playground/vm/desktop.ext4.gz", {
            headers: { "If-None-Match": '"disk-etag"' },
        }),
        env,
    );
    assert.equal(notModified.status, 304);
    assert.equal(notModified.headers.get("ETag"), '"disk-etag"');
    assert.equal(notModified.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
});

test("/playground/vm/ serves .br assets with Content-Encoding: br, Vary, and no-transform", async () => {
    const rawBr = new Uint8Array([0x06, 0x7a, 0x65, 0x6f]);
    const env = makeMockEnv({
        "playground/vm/desktop.ext4.br": { body: rawBr, etag: '"br-etag"' },
    });

    const headRes = await handleRequest(
        new Request("https://zeolang.com/playground/vm/desktop.ext4.br", { method: "HEAD" }),
        env,
    );
    assert.equal(headRes.status, 200);
    assert.equal(headRes.headers.get("Content-Encoding"), "br");
    assert.equal(headRes.headers.get("Content-Type"), "application/octet-stream");
    assert.equal(headRes.headers.get("Vary"), "Accept-Encoding");
    assert.equal(headRes.headers.get("Cache-Control"), "public, max-age=300, no-transform");
    assert.equal(headRes.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
    assert.equal(headRes.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
    assert.equal(headRes.headers.get("Cross-Origin-Resource-Policy"), "same-origin");

    const getRes = await handleRequest(new Request("https://zeolang.com/playground/vm/desktop.ext4.br"), env);
    assert.equal(getRes.status, 200);
    assert.equal(getRes.headers.get("Content-Encoding"), "br");
    assert.equal(getRes.headers.get("Content-Type"), "application/octet-stream");
    assert.equal(getRes.headers.get("Vary"), "Accept-Encoding");
    assert.equal(getRes.headers.get("Cache-Control"), "public, max-age=300, no-transform");
    assert.equal(getRes.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
    assert.equal(getRes.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
    assert.equal(getRes.headers.get("Cross-Origin-Resource-Policy"), "same-origin");
    assert.deepEqual(new Uint8Array(await getRes.arrayBuffer()), rawBr);
});

test("/playground/vm/ serves .zblk assets with Range 206, no Content-Encoding, and no-transform", async () => {
    const rawZblk = new Uint8Array([0x5a, 0x42, 0x4c, 0x4b, 0x01, 0x00, 0x00, 0x00]);
    const env = makeMockEnv({
        "playground/vm/desktop.ext4.zblk": { body: rawZblk, etag: '"zblk-etag"' },
    });

    const headRes = await handleRequest(
        new Request("https://zeolang.com/playground/vm/desktop.ext4.zblk", { method: "HEAD" }),
        env,
    );
    assert.equal(headRes.status, 200);
    assert.equal(headRes.headers.get("Content-Encoding"), null);
    assert.equal(headRes.headers.get("Content-Type"), "application/octet-stream");
    assert.equal(headRes.headers.get("Accept-Ranges"), "bytes");
    assert.equal(headRes.headers.get("Content-Length"), "8");
    assert.equal(headRes.headers.get("Cache-Control"), "public, max-age=300, no-transform");
    assert.equal(headRes.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
    assert.equal(headRes.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
    assert.equal(headRes.headers.get("Cross-Origin-Resource-Policy"), "same-origin");

    const getRes = await handleRequest(new Request("https://zeolang.com/playground/vm/desktop.ext4.zblk"), env);
    assert.equal(getRes.status, 200);
    assert.equal(getRes.headers.get("Content-Encoding"), null);
    assert.equal(getRes.headers.get("Content-Type"), "application/octet-stream");
    assert.equal(getRes.headers.get("Accept-Ranges"), "bytes");
    assert.equal(getRes.headers.get("Cache-Control"), "public, max-age=300, no-transform");
    assert.deepEqual(new Uint8Array(await getRes.arrayBuffer()), rawZblk);

    const rangeRes = await handleRequest(
        new Request("https://zeolang.com/playground/vm/desktop.ext4.zblk", {
            headers: { Range: "bytes=0-3" },
        }),
        env,
    );
    assert.equal(rangeRes.status, 206);
    assert.equal(rangeRes.headers.get("Content-Encoding"), null);
    assert.equal(rangeRes.headers.get("Content-Type"), "application/octet-stream");
    assert.equal(rangeRes.headers.get("Accept-Ranges"), "bytes");
    assert.equal(rangeRes.headers.get("Content-Range"), "bytes 0-3/8");
    assert.equal(rangeRes.headers.get("Content-Length"), "4");
    assert.equal(rangeRes.headers.get("Cache-Control"), "public, max-age=300, no-transform");
    assert.equal(rangeRes.headers.get("Cross-Origin-Opener-Policy"), "same-origin");
    assert.equal(rangeRes.headers.get("Cross-Origin-Embedder-Policy"), "require-corp");
    assert.equal(rangeRes.headers.get("Cross-Origin-Resource-Policy"), "same-origin");
    assert.deepEqual(new Uint8Array(await rangeRes.arrayBuffer()), rawZblk.subarray(0, 4));
});
