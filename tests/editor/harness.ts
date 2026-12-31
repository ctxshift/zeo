import assert from "node:assert/strict";
import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { performance } from "node:perf_hooks";

export const repo = fileURLToPath(new URL("../../", import.meta.url));
const responseTimeout = 15_000;

// Tests inspect method-specific payloads, including partially populated errors.
type Message = {
    jsonrpc?: string;
    method?: string;
    id?: number;
    params?: any;
    result?: any;
    error?: any;
};

export class Client {
    private child: ChildProcessWithoutNullStreams;
    private closed: Promise<number | null>;
    private buffer = Buffer.alloc(0);
    private messages: Message[] = [];
    private failure?: Error;
    private wake?: () => void;
    private stderr = "";
    private nextId = 100;
    private shutdownComplete = false;

    constructor(lsp: string, cwd: string, tempDirectory = cwd) {
        this.child = spawn(lsp, [], {
            cwd,
            env: { ...process.env, TMPDIR: tempDirectory, TEMP: tempDirectory, TMP: tempDirectory },
            windowsHide: true,
            stdio: "pipe",
        });
        this.closed = new Promise((resolve) => {
            this.child.once("close", (code, signal) => {
                this.fail(new Error(`zeo-lsp closed (exit ${code}, signal ${signal})`));
                resolve(code);
            });
        });
        this.child.on("error", (error) => this.fail(error));
        this.child.stdin.on("error", (error) => this.fail(error));
        this.child.stderr.setEncoding("utf8").on("data", (chunk: string) => {
            this.stderr = (this.stderr + chunk).slice(-16_384);
        });
        this.child.stdout.on("data", (chunk: Buffer) => {
            try {
                this.readFrames(chunk);
            } catch (error) {
                this.fail(new Error("invalid zeo-lsp frame", { cause: error }));
            }
        });
    }

    private readFrames(chunk: Buffer) {
        this.buffer = Buffer.concat([this.buffer, chunk]);
        const separator = "\r\n\r\n";
        for (;;) {
            const end = this.buffer.indexOf(separator);
            if (end < 0) {
                assert.ok(this.buffer.length < 8192, "missing LSP header terminator");
                return;
            }
            const header = this.buffer.toString("ascii", 0, end);
            const lengths = [...header.matchAll(/^Content-Length: *(\d+)\r?$/gim)];
            assert.equal(lengths.length, 1, `invalid LSP header: ${header}`);
            const length = Number(lengths[0][1]);
            assert.ok(length > 0 && length <= 32 * 1024 * 1024, `invalid LSP body length: ${length}`);
            const start = end + separator.length;
            if (this.buffer.length < start + length) return;
            const message = JSON.parse(this.buffer.toString("utf8", start, start + length));
            assert.equal(message.jsonrpc, "2.0");
            this.messages.push(message);
            this.buffer = this.buffer.subarray(start + length);
            this.wake?.();
        }
    }

    private fail(error: Error) {
        this.failure ??= error;
        this.wake?.();
    }

    send(message: Message) {
        const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", ...message }));
        this.child.stdin.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]));
    }

    notify(method: string, params: unknown) {
        this.send({ method, params });
    }

    async receive(timeout = responseTimeout, label = "server message"): Promise<Message> {
        if (!this.messages.length && !this.failure) {
            await new Promise<void>((resolve) => {
                const timer = setTimeout(resolve, timeout);
                this.wake = () => {
                    clearTimeout(timer);
                    resolve();
                };
            });
            this.wake = undefined;
        }
        const message = this.messages.shift();
        if (message) return message;
        const detail = this.failure?.message ?? `timed out waiting for ${label} after ${timeout} ms`;
        throw new Error(this.stderr ? `${detail}\n${this.stderr}` : detail, { cause: this.failure });
    }

    private async waitFor(match: (message: Message) => boolean, timeout: number, label: string) {
        const deadline = performance.now() + timeout;
        const unmatched: string[] = [];
        try {
            do {
                const message = await this.receive(
                    Math.max(0, Math.ceil(deadline - performance.now())),
                    label,
                );
                if (match(message)) return message;
                unmatched.push(describe(message).slice(0, 2048));
                if (unmatched.length > 8) unmatched.shift();
            } while (performance.now() < deadline);
            throw new Error(`timed out waiting for ${label}\n${this.stderr}`);
        } catch (cause) {
            throw new Error(
                `Waiting for ${label} (budget ${timeout} ms)\nRecent unmatched messages:\n` +
                    (unmatched.length ? unmatched.join("\n") : "(none)"),
                { cause },
            );
        }
    }

    async request(method: string, params: unknown): Promise<Message> {
        const id = this.nextId++;
        this.send({ id, method, params });
        return this.waitFor((message) => message.id === id, responseTimeout, method);
    }

    async diagnostics(uri: string, version: number | undefined, timeout = responseTimeout): Promise<any[]> {
        const [diagnostics] = await this.diagnosticsFor([{ uri, version }], timeout);
        return diagnostics;
    }

    async diagnosticsFor(
        expected: readonly { uri: string; version: number | undefined }[],
        timeout = responseTimeout,
    ): Promise<any[][]> {
        const pending = new Map(expected.map(({ uri, version }) => [uri, version]));
        assert.ok(expected.length && pending.size === expected.length, "expected distinct diagnostic URIs");
        const received = new Map<string, any[]>();
        await this.waitFor(
            (message) => {
                if (message.method !== "textDocument/publishDiagnostics") return false;
                const { uri, version, diagnostics } = message.params;
                if (!pending.has(uri) || pending.get(uri) !== version) return false;
                assert.ok(Array.isArray(diagnostics), describe(message));
                received.set(uri, diagnostics);
                pending.delete(uri);
                return pending.size === 0;
            },
            timeout,
            "diagnostics for " +
                expected.map(({ uri, version }) => uri + " (version " + version + ")").join(", "),
        );
        return expected.map(({ uri }) => received.get(uri)!);
    }

    open(uri: string, text: string, version = 1) {
        this.notify("textDocument/didOpen", { textDocument: { uri, text, languageId: "zeo", version } });
    }

    change(uri: string, text: string, version: number) {
        this.notify("textDocument/didChange", { textDocument: { uri, version }, contentChanges: [{ text }] });
    }

    close(uri: string) {
        this.notify("textDocument/didClose", { textDocument: { uri } });
    }

    async shutdown() {
        const response = await this.request("shutdown", null);
        assert.equal(response.error, undefined, describe(response));
        assert.equal(response.result, null, describe(response));
        this.notify("exit", null);
        this.child.stdin.end();
        assert.equal(await this.waitForExit(), 0, this.stderr);
        this.shutdownComplete = true;
    }

    private async waitForExit() {
        let timer: NodeJS.Timeout | undefined;
        try {
            return await Promise.race([
                this.closed,
                new Promise<never>((_, reject) => {
                    timer = setTimeout(
                        () => reject(new Error(`zeo-lsp did not exit\n${this.stderr}`)),
                        responseTimeout,
                    );
                }),
            ]);
        } finally {
            clearTimeout(timer);
        }
    }

    async dispose() {
        if (!this.shutdownComplete) {
            this.child.kill();
            await this.waitForExit();
        }
    }
}

export function writeSource(path: string, source: string) {
    const importIntrinsic =
        extname(path) === ".zeo" && source.includes("intrinsic.") && !source.includes("use intrinsic;");
    writeFileSync(path, importIntrinsic ? `${source}\nuse intrinsic;\n` : source);
}

export class Workspace {
    readonly root: string;

    constructor(root: string) {
        this.root = root;
    }

    join(path: string) {
        return join(this.root, path);
    }

    uri(path: string) {
        return pathToFileURL(this.join(path)).href;
    }

    write(path: string, text: string) {
        const fullPath = this.join(path);
        mkdirSync(dirname(fullPath), { recursive: true });
        writeSource(fullPath, text);
        return fullPath;
    }
}

export class CoverageSkip extends Error {}

export class EditorTest {
    private root?: string;
    private clients: Client[] = [];
    private lsp: string;
    private compilerPath: string;
    readonly version: string;

    constructor(lsp: string, compilerPath: string, version: string) {
        this.lsp = lsp;
        this.compilerPath = compilerPath;
        this.version = version;
    }

    workspace(prefix: string) {
        this.root ??= mkdtempSync(join(realpathSync(tmpdir()), "zeo-editor-"));
        return new Workspace(mkdtempSync(join(this.root, `${prefix}-`)));
    }

    async client(params: Record<string, unknown> = {}, tempDirectory?: string) {
        const client = new Client(this.lsp, this.workspace("stdio").root, tempDirectory);
        this.clients.push(client);
        const response = await client.request("initialize", { capabilities: {}, ...params });
        assert.equal(response.result?.capabilities?.positionEncoding, "utf-16", describe(response));
        client.notify("initialized", {});
        return client;
    }

    compiler(args: string[], cwd = repo) {
        return runCompiler(this.compilerPath, args, cwd);
    }

    async dispose() {
        const results = await Promise.allSettled(this.clients.map((client) => client.dispose()));
        const errors = results.flatMap((result) => (result.status === "rejected" ? [result.reason] : []));
        if (errors.length) throw new AggregateError(errors, "zeo-lsp cleanup failed");
        if (this.root) rmSync(this.root, { recursive: true, maxRetries: 3 });
    }
}

export function runCompiler(executable: string, args: string[], cwd = repo) {
    const result = spawnSync(executable, args, {
        cwd,
        windowsHide: true,
        encoding: "utf8",
        timeout: 45_000,
        maxBuffer: 16 * 1024 * 1024,
    });
    if (result.error) throw new Error(`${executable} ${args.join(" ")} failed`, { cause: result.error });
    assert.equal(result.signal, null, `${executable} terminated\n${result.stderr}`);
    return result;
}

const cases = new Map<string, (test: EditorTest) => Promise<void> | void>();
export function testCase(name: string, run: (test: EditorTest) => Promise<void> | void) {
    assert.ok(!cases.has(name), `duplicate editor test: ${name}`);
    cases.set(name, run);
}
export { cases };

export function describe(value: unknown) {
    return typeof value === "string" ? value : JSON.stringify(value);
}
