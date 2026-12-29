import assert from "node:assert/strict";
import { test } from "node:test";
import { parseReplayIndex, runCompileSchedule } from "../../src/build/msvc_compile_replay.ts";
import { sha256 } from "../../src/shared/harness.ts";

test("authenticates exact generated index bytes before parsing", () => {
    const body = "snapshot\tidentity\tinput\r\nunit\tprogram.c\tlabel\tbyte-digest\n";
    const header = `zeo-cg-index-v4\t${sha256(body)}\n`;
    assert.deepEqual(parseReplayIndex(Buffer.from(header + body)), [
        ["snapshot", "identity", "input"],
        ["unit", "program.c", "label", "byte-digest"],
    ]);
    for (const damaged of [body.replace("label", "other"), body.replace("\r\n", "\n"), body.trimEnd()]) {
        assert.throws(() => parseReplayIndex(Buffer.from(header + damaged)), /generated index checksum/);
    }
});

for (const mode of ["grouped", "rolling"] as const) {
    test(`${mode} stops dispatch and awaits active children on failure`, { timeout: 5_000 }, async () => {
        const original = new Error("first compile error");
        const active = Promise.withResolvers<void>();
        const cancelled = Promise.withResolvers<void>();
        const failedClosed = Promise.withResolvers<void>();
        const closed = Promise.withResolvers<void>();
        const started: number[] = [];
        let settled = false;
        const result = runCompileSchedule(mode, [0, 1, 2, 3], 2, async (entry, control) => {
            started.push(entry);
            if (entry === 0) {
                await active.promise;
                control.fail(original);
                await failedClosed.promise;
                throw original;
            }
            control.signal.addEventListener("abort", () => cancelled.resolve(), { once: true });
            active.resolve();
            await closed.promise;
            throw new Error("cancelled compile");
        }).finally(() => { settled = true; });
        const rejected = assert.rejects(result, error => error === original);
        await cancelled.promise;
        assert.deepEqual(started, [0, 1]);
        assert.equal(settled, false);
        failedClosed.resolve();
        await new Promise<void>(resolve => setImmediate(resolve));
        assert.equal(settled, false);
        closed.resolve();
        await rejected;
        assert.deepEqual(started, [0, 1]);
    });
}
