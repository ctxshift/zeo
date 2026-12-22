import { execFile } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { cli, require } from "./common.ts";

function run(zeo: string, cwd: string, args: string[], success = true) {
    return new Promise<{ stdout: string; stderr: string; status: number }>((done, fail) => {
        const options = { cwd, timeout: 90_000, killSignal: "SIGKILL", maxBuffer: 64 * 1024 * 1024, windowsHide: true } as const;
        execFile(zeo, args, options, (error, stdout, stderr) => {
            if (error && typeof error.code !== "number") {
                fail(error);
                return;
            }
            const status = error ? Number(error.code) : 0;
            if ((status === 0) !== success) {
                fail(new Error(`zeo ${args.join(" ")} exited ${status}\nstdout:\n${stdout}\nstderr:\n${stderr}`));
                return;
            }
            done({ stdout, stderr, status });
        });
    });
}

export function main(args: string[]): Promise<number> {
    return cli("wasi-http-init", "Check a fresh HTTP command template against private releases and a local server.", args, {
        zeo: { required: true },
    }, async ({ zeo }) => {
        const executable = resolve(zeo);
        const directory = mkdtempSync(join(tmpdir(), "zeo-http-init-"));
        try {
            const project = join(directory, "http-command");
            const inProject = (args: string[], success = true) => run(executable, project, args, success);
            await run(executable, directory, ["init", project, "--template", "wasi-http-command"]);
            const manifest = readFileSync(join(project, "package.toml"), "utf8");
            require(manifest.includes('package = "zeo-http", version = "0.2.5"'), "Unexpected zeo-http dependency");
            await inProject(["fmt", "--check"]);
            await inProject(["fmt", "tests/package.toml", "--check"]);
            await inProject(["fetch", "package.toml"]);
            await inProject(["fetch", "tests/package.toml"]);
            await inProject(["check", "--locked"]);
            const named = await inProject(["test", "--locked"]);
            require(named.stdout.includes("1 passed; 0 failed"), named.stdout);
            const explicit = await inProject(["test", "tests/package.toml", "--locked"]);
            require(explicit.stdout.includes("1 passed; 0 failed"), explicit.stdout);
            await inProject(["build", "--locked"]);

            const server = createServer((request, response) => {
                if (request.method !== "GET") {
                    response.writeHead(501).end();
                    return;
                }
                response.writeHead(200, { "Content-Length": 6, Connection: "close" });
                response.end("zeo-ok");
            });
            const listening = once(server, "listening");
            server.listen(0, "127.0.0.1");
            await listening;
            try {
                const address = server.address();
                require(address && typeof address === "object", "Expected a loopback address");
                const url = `http://127.0.0.1:${address.port}/`;
                const denied = await inProject(["run", "--locked", "--", url], false);
                require(denied.stderr.includes("pass --allow-net all to grant outbound HTTP"), denied.stderr);
                require(!denied.stderr.includes("matching implementation was not found"), denied.stderr);
                const allowed = await inProject(["run", "--locked", "--allow-net", "all", "--", url]);
                require(allowed.stdout.includes("HTTP 200 OK"), allowed.stdout);
                const missing = await inProject(["run", "--locked", "--allow-net", "all", "--"], false);
                require(missing.status === 6 && missing.stderr.includes("usage: app URL")
                    && !missing.stderr.includes("backtrace"), missing.stderr);
            } finally {
                await new Promise<void>((done, fail) => {
                    server.close((error) => error ? fail(error) : done());
                    server.closeAllConnections();
                });
            }
        } finally {
            rmSync(directory, { recursive: true, force: true });
        }
        console.log("Fresh WASI HTTP command template passed");
    });
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2));
