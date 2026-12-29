import assert from "node:assert/strict";
import { closeSync, fstatSync, openSync, readSync } from "node:fs";
import { join } from "node:path";
import { sha256 } from "../shared/harness.ts";

export type GeneratedPack = { sha: string; count: number };

export function parseGeneratedPack(fields: string[]): GeneratedPack {
    const [tag, sha, count] = fields;
    assert.equal(tag, "pack");
    assert.equal(fields.length, 3);
    assert.match(sha, /^[0-9a-f]{64}$/);
    assert.match(count, /^[0-9]+$/);
    const entries = Number(count);
    assert.ok(entries >= 1 && entries <= 64, "invalid generated pack entry count");
    return { sha, count: entries };
}

export class GeneratedPackReader {
    #cache: string;
    #bytes = Buffer.alloc(0);
    #offset = 0;
    #remaining = 0;

    constructor(cache: string) {
        this.#cache = cache;
    }

    begin(pack: GeneratedPack) {
        this.finish();
        const path = join(this.#cache, "generated-packs", pack.sha + ".pack");
        const handle = openSync(path, "r");
        try {
            const stat = fstatSync(handle);
            assert.ok(stat.isFile() && stat.size > 0 && stat.size <= 16 * 1024 * 1024, "invalid generated pack size");
            const data = Buffer.allocUnsafe(stat.size);
            let filled = 0;
            while (filled < data.length) {
                const received = readSync(handle, data, filled, data.length - filled, null);
                assert.ok(received, "truncated generated pack");
                filled += received;
            }
            assert.equal(readSync(handle, Buffer.alloc(1), 0, 1, null), 0, "generated pack grew during read");
            assert.equal(sha256(data), pack.sha, "generated pack checksum");
            this.#bytes = data;
            this.#offset = 0;
            this.#remaining = pack.count;
        } finally {
            closeSync(handle);
        }
    }

    take(sha: string): Buffer | undefined {
        if (this.#remaining === 0) return undefined;
        let length = 0;
        for (let shift = 0; ; shift += 7) {
            assert.ok(shift <= 21 && this.#offset < this.#bytes.length, "invalid packed unit length");
            const byte = this.#bytes[this.#offset++];
            length += (byte & 127) * 2 ** shift;
            if (byte < 128) break;
        }
        const end = this.#offset + length;
        assert.ok(end <= this.#bytes.length, "truncated packed unit");
        const bytes = this.#bytes.subarray(this.#offset, end);
        assert.equal(sha256(bytes), sha, "packed unit checksum");
        this.#offset = end;
        if (--this.#remaining === 0) assert.equal(end, this.#bytes.length, "trailing generated pack bytes");
        return bytes;
    }

    finish() {
        assert.equal(this.#remaining, 0, "missing packed unit records");
    }
}
