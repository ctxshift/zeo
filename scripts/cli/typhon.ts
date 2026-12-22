// Exercise the wasm32 embedding ABI in two independently compiled modules.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

type Typhon = {
    memory: WebAssembly.Memory;
    typhon_make_small_int(value: bigint): number;
    typhon_as_small_int(word: number): bigint;
    typhon_word_bytes(): number;
    typhon_sched_init(base: number): void;
    typhon_sched_proc_result(base: number, pid: number): number;
    typhon_sched_spawn(base: number, heap: number, size: number): number;
    typhon_sched_send(base: number, pid: number, word: number): number;
    typhon_gc_collect(descriptor: number, to: number, size: number, roots: number, count: number): number;
    typhon_dist_trust_trusted(): number;
    typhon_dist_trust_restricted(): number;
};

function exercise(file: string) {
    const module = new WebAssembly.Module(readFileSync(file));
    assert.deepEqual(WebAssembly.Module.imports(module), [
        { module: "env", name: "typhon_host_monotonic_ns", kind: "function" },
    ]);
    const exports = WebAssembly.Module.exports(module)
        // Clang can expose its private mutable stack pointer.
        .filter(({ name, kind }) => !(name === "__stack_pointer" && kind === "global"))
        .map(({ name, kind }) => [name, kind])
        .sort(([a], [b]) => a.localeCompare(b));
    const clock = { typhon_host_monotonic_ns: () => 123456789n };
    const api = new WebAssembly.Instance(module, { env: clock }).exports as Typhon;
    const base = api.memory.grow(32) * 65536;
    const heap = base + 1024 * 1024;
    const values = [-123n, 0n, 42n];
    const words = values.map(value => api.typhon_make_small_int(value));
    assert.equal(api.typhon_word_bytes(), 4);
    assert.deepEqual(words.map(word => api.typhon_as_small_int(word)), values);

    api.typhon_sched_init(base);
    const nil = api.typhon_sched_proc_result(base, 0);
    const first = api.typhon_sched_spawn(base, heap, 128);
    const second = api.typhon_sched_spawn(base, heap + 512, 128);
    assert.deepEqual([first, second], [1, 2]);
    const sent = api.typhon_sched_send(base, first, words[2]);
    assert.equal(sent, 1);
    const rejected = api.typhon_sched_send(base, 999, words[0]);
    assert.equal(rejected, 0);
    const register = api.typhon_sched_proc_result(base, first);

    const descriptor = heap + 2048;
    const to = heap + 4096;
    const roots = heap + 8192;
    const from = heap + 16384;
    const view = new DataView(api.memory.buffer);
    // Mirror init_in_buffer's wasm32 repr(C) fields in fresh zeroed memory.
    const end = from + 128 * 4;
    [from, from, end, end, 128].forEach((word, index) => {
        view.setUint32(descriptor + 4 * index, word, true);
    });
    view.setInt32(roots, words[2], true);
    const reclaimed = api.typhon_gc_collect(descriptor, to, 128, roots, 1);
    assert.equal(reclaimed, 0);
    assert.equal(view.getInt32(roots, true), words[2]);
    // Populate the new heap with one live cons and two dead words.
    // The second wasm32 ProcessHeap field is htop (see Typhon's repr(C) ABI).
    view.setUint32(descriptor + 4, to + 16, true);
    view.setInt32(to, words[2], true);
    view.setInt32(to + 4, nil, true);
    view.setUint32(roots, to | 1, true);
    const next = heap + 12288;
    assert.equal(api.typhon_gc_collect(descriptor, next, 128, roots, 1), 2);
    assert.equal(view.getUint32(roots, true), next | 1);
    assert.equal(view.getInt32(next, true), words[2]);
    assert.equal(view.getInt32(next + 4, true), nil);
    return {
        exports, words, nil, register,
        trusted: api.typhon_dist_trust_trusted(),
        restricted: api.typhon_dist_trust_restricted(),
    };
}

export function main(args: string[]) {
    if (args.length === 1 && args[0] === "--help") {
        return console.log("Usage: verify typhon-wasm C_BUILT.wasm DIRECT_BUILT.wasm");
    }
    const [reference, direct] = args;
    if (!reference || !direct) throw new Error("expected C-built and direct-built Typhon wasm32 modules");
    assert.deepEqual(exercise(direct), exercise(reference));
    console.log("Typhon wasm32 term, scheduler, messaging and collection exports passed");
}
