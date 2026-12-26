import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { cpus, machine } from "node:os";
import { join, resolve } from "node:path";
import { cli, digest, maxBuffer, median, now, runCli, sha256 } from "../shared/harness.ts";
import { deadline, liveProcess } from "../shared/live_process.ts";
import { dumps } from "../shared/report_paths.ts";
import { checked, countOption, cpu, host, option, repo, textOption, windows } from "../shared/specialty.ts";

type Message = { id?: number; method?: string; params?: { version?: number; diagnostics: unknown[] }; error?: { code: number } };
type Sample = { startup_ms?: number; edit_diagnostic_ms?: number; cancel_ack_ms?: number; resident_bytes?: number | null };

async function residentBytes(pid: number): Promise<number | null> {
    if (windows) {
        const args = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
            `(Get-Process -Id ${pid} -ErrorAction Stop).WorkingSet64`];
        try {
            const { stdout } = await checked(args, { timeout: 10 });
            const bytes = Number(stdout.trim());
            return Number.isSafeInteger(bytes) && bytes > 0 ? bytes : null;
        } catch {
            return null;
        }
    }
    if (process.platform !== "linux") return null;
    const status = readFileSync(`/proc/${pid}/status`, "utf8");
    const rss = /^VmRSS:\s+(\d+) kB/m.exec(status);
    return rss ? Number(rss[1]) * 1024 : null;
}

const utf8 = new TextDecoder("utf-8", { fatal: true });

export class LspClient {
    readonly process;
    readonly chunks;
    buffer = Buffer.alloc(0);

    constructor(command: string[]) {
        this.process = liveProcess(command);
        this.chunks = this.process.child.stdout[Symbol.asyncIterator]();
    }

    send(method: string, params: unknown, id?: number): void {
        const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", method, params, id }));
        this.process.child.stdin.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]));
    }

    async fill(): Promise<void> {
        const { done, value } = await this.chunks.next();
        if (done) throw this.process.status().error ?? new Error("server closed stdout");
        this.buffer = Buffer.concat([this.buffer, value]);
    }

    async read(): Promise<Message> {
        let end = this.buffer.indexOf("\r\n\r\n");
        while (end < 0) {
            if (this.buffer.length > 8192) throw new Error("LSP response headers are too large");
            await this.fill();
            end = this.buffer.indexOf("\r\n\r\n");
        }
        const headers = this.buffer.subarray(0, end).toString("ascii");
        const length = /^content-length:[ \t]*(\d+)[ \t]*$/im.exec(headers);
        const bytes = length ? Number(length[1]) : 0;
        if (!bytes || bytes > maxBuffer) throw new Error("invalid LSP Content-Length");
        const start = end + 4;
        while (this.buffer.length < start + bytes) await this.fill();
        const message = JSON.parse(utf8.decode(this.buffer.subarray(start, start + bytes)));
        this.buffer = this.buffer.subarray(start + bytes);
        return message;
    }

    async receive(predicate: (message: Message) => boolean): Promise<Message> {
        const end = now() + 30;
        for (;;) {
            const message = await deadline(this.read(), (end - now()) * 1000, "timed out waiting for LSP response");
            if (predicate(message)) return message;
            if (now() >= end) throw new Error("timed out waiting for LSP response");
        }
    }

    async diagnostics(version: number): Promise<unknown[]> {
        const message = await this.receive(row => row.method === "textDocument/publishDiagnostics" && row.params?.version === version);
        return message.params!.diagnostics;
    }

    async close(): Promise<void> {
        this.process.kill();
        await this.process.closed;
    }
}

async function sample(server: string, source: string, functions: number, result: Sample): Promise<void> {
    const start = now(), client = new LspClient([server]);
    try {
        client.send("initialize", { capabilities: {} }, 1);
        const initialized = await client.receive(row => row.id === 1);
        if (initialized.error) throw new Error(JSON.stringify(initialized));
        result.startup_ms = (now() - start) * 1000;
        client.send("initialized", {});
        const uri = "untitled:lsp-benchmark.zeo";
        client.send("textDocument/didOpen", { textDocument: { uri, languageId: "zeo", version: 1, text: source } });
        if ((await client.diagnostics(1)).length) throw new Error("valid corpus produced diagnostics");
        result.resident_bytes = await residentBytes(client.process.child.pid!);

        const editStarted = now();
        client.send("textDocument/didChange", { textDocument: { uri, version: 2 },
            contentChanges: [{ text: source.replace("return value;", "return missing;") }] });
        if (!(await client.diagnostics(2)).length) throw new Error("invalid edit produced no diagnostic");
        result.edit_diagnostic_ms = (now() - editStarted) * 1000;

        client.send("textDocument/completion", { textDocument: { uri }, position: { line: functions + 1, character: 43 } }, 2);
        const cancelStarted = now();
        client.send("$/cancelRequest", { id: 2 });
        const response = await client.receive(row => row.id === 2);
        if (response.error?.code !== -32800) throw new Error(`completion was not cancelled: ${JSON.stringify(response)}`);
        result.cancel_ack_ms = (now() - cancelStarted) * 1000;
        client.send("shutdown", null, 3);
        if ((await client.receive(row => row.id === 3)).error) throw new Error("shutdown request failed");
        client.send("exit", null);
        const closed = await client.process.wait(30_000);
        if (closed.exit !== 0) throw new Error(`server shutdown failed: ${closed.stderr}`);
    } finally {
        await client.close();
    }
}

export async function measure(server: string, output: string, notes: string, samples: number, functions: number,
    operations = { sample, checked }) {
    const source = "// Unicode: λ 😀\r\n" + Array.from({ length: functions }, (_, index) =>
        `fn function_${index}(value:i32)->i32 { return value + ${index}; }\r\n`).join("")
        + "fn main()->i32 { const value=42; return value; }\r\n";
    const definitions = {
        startup_ms: "process creation through initialize response; fresh process, warm OS caches allowed",
        edit_diagnostic_ms: "full invalid edit send through versioned diagnostic; includes debounce",
        cancel_ack_ms: "immediate cancellation send through -32800 response; queued/active timing not distinguished",
        resident_bytes: "current working set (Windows) or VmRSS (Linux) after initial valid diagnostics",
    };
    const report = {
        schema: "zeo.lsp-benchmark.v1", timestamp: new Date().toISOString(),
        host: { system: host(), machine: machine(), processor: cpu(), cpu_count: cpus().length || null, node: process.version },
        notes, server_sha256: null as string | null, server_version: null as string | null, harness_sha256: digest(import.meta.filename),
        checkout_revision: null as string | null, checkout_dirty: null as boolean | null,
        corpus: { functions, files: 1, bytes: Buffer.byteLength(source), sha256: sha256(source), line_endings: "CRLF" },
        definitions, samples: [] as Sample[], success: false, error: undefined as string | undefined,
        medians: {} as Record<string, number>,
    };
    try {
        report.server_sha256 = digest(server);
        report.server_version = (await operations.checked([server, "--version"], { timeout: 10 })).stdout.trim();
        report.checkout_revision = (await operations.checked(["git", "rev-parse", "HEAD"], { cwd: repo, timeout: 10 })).stdout.trim();
        report.checkout_dirty = Boolean((await operations.checked(["git", "status", "--porcelain", "--untracked-files=no"], { cwd: repo, timeout: 10 })).stdout);
        for (let index = 0; index < samples; index++) {
            const row = {};
            report.samples.push(row);
            await operations.sample(server, source, functions, row);
        }
        report.success = true;
    } catch (error) {
        report.error = String(error);
    }
    for (const key of Object.keys(definitions) as (keyof Sample)[]) {
        const value = median(report.samples.map(row => row[key]).filter(item => typeof item === "number"));
        if (value !== null) report.medians[key] = value;
    }
    const data = dumps(report) + "\n";
    mkdirSync(output, { recursive: true });
    const stem = `${report.timestamp.replaceAll(":", "-")}-${sha256(data).slice(0, 12)}`;
    for (let suffix = 0; ; suffix++) {
        const destination = join(output, stem + (suffix ? "-" + suffix : "") + ".json");
        try {
            writeFileSync(destination, data, { flag: "wx" });
            return { destination, report };
        } catch (error) {
            if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
        }
    }
}

await runCli(import.meta.main, async () => {
    const args = cli("src/lsp/lsp.ts --server PATH --notes TEXT [--samples N] [--functions N] [--output DIR]", {
        server: textOption, notes: textOption, samples: countOption(5), functions: countOption(1000),
        output: option(join(repo, "artifacts/benchmarks/lsp")),
    });
    if (!args) return 0;
    const { destination, report } = await measure(resolve(args.required("server")), resolve(args.required("output")),
        args.required("notes"), Number(args.required("samples")), Number(args.required("functions")));
    console.log(destination);
    console.log(JSON.stringify(report.medians));
    if (report.error) console.error(report.error);
    return report.success ? 0 : 1;
});
