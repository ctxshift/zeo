import assert from "node:assert/strict";
import { wasmFunction, wasmEqual, invoke, wasmResult, memoryExport } from "../core-wasm.ts";
import { instantiateCore, compile64, instantiateBytes } from "../wasm-support.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { read, succeed, root } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    direct_wasm_constructs_raw_slices_and_traps_on_checked_null_data(context) {
        const source = `
use intrinsic;
export C fn exercise(len: u32, valid: i32) -> i32 {
    const owner: u8 = 42;
    unsafe {
        const data = if valid != 0 { intrinsic.mem.raw_ref(&owner) } else { intrinsic.mem.raw_null() };
        const bytes = intrinsic.mem.slice_from_raw(
            intrinsic.mem.lease(&owner), data, intrinsic.num.assert_exact(usize, len));
        if intrinsic.mem.len(bytes) == 0 {
            if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(bytes)) { return -1; }
            return 0;
        }
        if valid != 0 { return intrinsic.num.assert_exact(i32, bytes[0]); }
        return 1;
    }
}`;
        for (const checks of [true, false]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, "direct-wasm", checks);
            const exercise = wasmFunction(instance, "exercise", ["i32", "i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(exercise, 0, 0)), 0);
            wasmEqual(wasmResult(invoke(exercise, 1, 1)), 42);
            const nonempty_null = invoke(exercise, 1, 0);
            if (checks) {
                assert.ok(nonempty_null.trap !== undefined);
            } else {
                wasmEqual(wasmResult(nonempty_null), 1);
            }
        }
    },
    direct_wasm_ffi_memory_contract_in_both_runtime_check_modes(context) {
        const source = read(join(root, "tests/fixtures/ffi_memory.zeo"));
        for (const backend of ["direct-wasm", "c"]) {
            for (const checks of [true, false]) {
                const ws = context.workspace();
                const [, instance] = instantiateCore(context, ws, source, backend, checks);
                const exercise = wasmFunction(instance, "exercise", [], ["i32"]);
                wasmEqual(wasmResult(invoke(exercise)), 42, `${backend} ${checks}`);
            }
        }
    },
    raw_ref_round_trips_scalars_and_stack_array_elements(context) {
        const source = `
export C fn exercise() -> i32 {
    var flag = false;
    var number: f32 = 0.0;
    var values: [i32; 2] = [1, 2];
    unsafe {
        const flag_out = intrinsic.mem.raw_ptr_from_raw(bool, intrinsic.mem.raw_ref_mut(&mut flag));
        intrinsic.mem.raw_ptr_write(flag_out, true);
        const number_out = intrinsic.mem.raw_ptr_from_raw(f32, intrinsic.mem.raw_ref_mut(&mut number));
        intrinsic.mem.raw_ptr_write(number_out, 40.0);
        const first = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref_mut(&mut values[0]));
        intrinsic.mem.raw_ptr_write(first, 2);
        const flag_in = intrinsic.mem.raw_ptr_from_raw(bool, intrinsic.mem.raw_ref(&flag));
        const number_in = intrinsic.mem.raw_ptr_from_raw(f32, intrinsic.mem.raw_ref(&number));
        if intrinsic.mem.raw_ptr_read(flag_in) && intrinsic.mem.raw_ptr_read(number_in) == 40.0
            && values[1] == 2 && values[0] == 2 { return 42; }
    }
    return 1;
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const exercise = wasmFunction(instance, "exercise", [], ["i32"]);
            wasmEqual(wasmResult(invoke(exercise)), 42);
        }
    },
    direct_wasm_fixed_buffer_lifetime_and_capacity(context) {
        const source = `
use intrinsic;
export C fn exercise(capacity: usize) -> u8 {
    var bytes: [u8; 16] = [0; 16];
    var allocator = intrinsic.mem.fixed(&mut bytes);
    defer intrinsic.mem.end(move allocator);
    var first = intrinsic.mem.allocate_or_panic(&mut allocator, 16, 9);
    intrinsic.mem.release(move first);
    var second = intrinsic.mem.allocate_or_panic(&mut allocator, capacity, 42);
    defer intrinsic.mem.release(move second);
    unsafe { return intrinsic.mem.raw_read(intrinsic.mem.raw(&mut second), 0); }
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, false);
            const exercise = wasmFunction(instance, "exercise", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(exercise, 16)), 42);
            assert.ok(invoke(exercise, 17).trap !== undefined);
        }
    },
    direct_wasm_reads_and_writes_nested_host_storage(context) {
        const source = `
use intrinsic;
struct Row { flag: u8, stamp: u64, words: [u16; 3], }
export C fn change(raw: RawPtr<Row>, index: usize) -> u16 {
    unsafe {
        raw[1].words[index] = 9029;
        return raw[0].words[index];
    }
}
export C fn bytes() -> usize { return intrinsic.mem.size_of(Row); }
fn mark(raw: RawPtr<u32>, digit: u32) -> usize {
    unsafe { raw[1] = raw[1] * 10 + digit; }
    return 0;
}
export C fn order(raw: RawPtr<u32>) -> u32 {
    unsafe {
        raw[mark(raw, 2)] = intrinsic.num.assert_exact(u32, mark(raw, 1));
        raw[mark(raw, 4)] += intrinsic.num.assert_exact(u32, mark(raw, 3));
        return raw[1];
    }
}
export C fn narrow(raw: RawPtr<Option<i8>>) -> i32 {
    unsafe {
        match raw[0] {
            Option.Some(x) => return intrinsic.num.assert_exact(i32, x),
            Option.None => return 0,
        }
    }
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const bytes = wasmFunction(instance, "bytes", [], ["i32"]);
            wasmEqual(wasmResult(invoke(bytes)), 24);
            const mem = memoryExport(instance, "memory");
            const base = 256;
            new Uint8Array(mem.buffer).set([0xfe, 0xff], Number(base + 18));
            const change = wasmFunction(instance, "change", ["i32", "i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(change, 256, 1)), 65534);
            assert.equal(new DataView(mem.buffer).getUint16(base + 24 + 18, true), 9029);
            const order = wasmFunction(instance, "order", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(order, 512)), 1234);
            new Uint8Array(mem.buffer).set([1, 0, 0, 0, 0xd2, 0xab, 0xcd, 0xef], Number(768));
            const narrow = wasmFunction(instance, "narrow", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(narrow, 768)), -46);
            assert.ok(invoke(change, 256, 3).trap !== undefined);
        }
    },
    direct_wasm_heap_buffers_preserve_contents_and_reuse_storage(context) {
        const source = `
use intrinsic;
export C fn exercise(length: usize) -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var first = match intrinsic.mem.allocate_heap(&heap, 8, 9) {
        Result.Ok(b) => move b,
        Result.Err(_) => return -1,
    };
    defer intrinsic.mem.release(move first);
    var second = intrinsic.mem.allocate_heap_or_panic(&heap, 0, 7);
    defer intrinsic.mem.release(move second);
    match intrinsic.mem.resize(&mut first, length, 6) {
        Result.Err(_) => {
            const original = intrinsic.mem.slice(&first);
            if intrinsic.mem.len(original) == 8 && original[7] == 9 { return -2; }
            return -3;
        }
        Result.Ok => {}
    }
    const data = intrinsic.mem.slice(&first);
    if intrinsic.mem.len(data) != length { return -4; }
    if length == 0 { return 0; }
    return intrinsic.num.assert_exact(i32, data[length - 1]);
}
export C fn fails(length: usize) -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match intrinsic.mem.allocate_heap(&heap, length, 1) {
        Result.Err(_) => return 1,
        Result.Ok(b) => { intrinsic.mem.release(move b); return 0; }
    }
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const exercise = wasmFunction(instance, "exercise", ["i32"], ["i32"]);
            const fails = wasmFunction(instance, "fails", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(fails, -1)), 1);
            wasmEqual(wasmResult(invoke(exercise, -1)), -2);
            for (const [size, expected] of [
                [0, 0],
                [3, 9],
                [80_000, 6],
            ]) {
                wasmEqual(wasmResult(invoke(exercise, size)), expected);
            }
            const mem = memoryExport(instance, "memory");
            const high_water = new Uint8Array(mem.buffer).length;
            for (let _iteration = 0; _iteration < 12; _iteration++) {
                wasmEqual(wasmResult(invoke(exercise, 80_000)), 6);
            }
            wasmEqual(new Uint8Array(mem.buffer).length, high_water);
        }
    },
    direct_wasm_static_words_persist_between_calls(context) {
        const source = `
static mut SEED: u64 = 9600629759793949339;
static mut COUNT: u8 = 2;
export C fn next() -> u64 {
    unsafe {
        SEED = SEED - 1;
        COUNT += 1;
        if COUNT == 3 { return SEED; }
        return 0;
    }
}
`;
        const ws = context.workspace();
        const [, instance] = instantiateCore(context, ws, source, "direct-wasm", true);
        const next = wasmFunction(instance, "next", [], ["u64"]);
        wasmEqual(next(), 9_600_629_759_793_949_338n);
        wasmEqual(wasmResult(invoke(next)), 0);
    },
    direct_wasm_checks_mutable_byte_slice_writes(context) {
        const source = `
use intrinsic;
export C fn change(index: usize) -> u8 {
    var backing: [u8; 4] = [0; 4];
    var allocator = intrinsic.mem.fixed(&mut backing);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 1);
    defer intrinsic.mem.release(move buffer);
    const bytes = intrinsic.mem.slice_mut(&mut buffer);
    bytes[index] = 40;
    bytes[index] += 2;
    return bytes[2];
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const change = wasmFunction(instance, "change", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(change, 0)), 1);
            wasmEqual(wasmResult(invoke(change, 2)), 42);
            assert.ok(invoke(change, 4).trap !== undefined);
        }
    },
    direct_wasm_checks_raw_pointer_borrows(context) {
        const source = `
use intrinsic;

repr(C) struct Pair { pub a: u64, pub b: u32 }
repr(C, packed) struct Packed { pub tag: u8, pub value: u32 }

fn add_pair(pair: &mut Pair, delta: u64) -> u64 {
    (*pair).a += delta;
    return (*pair).a + intrinsic.num.assert_exact(u64, (*pair).b);
}

fn read_leased<'a>(owner: &'a [u8; 8], ptr: RawPtr<u8>) -> &'a u8 {
    unsafe { return intrinsic.mem.ref_from_raw(intrinsic.mem.lease(owner), ptr); }
}

fn write_leased<'a>(owner: &'a mut u64, ptr: RawPtr<u64>, val: u64) -> &'a mut u64 {
    unsafe {
        const r = intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut *owner), ptr);
        *r = val;
        return &mut *r;
    }
}

export C fn valid_borrows() -> i32 {
    var pair = Pair { a: 10, b: 12 };
    unsafe {
        const pair_ptr = intrinsic.mem.raw_ptr_from_raw(Pair, intrinsic.mem.raw_ref_mut(&mut pair));
        const p_ref = intrinsic.mem.borrow_raw_mut(pair_ptr);
        if add_pair(p_ref, 2) != 24 { return 1; }

        const p_shared = intrinsic.mem.borrow_raw(pair_ptr);
        if (*p_shared).a != 12 { return 2; }
    }

    var packed_arr: [Packed; 2] = [
        Packed { tag: 3, value: 40 },
        Packed { tag: 3, value: 40 },
    ];
    unsafe {
        const p0 = intrinsic.mem.raw_ref(&packed_arr[0]);
        const p1 = intrinsic.mem.raw_ref(&packed_arr[1]);
        const odd_raw = if (intrinsic.mem.raw_addr(p0) & 1) == 1 {
            p0
        } else {
            p1
        };
        const pk_ptr = intrinsic.mem.raw_ptr_from_raw(Packed, odd_raw);
        const pk_ref = intrinsic.mem.borrow_raw(pk_ptr);
        if (*pk_ref).tag != 3 || (*pk_ref).value != 40 { return 3; }
    }

    var bytes: [u8; 8] = [0; 8];
    var odd_ptr: RawPtr<u8>;
    unsafe {
        const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut bytes[0]));
        const odd_addr = if (base & 1) == 1 { base } else { base + 1 };
        intrinsic.mem.raw_write(intrinsic.mem.raw_from_addr(odd_addr), 0, 7);
        odd_ptr = intrinsic.mem.raw_ptr_from_addr(u8, odd_addr);
    }
    if *read_leased(&bytes, odd_ptr) != 7 { return 4; }

    var val64: u64 = 0;
    var u64_ptr: RawPtr<u64>;
    unsafe {
        u64_ptr = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref_mut(&mut val64));
    }
    const r64 = write_leased(&mut val64, u64_ptr, 18);
    if *r64 != 18 { return 5; }
    if val64 != 18 { return 6; }

    return 42;
}

export C fn trap_null(kind: i32) -> i32 {
    var owner: u64 = 1;
    unsafe {
        const p = intrinsic.mem.raw_ptr_null(u64);
        if kind == 0 {
            const r = intrinsic.mem.borrow_raw(p);
            return intrinsic.num.assert_exact(i32, *r);
        }
        if kind == 1 {
            const r = intrinsic.mem.borrow_raw_mut(p);
            *r = 2;
            return 0;
        }
        if kind == 2 {
            const r = intrinsic.mem.ref_from_raw(intrinsic.mem.lease(&owner), p);
            return intrinsic.num.assert_exact(i32, *r);
        }
        const r = intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut owner), p);
        *r = 3;
        return 0;
    }
}

export C fn trap_misaligned(kind: i32) -> i32 {
    var buf: [u64; 2] = [0; 2];
    unsafe {
        const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut buf[0]));
        const bad = intrinsic.mem.raw_ptr_from_addr(u64, base + 1);
        if kind == 0 {
            const r = intrinsic.mem.borrow_raw(bad);
            return intrinsic.num.assert_exact(i32, *r);
        }
        if kind == 1 {
            const r = intrinsic.mem.borrow_raw_mut(bad);
            *r = 2;
            return 0;
        }
        if kind == 2 {
            const r = intrinsic.mem.ref_from_raw(intrinsic.mem.lease(&buf), bad);
            return intrinsic.num.assert_exact(i32, *r);
        }
        const r = intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut buf), bad);
        *r = 3;
        return 0;
    }
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            for (const checks of [true, false]) {
                const ws = context.workspace();
                const [, instance] = instantiateCore(context, ws, source, backend, checks);
                const valid = wasmFunction(instance, "valid_borrows", [], ["i32"]);
                wasmEqual(wasmResult(invoke(valid)), 42, `${backend} ${checks}`);
                if (checks) {
                    const trap_null = wasmFunction(instance, "trap_null", ["i32"], ["i32"]);
                    const trap_misaligned = wasmFunction(instance, "trap_misaligned", ["i32"], ["i32"]);
                    for (let kind = 0; kind < 4; kind++) {
                        assert.ok(invoke(trap_null, kind).trap !== undefined, `${backend} null kind=${kind}`);
                        assert.ok(
                            invoke(trap_misaligned, kind).trap !== undefined,
                            `${backend} misaligned kind=${kind}`,
                        );
                    }
                }
            }
        }
    },
    direct_wasm_supports_typed_slices_and_split_at_mut(context) {
        const source = `
use intrinsic;

repr(C) struct Vec2 { pub x: u32, pub y: u64 }
repr(C, align(16)) struct Aligned16 { pub a: u32, pub b: u64 }
repr(C, packed) struct PackedU32 { pub tag: u8, pub value: u32 }

fn id_vec2_ptr(p: RawPtr<Vec2>) -> RawPtr<Vec2> {
    return p;
}

fn id_packed_ptr(p: RawPtr<PackedU32>) -> RawPtr<PackedU32> {
    return p;
}

export C fn valid_typed_slices() -> i32 {
    var src: [u32; 5] = [10, 20, 30, 40, 50];
    const s = intrinsic.mem.slice_from_array(&src);
    const sp = intrinsic.mem.split_at(s, 2);
    if sp.0[0] + sp.0[1] + sp.1[0] + sp.1[1] + sp.1[2] != 150 { return 1; }
    if intrinsic.mem.subslice(s, 1, 3)[0] != 20 { return 2; }

    var dst: [u32; 5] = [0; 5];
    var ms = intrinsic.mem.slice_mut_from_array(&mut dst);
    intrinsic.mem.fill(intrinsic.mem.slice_as_mut(&mut ms), 5);
    intrinsic.mem.copy(
        intrinsic.mem.subslice_mut(intrinsic.mem.slice_as_mut(&mut ms), 1, 3),
        intrinsic.mem.subslice(s, 1, 3),
    );
    const ro = intrinsic.mem.slice_as_const(&ms);
    if ro[0] != 5 || ro[1] != 20 || ro[3] != 40 || ro[4] != 5 { return 3; }

    const parts = intrinsic.mem.split_at_mut(move ms, 2);
    parts.0[0] += parts.1[2];
    parts.1[0] = parts.0[1];
    if parts.0[0] != 10 || parts.1[0] != 20 { return 4; }
    const nested = intrinsic.mem.split_at_mut(move parts.1, 1);
    nested.0[0] += 3;
    nested.1[1] += 2;
    if dst[2] != 23 || dst[4] != 7 { return 5; }

    var bytes: [u8; 4] = [0; 4];
    var mb = intrinsic.mem.slice_mut_from_array(&mut bytes);
    intrinsic.mem.fill(move mb, 9);
    if bytes[0] != 9 || bytes[3] != 9 { return 6; }

    var vecs = [Vec2 { x: 1, y: 2 }, Vec2 { x: 3, y: 4 }];
    var mvec = intrinsic.mem.slice_mut_from_array(&mut vecs);
    mvec[0].x += 5;
    mvec[1].y += 6;
    intrinsic.mem.fill(intrinsic.mem.subslice_mut(move mvec, 0, 1), Vec2 { x: 8, y: 9 });
    if vecs[0].x != 8 || vecs[0].y != 9 || vecs[1].y != 10 { return 7; }

    var empty_al: [Aligned16; 0] = [Aligned16 { a: 0, b: 0 }; 0];
    const es_al = intrinsic.mem.slice_from_array(&empty_al);
    unsafe {
        const rp = intrinsic.mem.raw_slice(es_al);
        if intrinsic.mem.raw_is_null(rp) || (intrinsic.mem.raw_addr(rp) % intrinsic.mem.align_of(Aligned16)) != 0 {
            return 8;
        }
        const np = intrinsic.mem.raw_ptr_null(Aligned16);
        const er = intrinsic.mem.borrow_slice_raw(np, 0);
        const em = intrinsic.mem.borrow_slice_raw_mut(np, 0);
        const raddr = intrinsic.mem.raw_addr(intrinsic.mem.raw_slice(er));
        const maddr = intrinsic.mem.raw_addr(intrinsic.mem.raw_slice_mut(&em));
        if raddr == 0 || (raddr % intrinsic.mem.align_of(Aligned16)) != 0 { return 9; }
        if maddr == 0 || (maddr % intrinsic.mem.align_of(Aligned16)) != 0 { return 10; }
    }

    var raw64: [u64; 2] = [100, 200];
    unsafe {
        const p = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref_mut(&mut raw64[0]));
        const br = intrinsic.mem.borrow_slice_raw(p, 2);
        if br[0] + br[1] != 300 { return 11; }
        const bm = intrinsic.mem.borrow_slice_raw_mut(p, 2);
        bm[0] += 11;
        const lr = intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&raw64), p, 2);
        if lr[0] != 111 { return 12; }
        const lm = intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut raw64), p, 2);
        lm[1] += 22;
    }
    if raw64[0] != 111 || raw64[1] != 222 { return 13; }

    var tmp_split: [u32; 4] = [1, 2, 3, 4];
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut tmp_split), 2).0[0] = 7;
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut tmp_split), 2).1[1] += 5;
    if tmp_split[0] != 7 || tmp_split[3] != 9 { return 14; }
    var tmp_vecs = [Vec2 { x: 1, y: 2 }, Vec2 { x: 3, y: 4 }];
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut tmp_vecs), 1).0[0].x = 77;
    if tmp_vecs[0].x != 77 { return 15; }
    if intrinsic.mem.len(intrinsic.mem.slice_from_array(&tmp_split)) != 4 { return 16; }
    if intrinsic.mem.len(intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut tmp_split), 1).0) != 1 {
        return 17;
    }
    unsafe {
        const vp = intrinsic.mem.raw_ptr_from_raw(Vec2, intrinsic.mem.raw_ref_mut(&mut tmp_vecs[0]));
        id_vec2_ptr(vp)[0].x = 91;
    }
    if tmp_vecs[0].x != 91 { return 18; }
    var tmp_pk: [PackedU32; 2] = [
        PackedU32 { tag: 1, value: 1 },
        PackedU32 { tag: 2, value: 2 },
    ];
    unsafe {
        const pp = intrinsic.mem.raw_ptr_from_raw(PackedU32, intrinsic.mem.raw_ref_mut(&mut tmp_pk[0]));
        id_packed_ptr(pp)[0].value = 7;
        id_packed_ptr(pp)[0].value += 5;
    }
    if tmp_pk[0].value != 12 { return 19; }
    return 42;
}

export C fn trap_slice_null(kind: i32) -> i32 {
    var owner: [u64; 2] = [1, 2];
    unsafe {
        const p = intrinsic.mem.raw_ptr_null(u64);
        if kind == 0 { return intrinsic.num.assert_exact(i32, intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&owner), p, 1)[0]); }
        if kind == 1 { return intrinsic.num.assert_exact(i32, intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut owner), p, 1)[0]); }
        if kind == 2 { return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw(p, 1)[0]); }
        return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw_mut(p, 1)[0]);
    }
}

export C fn trap_slice_misaligned(kind: i32) -> i32 {
    var buf: [u64; 2] = [0; 2];
    unsafe {
        const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut buf[0]));
        const bad = intrinsic.mem.raw_ptr_from_addr(u64, base + 1);
        if kind == 0 { return intrinsic.num.assert_exact(i32, intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&buf), bad, 1)[0]); }
        if kind == 1 { return intrinsic.num.assert_exact(i32, intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut buf), bad, 1)[0]); }
        if kind == 2 { return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw(bad, 1)[0]); }
        return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw_mut(bad, 1)[0]);
    }
}

export C fn trap_slice_overflow(kind: i32) -> i32 {
    var buf: [u64; 2] = [0; 2];
    unsafe {
        const zero: usize = 0;
        const one: usize = 1;
        const two: usize = 2;
        const eight: usize = 8;
        const max_u = intrinsic.num.wrapping_sub(zero, one);
        const over_len = (max_u / two) / eight + one;
        const p = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref_mut(&mut buf[0]));
        const aligned_top = (max_u / eight) * eight;
        const high_p = intrinsic.mem.raw_ptr_from_addr(u64, aligned_top - eight);
        if kind == 0 { return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw(p, over_len)[0]); }
        if kind == 1 { return intrinsic.num.assert_exact(i32, intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut buf), p, over_len)[0]); }
        if kind == 2 { return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw(high_p, 3)[0]); }
        return intrinsic.num.assert_exact(i32, intrinsic.mem.borrow_slice_raw_mut(high_p, 3)[0]);
    }
}

export C fn trap_slice_bounds(kind: i32) -> i32 {
    var src: [u32; 3] = [1, 2, 3];
    var dst: [u32; 2] = [0; 2];
    if kind == 0 {
        return intrinsic.num.assert_exact(i32, intrinsic.mem.slice_from_array(&src)[3]);
    }
    if kind == 1 {
        return intrinsic.num.assert_exact(i32, intrinsic.mem.split_at(intrinsic.mem.slice_from_array(&src), 4).0[0]);
    }
    if kind == 2 {
        return intrinsic.num.assert_exact(i32, intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut src), 4).0[0]);
    }
    intrinsic.mem.copy(intrinsic.mem.slice_mut_from_array(&mut dst), intrinsic.mem.slice_from_array(&src));
    return 0;
}
`;
        const verifyInstance = (instance: WebAssembly.Instance, label: string, checks: boolean) => {
            const valid = wasmFunction(instance, "valid_typed_slices", [], ["i32"]);
            wasmEqual(wasmResult(invoke(valid)), 42, `${label}`);
            const bounds = wasmFunction(instance, "trap_slice_bounds", ["i32"], ["i32"]);
            for (const kind of [1, 2, 3]) {
                assert.ok(invoke(bounds, kind).trap !== undefined, `${label} bounds kind=${kind}`);
            }
            if (checks) {
                assert.ok(invoke(bounds, 0).trap !== undefined, `${label} oob index`);
                const nullSlice = wasmFunction(instance, "trap_slice_null", ["i32"], ["i32"]);
                const mis = wasmFunction(instance, "trap_slice_misaligned", ["i32"], ["i32"]);
                const ovf = wasmFunction(instance, "trap_slice_overflow", ["i32"], ["i32"]);
                for (let kind = 0; kind < 4; kind++) {
                    assert.ok(invoke(nullSlice, kind).trap !== undefined, `${label} null ${kind}`);
                    assert.ok(invoke(mis, kind).trap !== undefined, `${label} mis ${kind}`);
                    assert.ok(invoke(ovf, kind).trap !== undefined, `${label} ovf ${kind}`);
                }
            }
        };
        for (const backend of ["direct-wasm", "c"]) {
            for (const checks of [true, false]) {
                const ws32 = context.workspace();
                const [, instance32] = instantiateCore(context, ws32, source, backend, checks);
                verifyInstance(instance32, `wasm32 ${backend} checks=${checks}`, checks);
                const ws64 = context.workspace();
                ws64.write("input.zeo", source);
                succeed(compile64(context, ws64, backend, checks, ["-o", "module.wasm"]));
                const bytes64 = readFileSync(ws64.path("module.wasm"));
                const [instance64] = instantiateBytes(bytes64);
                verifyInstance(instance64, `wasm64 ${backend} checks=${checks}`, checks);
            }
        }
    },
};
