import assert from "node:assert/strict";
import { wasmFunction, wasmEqual, invoke, wasmResult, memoryExport, growMemory64 } from "../core-wasm.ts";
import { instantiateCore, compile64, instantiateBytes } from "../wasm-support.ts";
import { readFileSync } from "node:fs";
import { succeed } from "../support.ts";
import type { Suite } from "../run.ts";

const SOURCE = `
use intrinsic;

struct Row { marker: u8, stamp: u64 }

export C fn heap_rows(out: RawPtr<Row>, capacity: usize) -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var rows = match intrinsic.storage.heap(Row, &heap, 1) {
        Result.Ok(v) => move v, Result.Err(_) => return -1,
    };
    defer intrinsic.storage.end(move rows);
    defer { intrinsic.storage.clear(&mut rows); }
    // Keep the adjoining allocation live so growth must preserve it and move the rows.
    var neighbor = intrinsic.mem.allocate_heap_or_panic(&heap, 32, 91);
    defer intrinsic.mem.release(move neighbor);
    _ = intrinsic.storage.push(&mut rows, Row { marker: 1, stamp: 4294967297 });
    match intrinsic.storage.grow(&mut rows, capacity) {
        Result.Err(_) => {
            if intrinsic.storage.capacity(&rows) == 1 && intrinsic.storage.len(&rows) == 1
                && intrinsic.storage.get(&rows, 0).stamp == 4294967297 { return -2; }
            return -3;
        }
        Result.Ok => {}
    }
    const sentinel = intrinsic.mem.slice(&neighbor);
    if sentinel[31] != 91 { return -6; }
    match intrinsic.storage.push(&mut rows, Row { marker: 2, stamp: 4294967298 }) {
        Result.Err(r) => {
            if r.stamp == 4294967298 { return 1; }
            return -4;
        }
        Result.Ok => {}
    }
    intrinsic.storage.get_mut(&mut rows, 1).marker = 3;
    unsafe { intrinsic.storage.copy_to_raw(&rows, out); }
    return match intrinsic.storage.pop(&mut rows) {
        Option.Some(r) => intrinsic.num.assert_exact(i32, r.marker),
        Option.None => -5,
    };
}

export C fn narrow(mode: i32) -> i32 {
    var backing = [intrinsic.region.storage(i8); 1];
    var v = intrinsic.storage.fixed(&mut backing);
    defer intrinsic.storage.end(move v);
    if mode == 1 { return intrinsic.num.assert_exact(i32, *intrinsic.storage.get(&v, 0)); }
    match intrinsic.storage.pop(&mut v) {
        Option.Some(_) => return 1, Option.None => {}
    }
    _ = intrinsic.storage.push(&mut v, -100);
    if mode == 2 { return 0; }
    var rejected: i32 = 0;
    match intrinsic.storage.push(&mut v, -7) {
        Result.Err(r) => { rejected = intrinsic.num.assert_exact(i32, r); }
        Result.Ok => {}
    }
    return match intrinsic.storage.pop(&mut v) {
        Option.Some(n) => intrinsic.num.assert_exact(i32, n) + rejected, Option.None => 2,
    };
}

resource struct Handle { id: i32 }
fn release(item: Handle) -> i32 {
    const id = item.id;
    unsafe { intrinsic.ownership.assume_released(move item); }
    return id;
}
export C fn fixed_owner() -> i32 {
    var backing = [intrinsic.region.storage(Handle); 1];
    var slots = intrinsic.storage.fixed(&mut backing);
    defer intrinsic.storage.end(move slots);
    var score: i32 = 0;
    match intrinsic.storage.push(&mut slots, Handle { id: 17 }) {
        Result.Ok => {}
        Result.Err(b) => return release(move b),
    }
    match intrinsic.storage.push(&mut slots, Handle { id: 33 }) {
        Result.Ok => {}
        Result.Err(rejected) => { score += release(move rejected); }
    }
    match intrinsic.storage.pop(&mut slots) {
        Option.None => return -2,
        Option.Some(item) => { score += release(move item); }
    }
    match intrinsic.storage.grow(&mut slots, 2) {
        Result.Ok => return -3, Result.Err(_) => return score,
    }
}
`;

export const cases: Suite = {
    direct_wasm_vectors_preserve_aligned_values_and_ownership(context) {
        for (const backend of ["direct-wasm", "c"]) {
            const workspace = context.workspace();
            const [, instance] = instantiateCore(context, workspace, SOURCE, backend, true);
            const rows = wasmFunction(instance, "heap_rows", ["i32", "i32"], ["i32"]);
            const memory = memoryExport(instance, "memory");
            const out = Number(memory.grow(1) * 65536);
            wasmEqual(wasmResult(invoke(rows, out, -1)), -2);
            // The byte count fits in wasm32, but these pages plus live memory exceed 4 GiB.
            const exhausting_capacity = Math.floor((65_534 * 65_536) / 24);
            wasmEqual(wasmResult(invoke(rows, out, exhausting_capacity)), -2);
            wasmEqual(wasmResult(invoke(rows, out, 1)), 1);
            wasmEqual(wasmResult(invoke(rows, out, 3000)), 3);
            const view = new DataView(memory.buffer, Number(out), 32);
            wasmEqual([view.getUint8(0), view.getUint8(16)], [1, 3]);
            wasmEqual(view.getBigUint64(8, true), 4_294_967_297n);
            wasmEqual(view.getBigUint64(24, true), 4_294_967_298n);
            const owners = wasmFunction(instance, "fixed_owner", [], ["i32"]);
            wasmEqual(wasmResult(invoke(owners)), 50);
            const narrow = wasmFunction(instance, "narrow", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(narrow, 0)), -107);
            assert.ok(invoke(narrow, 1).trap !== undefined);
            assert.ok(invoke(narrow, 2).trap !== undefined);
        }
    },
    memory64_vector_growth_moves_and_preserves_slots(context) {
        const workspace = context.workspace();
        workspace.write("input.zeo", SOURCE);
        for (const checks of [true, false]) {
            succeed(compile64(context, workspace, "direct-wasm", checks, ["-o", "module.wasm"]));
            const bytes = readFileSync(workspace.path("module.wasm"));
            const [instance] = instantiateBytes(bytes);
            const rows = wasmFunction(instance, "heap_rows", ["i64", "i64"], ["i32"]);
            const memory = memoryExport(instance, "memory");
            const out = growMemory64(memory, 1n) * 65_536n;
            wasmEqual(wasmResult(invoke(rows, out, -1)), -2);
            wasmEqual(wasmResult(invoke(rows, out, 3000)), 3);
            const view = new DataView(memory.buffer, Number(out), 32);
            wasmEqual([view.getUint8(0), view.getUint8(16)], [1, 3]);
            wasmEqual(view.getBigUint64(8, true), 4_294_967_297n);
            wasmEqual(view.getBigUint64(24, true), 4_294_967_298n);
        }
    },
};
