const SECURITY_HEADERS = {
    "Cross-Origin-Opener-Policy": "same-origin",
    "Cross-Origin-Embedder-Policy": "require-corp",
    "Cross-Origin-Resource-Policy": "same-origin",
};

function applyIsolationHeaders(headers) {
    headers.set("Cross-Origin-Opener-Policy", "same-origin");
    headers.set("Cross-Origin-Embedder-Policy", "require-corp");
}

function applyVmHeaders(headers, cacheControl) {
    headers.set("Cross-Origin-Opener-Policy", SECURITY_HEADERS["Cross-Origin-Opener-Policy"]);
    headers.set("Cross-Origin-Embedder-Policy", SECURITY_HEADERS["Cross-Origin-Embedder-Policy"]);
    headers.set("Cross-Origin-Resource-Policy", SECURITY_HEADERS["Cross-Origin-Resource-Policy"]);
    if (cacheControl) {
        headers.set("Cache-Control", cacheControl);
    }
}

function fallbackContentType(rel) {
    if (rel.endsWith(".wasm")) return "application/wasm";
    if (rel.endsWith(".js") || rel.endsWith(".mjs")) return "application/javascript; charset=utf-8";
    if (rel.endsWith(".html")) return "text/html; charset=utf-8";
    if (rel.endsWith(".css")) return "text/css; charset=utf-8";
    if (rel.endsWith(".gz")) return "application/gzip";
    if (rel.endsWith(".br")) return "application/octet-stream";
    if (rel.endsWith(".json")) return "application/json; charset=utf-8";
    return "application/octet-stream";
}

function errorResponse(status, message, extraHeaders = {}) {
    const headers = new Headers(extraHeaders);
    headers.set("Content-Type", "text/plain; charset=utf-8");
    applyVmHeaders(headers, "no-store");
    return new Response(message, { status, headers });
}

function validateVmRelativePath(rawPath) {
    if (rawPath === "") return "index.html";
    let decoded;
    try {
        decoded = decodeURIComponent(rawPath);
    } catch {
        return null;
    }
    if (decoded === "") return "index.html";
    if (decoded.includes("\0") || decoded.includes("\\")) return null;
    const parts = decoded.split("/");
    if (parts.some((part) => part === "" || part === "." || part === "..")) {
        return null;
    }
    return decoded;
}

async function handlePlaygroundHtml(request, env) {
    const res = await env.ASSETS.fetch(request);
    const headers = new Headers(res.headers);
    applyIsolationHeaders(headers);
    return new Response(res.body, {
        status: res.status,
        statusText: res.statusText,
        headers,
    });
}

async function handlePlaygroundVm(request, env, url) {
    if (request.method !== "GET" && request.method !== "HEAD") {
        return errorResponse(405, "Method Not Allowed", { Allow: "GET, HEAD" });
    }

    const rawRel = url.pathname.slice("/playground/vm/".length);
    const rel = validateVmRelativePath(rawRel);
    if (!rel) {
        return errorResponse(400, "Bad Request");
    }

    if (!env.PLAYGROUND_VM) {
        const headers = new Headers();
        headers.set("Content-Type", "application/json; charset=utf-8");
        applyVmHeaders(headers, "no-store");
        return new Response(
            JSON.stringify({ error: "Playground VM storage is not configured." }),
            { status: 503, headers },
        );
    }

    const key = `playground/vm/${rel}`;
    const isBrotli = rel.endsWith(".br");
    const isZblk = rel.endsWith(".zblk");
    const cacheControl = rel.startsWith("assets/")
        ? "public, max-age=31536000, immutable"
        : isBrotli || isZblk
            ? "public, max-age=300, no-transform"
            : "public, max-age=300";

    if (request.method === "HEAD") {
        const object = await env.PLAYGROUND_VM.head(key);
        if (!object) {
            return errorResponse(404, "Not Found");
        }
        const headers = new Headers();
        if (typeof object.writeHttpMetadata === "function") {
            object.writeHttpMetadata(headers);
        }
        if (!headers.has("Content-Type")) {
            headers.set("Content-Type", fallbackContentType(rel));
        }
        if (isBrotli) {
            headers.set("Content-Encoding", "br");
            headers.set("Vary", "Accept-Encoding");
        }
        if (object.httpEtag) {
            headers.set("ETag", object.httpEtag);
        }
        headers.set("Accept-Ranges", "bytes");
        headers.set("Content-Length", String(object.size));
        applyVmHeaders(headers, cacheControl);
        return new Response(null, { status: 200, headers });
    }

    const object = await env.PLAYGROUND_VM.get(key, {
        onlyIf: request.headers,
        range: request.headers,
    });
    if (!object) {
        return errorResponse(404, "Not Found");
    }
    if (object.body == null) {
        const headers = new Headers();
        if (object.httpEtag) {
            headers.set("ETag", object.httpEtag);
        }
        applyVmHeaders(headers, cacheControl);
        return new Response(null, { status: 304, headers });
    }

    const headers = new Headers();
    if (typeof object.writeHttpMetadata === "function") {
        object.writeHttpMetadata(headers);
    }
    if (!headers.has("Content-Type")) {
        headers.set("Content-Type", fallbackContentType(rel));
    }
    if (object.httpEtag) {
        headers.set("ETag", object.httpEtag);
    }
    headers.set("Accept-Ranges", "bytes");
    if (isBrotli) {
        headers.set("Content-Encoding", "br");
        headers.set("Vary", "Accept-Encoding");
    }
    applyVmHeaders(headers, cacheControl);

    let status = 200;
    if (request.headers.has("range") && object.range) {
        let offset;
        let length;
        if (typeof object.range.suffix === "number") {
            length = Math.min(object.range.suffix, object.size);
            offset = object.size - length;
        } else {
            offset = object.range.offset ?? 0;
            length = object.range.length ?? (object.size - offset);
        }
        const end = offset + length - 1;
        headers.set("Content-Range", `bytes ${offset}-${end}/${object.size}`);
        headers.set("Content-Length", String(length));
        status = 206;
    } else {
        headers.set("Content-Length", String(object.size));
    }

    const init = { status, headers };
    if (isBrotli) {
        init.encodeBody = "manual";
    }
    return new Response(object.body, init);
}

export async function handleRequest(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/playground" || url.pathname === "/playground.html") {
        return handlePlaygroundHtml(request, env);
    }
    if (url.pathname === "/playground/vm") {
        return new Response(null, {
            status: 301,
            headers: {
                Location: `/playground/vm/${url.search}`,
            },
        });
    }
    if (url.pathname.startsWith("/playground/vm/")) {
        return handlePlaygroundVm(request, env, url);
    }
    return env.ASSETS.fetch(request);
}

export default { fetch: handleRequest };
