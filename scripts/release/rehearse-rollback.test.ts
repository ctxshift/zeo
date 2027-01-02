import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { checkTranscript } from "./check-cutover.ts";
import { LSP_INITIALIZE, readLspFrame, type Host } from "./evidence.ts";
import { checkNativeImage } from "./native-image.ts";
import { probeLsp } from "./rehearse-rollback.ts";
import { document, executableFixture, frame, initializeReply, lspFixture, scratch, VERSION, write } from "./test-fixtures.ts";

test("native image validation requires an ELF entry and aligned ARM64 instructions", t => {
    const path = join(scratch(t), "image");
    for (const [host, offset, entry] of [
        ["linux-x64", 24, 0], ["linux-arm64", 24, 257], ["windows-arm64", 104, 4097], ["macos-arm64", 112, 257],
    ] as const) {
        const image = executableFixture(host);
        image.writeUInt32LE(entry, offset);
        write(path, image);
        assert.throws(() => checkNativeImage(path, host), /complete native executable/, host);
    }
});

test("native image validation rejects magic-only, mismatched, and truncated executables", t => {
    const path = join(scratch(t), "image");
    const pairs: [Host, Host][] = [["linux-x64", "linux-arm64"], ["windows-x64", "windows-arm64"], ["macos-arm64", "macos-arm64"]];
    for (const [host, other] of pairs) {
        const wrong = executableFixture(other);
        if (host === "macos-arm64") wrong.writeUInt32LE(0x1000007, 4);
        const valid = executableFixture(host);
        for (const invalid of [wrong, valid.subarray(0, 4), valid.subarray(0, 250)]) {
            write(path, invalid);
            assert.throws(() => checkNativeImage(path, host), /complete native executable/, host);
        }
    }
});

test("rejects invalid response encoding and transcript types", t => {
    const { events, stdout } = lspFixture();
    const encoded = Buffer.from("\ufeff" + JSON.stringify(initializeReply), "utf16le");
    assert.throws(() => readLspFrame(frame(encoded), true), /utf-8/i);
    const directory = scratch(t);
    write(join(directory, "lsp.stdout"), stdout);
    const path = join(directory, "lsp.transcript.json");
    const transcript = JSON.stringify(events);
    for (const invalid of ["true", "1.0"]) {
        const forged = transcript.replace('"received":{"jsonrpc":"2.0","id":1', '"received":{"jsonrpc":"2.0","id":' + invalid);
        assert.notEqual(forged, transcript);
        assert.throws(() => checkTranscript(directory, write(path, forged), VERSION), /unexpected retained/);
    }
});

const server = String.raw`
import assert from "node:assert/strict";
import { appendFileSync, writeSync } from "node:fs";

let buffer = Buffer.alloc(0);
const input = process.stdin[Symbol.asyncIterator]();
async function receive() {
    for (;;) {
        const header = buffer.indexOf("\r\n\r\n");
        if (header >= 0) {
            const length = Number(buffer.toString("ascii", 0, header).split(":")[1]);
            const end = header + 4 + length;
            if (buffer.length >= end) {
                const message = JSON.parse(buffer.toString("utf8", header + 4, end));
                buffer = buffer.subarray(end);
                return message;
            }
        }
        const next = await input.next();
        assert.ok(!next.done, "unexpected EOF");
        buffer = Buffer.concat([buffer, next.value]);
    }
}
function send(id, result) {
    const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", id, result }));
    const frame = Buffer.concat([Buffer.from("content-length: " + body.length + "\r\nContent-Type: test/fixture\r\n\r\n"), body]);
    appendFileSync("actual.bin", frame);
    writeSync(1, frame);
}
assert.equal((await receive()).method, "initialize");
send(1, { serverInfo: { name: "zeo-lsp", version: "0.3.5" }, capabilities: {} });
const mode = process.argv[1];
if (mode === "unsolicited") {
    send(2, null);
    // Let the client finish writing before it rejects the unsolicited reply.
    while (!(await input.next()).done) {}
} else {
    assert.equal((await receive()).method, "initialized");
    const shutdown = await receive();
    assert.equal(shutdown.method, "shutdown");
    send(shutdown.id, null);
    assert.equal((await receive()).method, "exit");
    if (mode === "needs-eof") while (!(await input.next()).done) {}
}
process.stdin.destroy();
`;

test("interactive LSP preserves original frames and requires shutdown then exit", async t => {
    const root = scratch(t);
    for (const [mode, error] of [["normal", undefined], ["unsolicited", /unexpected LSP reply/],
        ["needs-eof", /stdin still open/]] as const) {
        const directory = join(root, mode);
        mkdirSync(directory);
        const argv = [process.execPath, "--input-type=module", "-e", server, mode];
        if (error) {
            await assert.rejects(probeLsp(directory, argv, VERSION, mode === "needs-eof" ? 1 : 5), error);
            continue;
        }
        await probeLsp(directory, argv, VERSION, 5);
        assert.deepEqual(readFileSync(join(directory, "lsp.stdout")), readFileSync(join(directory, "actual.bin")));
        const path = join(directory, "lsp.transcript.json");
        checkTranscript(directory, write(path, readFileSync(path)), VERSION);
        const events = readJsonArray(path);
        events.at(-1)!.stdin_open = false;
        assert.throws(() => checkTranscript(directory, document(path, events), VERSION), /unexpected retained/);
    }
});

function readJsonArray(path: string): Record<string, unknown>[] {
    return JSON.parse(readFileSync(path, "utf8"));
}

test("interactive LSP rejects a server that waits for EOF before its first reply", async t => {
    const directory = scratch(t);
    const { stdout } = lspFixture();
    const program = "process.stdin.resume(); process.stdin.on('end', () => process.stdout.write(Buffer.from("
        + JSON.stringify(stdout.toString("base64")) + ", 'base64')));";
    const argv = [process.execPath, "-e", program];
    const exited = spawnSync(argv[0], argv.slice(1), { input: "", timeout: 5000 });
    assert.equal(exited.status, 0);
    assert.deepEqual(exited.stdout, stdout);
    await assert.rejects(probeLsp(directory, argv, VERSION, 0.5), /stdin still open/);
    assert.deepEqual(readJsonArray(join(directory, "lsp.transcript.json")), [{ sent: LSP_INITIALIZE }]);
});
