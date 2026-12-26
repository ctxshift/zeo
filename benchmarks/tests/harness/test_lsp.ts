import assert from "node:assert/strict";
import { readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { readJson } from "../../src/shared/harness.ts";
import { LspClient, measure } from "../../src/lsp/lsp.ts";
import { scratch } from "../../src/shared/specialty.ts";

test("rejects invalid UTF-8 in an otherwise valid LSP frame", async () => {
    const body = Buffer.concat([Buffer.from('{"jsonrpc":"2.0","id":1,"result":"'), Buffer.of(0xff), Buffer.from('"}')]);
    const frame = Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]);
    const client = new LspClient([process.execPath, "-e", "process.stdout.write(Buffer.from(process.argv[1], 'hex'))",
        frame.toString("hex")]);
    try {
        await assert.rejects(client.receive(row => row.id === 1), { code: "ERR_ENCODING_INVALID_ENCODED_DATA" });
    } finally {
        await client.close();
    }
});

test("missing server preserves a failure report", () => scratch("test-lsp-", async root => {
    const output = join(root, "reports");
    const { destination } = await measure(join(root, "missing"), output, "missing executable fixture", 1, 1);
    const report = readJson<{ success: boolean; error: string }>(destination);
    assert.equal(readdirSync(output).length, 1);
    assert.equal(report.success, false);
    assert.match(report.error, /ENOENT/);
}));

test("failed, timed-out and interrupted version probes preserve separate reports", () => scratch("test-lsp-", async root => {
    const server = join(root, "server"), output = join(root, "reports");
    writeFileSync(server, "fixture");
    for (const message of ["nonzero exit", "timed out", "benchmark interrupted"]) {
        const { report } = await measure(server, output, "failure fixture", 1, 1, {
            async checked(argv, options) {
                assert.deepEqual(argv, [server, "--version"]);
                assert.equal(options!.timeout, 10);
                throw new Error(message);
            },
            async sample() { assert.fail("sample ran after failed preflight"); },
        });
        assert.equal(report.success, false);
        assert.match(report.error!, new RegExp(message));
    }
    assert.equal(readdirSync(output).length, 3);
}));

test("interruption retains partial sample and its available median", () => scratch("test-lsp-", async root => {
    const server = join(root, "server");
    writeFileSync(server, "fixture");
    const responses = ["zeo-lsp fixture", "revision", ""];
    const { destination } = await measure(server, join(root, "reports"), "interrupted fixture", 2, 1, {
        async checked() { return { stdout: responses.shift()!, stderr: "", exit: 0, seconds: 0 }; },
        async sample(_server, _source, _count, row) {
            row.startup_ms = 12;
            throw new Error("benchmark interrupted");
        },
    });
    const report = readJson<{ success: boolean; error: string; samples: unknown[]; medians: unknown }>(destination);
    assert.equal(report.success, false);
    assert.deepEqual(report.samples, [{ startup_ms: 12 }]);
    assert.deepEqual(report.medians, { startup_ms: 12 });
    assert.match(report.error, /interrupted/);
}));
