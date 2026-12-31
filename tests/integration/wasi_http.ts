import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createConnection, createServer, type Server } from "node:net";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { describe, read, reject, root, succeed, write, type Context } from "./support.ts";
import { wasiTrial } from "./wasm-support.ts";
import type { Suite } from "./run.ts";

const host = "127.0.0.1";

async function loopbackListener(): Promise<{ server: Server; port: number }> {
    const server = createServer();
    server.listen(0, host);
    await once(server, "listening");
    const address = server.address();
    assert.ok(address && typeof address !== "string");
    return { server, port: address.port };
}

async function close(server: Server): Promise<void> {
    await new Promise<void>((resolve, reject) =>
        server.close((error) => (error ? reject(error) : resolve())),
    );
}

async function request(port: number): Promise<string> {
    const socket = createConnection({ host, port });
    socket.setEncoding("utf8");
    socket.setTimeout(5_000, () => socket.destroy(new Error("HTTP response timed out")));
    socket.once("connect", () =>
        socket.write("GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    );
    let response = "";
    for await (const chunk of socket) response += chunk;
    return response;
}

function checkResponse(response: string): void {
    assert.match(response, /^HTTP\/1\.1 200/, response);
    const boundary = response.indexOf("\r\n\r\n");
    assert.ok(boundary >= 0, response);
    assert.ok(response.slice(boundary + 4).includes("ok\n"), response);
}

async function shutdown(port: number): Promise<void> {
    const socket = createConnection({ host, port });
    socket.setTimeout(2_000, () => socket.destroy(new Error("shutdown connection timed out")));
    try {
        await once(socket, "connect");
    } finally {
        socket.destroy();
    }
}

async function serve(context: Context, version: string): Promise<void> {
    const validator = context.wasmTool("validator");
    const trial = wasiTrial(context, `wasi:http/service@${version}`);
    const manifest = trial.path("package.toml");
    write(manifest, `wasi-sources = ['src/native/http.c']\n${read(manifest)}wit-bindings = 'native'\n`);
    write(trial.path("src/native/http.c"), read(join(root, "tests/fixtures/http_native_service.c")));
    trial.source(
        "export C fn http_probe_status() -> u16 { return 200; } export C fn http_probe_outbound_enabled() -> i32 { return 0; }",
    );
    const artifact = trial.build("iteration");
    const wit = context.exec(validator, ["component", "wit", artifact]);
    succeed(wit);
    assert.ok(wit.stdout.includes(`export wasi:http/handler@${version};`), describe(wit));
    assert.ok(wit.stdout.includes(`import wasi:http/client@${version};`), describe(wit));

    const occupied = await loopbackListener();
    try {
        const denied = context.zeo(["serve", "--target", "app", "--addr", `${host}:${occupied.port}`], {
            cwd: trial.directory,
        });
        reject(denied);
        assert.match(denied.stderr, /pass --allow-net all to grant outbound HTTP/, describe(denied));
    } finally {
        await close(occupied.server);
    }

    const http = await loopbackListener();
    const stop = await loopbackListener();
    await Promise.all([close(http.server), close(stop.server)]);
    const child = spawn(
        context.compiler,
        [
            "serve",
            "--target",
            "app",
            "--addr",
            `${host}:${http.port}`,
            "--shutdown-addr",
            `${host}:${stop.port}`,
            "--allow-net",
            "all",
        ],
        { cwd: trial.directory, windowsHide: true, stdio: ["ignore", "ignore", "pipe"] },
    );
    const exit = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((resolve, reject) => {
        child.once("close", (code, signal) => resolve({ code, signal }));
        child.once("error", reject);
    });
    // The service may exit while the readiness probe is sleeping.
    void exit.catch(() => {});
    let diagnostics = "";
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk: string) => (diagnostics += chunk));
    try {
        let response: string | undefined;
        const deadline = performance.now() + 30_000;
        while (performance.now() < deadline && child.exitCode === null && child.signalCode === null) {
            try {
                response = await request(http.port);
                break;
            } catch (error) {
                if ((error as NodeJS.ErrnoException).code !== "ECONNREFUSED") throw error;
                await delay(100);
            }
        }
        assert.ok(response, `Wasmtime did not start HTTP service within 30 seconds:\n${diagnostics}`);
        checkResponse(response);
        await Promise.all(Array.from({ length: 8 }, async () => checkResponse(await request(http.port))));
        await shutdown(stop.port);
        const timer = new AbortController();
        try {
            const result = await Promise.race([exit, delay(15_000, undefined, { signal: timer.signal })]);
            assert.deepEqual(result, { code: 0, signal: null }, diagnostics);
        } finally {
            timer.abort();
        }
    } finally {
        if (child.exitCode === null && child.signalCode === null) {
            await shutdown(stop.port).catch(() => {});
            child.kill();
        }
        const timer = new AbortController();
        try {
            await Promise.race([exit.catch(() => {}), delay(5_000, undefined, { signal: timer.signal })]);
        } finally {
            timer.abort();
            write(trial.path("server-stderr.txt"), diagnostics);
        }
    }
}

export const cases: Suite = {
    native_wit_adapter_serves_http_with_zeo_export: (context) => serve(context, "0.3.0"),
    native_wit_adapter_serves_http_031_with_zeo_export: (context) => serve(context, "0.3.1"),
};
