use super::{Workspace, instantiate};

#[test]
fn direct_wasm_constructs_raw_slices_and_traps_on_checked_null_data() {
    let source = r"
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
}";
    for checks in [true, false] {
        let ws = Workspace::new("wasm-slice-from-raw");
        let (mut store, _, instance) = instantiate(&ws, source, "direct-wasm", checks);
        let exercise = instance
            .get_typed_func::<(i32, i32), i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, (0, 0)).unwrap(), 0);
        assert_eq!(exercise.call(&mut store, (1, 1)).unwrap(), 42);
        let nonempty_null = exercise.call(&mut store, (1, 0));
        if checks {
            assert!(nonempty_null.is_err());
        } else {
            assert_eq!(nonempty_null.unwrap(), 1);
        }
    }
}

#[test]
fn direct_wasm_ffi_memory_contract_in_both_runtime_check_modes() {
    let source = include_str!("../../fixtures/ffi_memory.zeo");
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        for checks in [true, false] {
            let ws = Workspace::new("wasm-ffi-memory");
            let (mut store, _, instance) = instantiate(&ws, source, backend, checks);
            let exercise = instance
                .get_typed_func::<(), i32>(&store, "exercise")
                .unwrap();
            assert_eq!(
                exercise.call(&mut store, ()).unwrap(),
                42,
                "{backend} {checks}"
            );
        }
    }
}

#[test]
fn raw_ref_round_trips_scalars_and_stack_array_elements() {
    let source = r"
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
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-raw-ref");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let exercise = instance
            .get_typed_func::<(), i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, ()).unwrap(), 42);
    }
}

#[test]
fn direct_wasm_fixed_buffer_lifetime_and_capacity() {
    let source = r"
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
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-fixed-buffer");
        let (mut store, _, instance) = instantiate(&ws, source, backend, false);
        let exercise = instance
            .get_typed_func::<i32, i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, 16).unwrap(), 42);
        assert!(exercise.call(&mut store, 17).is_err());
    }
}

// The offsets below are the wasm32 C ABI for a u8 followed by u64 and u16[3].
// Two adjacent records exercise the tail padding in the stride as well.
#[test]
fn direct_wasm_reads_and_writes_nested_host_storage() {
    let source = r"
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
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("direct-wasm-memory-layout");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let bytes = instance.get_typed_func::<(), i32>(&store, "bytes").unwrap();
        assert_eq!(bytes.call(&mut store, ()).unwrap(), 24);
        let mem = instance.get_memory(&store, "memory").unwrap();
        let base = 256;
        mem.write(&mut store, base + 18, &[0xfe, 0xff]).unwrap();
        let change = instance
            .get_typed_func::<(i32, i32), i32>(&store, "change")
            .unwrap();
        assert_eq!(change.call(&mut store, (256, 1)).unwrap(), 65534);
        let mut written = [0; 2];
        mem.read(&store, base + 24 + 18, &mut written).unwrap();
        assert_eq!(written, 9029u16.to_le_bytes());
        let order = instance
            .get_typed_func::<i32, i32>(&store, "order")
            .unwrap();
        assert_eq!(order.call(&mut store, 512).unwrap(), 1234);
        mem.write(&mut store, 768, &[1, 0, 0, 0, 0xd2, 0xab, 0xcd, 0xef])
            .unwrap();
        let narrow = instance
            .get_typed_func::<i32, i32>(&store, "narrow")
            .unwrap();
        assert_eq!(narrow.call(&mut store, 768).unwrap(), -46);
        assert!(change.call(&mut store, (256, 3)).is_err());
    }
}

#[test]
fn direct_wasm_heap_buffers_preserve_contents_and_reuse_storage() {
    let source = r"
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
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-heap-buffer");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let exercise = instance
            .get_typed_func::<i32, i32>(&store, "exercise")
            .unwrap();
        let fails = instance
            .get_typed_func::<i32, i32>(&store, "fails")
            .unwrap();
        assert_eq!(fails.call(&mut store, -1).unwrap(), 1);
        assert_eq!(exercise.call(&mut store, -1).unwrap(), -2);
        for (size, expected) in [(0, 0), (3, 9), (80_000, 6)] {
            assert_eq!(exercise.call(&mut store, size).unwrap(), expected);
        }
        let mem = instance.get_memory(&store, "memory").unwrap();
        let high_water = mem.data(&store).len();
        for _ in 0..12 {
            assert_eq!(exercise.call(&mut store, 80_000).unwrap(), 6);
        }
        assert_eq!(mem.data(&store).len(), high_water);
    }
}

#[test]
fn direct_wasm_static_words_persist_between_calls() {
    let source = r"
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
";
    let ws = Workspace::new("wasm-static-words");
    let (mut store, _, instance) = instantiate(&ws, source, "direct-wasm", true);
    let next = instance.get_typed_func::<(), i64>(&store, "next").unwrap();
    assert_eq!(
        next.call(&mut store, ()).unwrap().cast_unsigned(),
        9_600_629_759_793_949_338
    );
    assert_eq!(next.call(&mut store, ()).unwrap(), 0);
}

#[test]
fn direct_wasm_checks_mutable_byte_slice_writes() {
    let source = r"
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
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-slice-write");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let change = instance
            .get_typed_func::<i32, i32>(&store, "change")
            .unwrap();
        assert_eq!(change.call(&mut store, 0).unwrap(), 1);
        assert_eq!(change.call(&mut store, 2).unwrap(), 42);
        assert!(change.call(&mut store, 4).is_err());
    }
}

#[test]
fn direct_wasm_checks_raw_pointer_borrows() {
    let source = r"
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
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        for checks in [true, false] {
            let ws = Workspace::new("wasm-raw-borrow");
            let (mut store, _, instance) = instantiate(&ws, source, backend, checks);
            let valid = instance
                .get_typed_func::<(), i32>(&store, "valid_borrows")
                .unwrap();
            assert_eq!(
                valid.call(&mut store, ()).unwrap(),
                42,
                "{backend} {checks}"
            );
            if checks {
                let trap_null = instance
                    .get_typed_func::<i32, i32>(&store, "trap_null")
                    .unwrap();
                let trap_misaligned = instance
                    .get_typed_func::<i32, i32>(&store, "trap_misaligned")
                    .unwrap();
                for kind in 0..4 {
                    assert!(
                        trap_null.call(&mut store, kind).is_err(),
                        "{backend} null kind={kind}"
                    );
                    assert!(
                        trap_misaligned.call(&mut store, kind).is_err(),
                        "{backend} misaligned kind={kind}"
                    );
                }
            }
        }
    }
}

#[test]
fn direct_wasm_supports_typed_slices_and_split_at_mut() {
    let source = r"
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
";
    let verify_instance =
        |store: &mut wasmi::Store<()>, instance: &wasmi::Instance, label: &str, checks: bool| {
            let valid = instance
                .get_typed_func::<(), i32>(&*store, "valid_typed_slices")
                .unwrap();
            assert_eq!(valid.call(&mut *store, ()).unwrap(), 42, "{label}");
            let bounds = instance
                .get_typed_func::<i32, i32>(&*store, "trap_slice_bounds")
                .unwrap();
            for kind in [1, 2, 3] {
                assert!(
                    bounds.call(&mut *store, kind).is_err(),
                    "{label} bounds kind={kind}"
                );
            }
            if checks {
                assert!(bounds.call(&mut *store, 0).is_err(), "{label} oob index");
                let null = instance
                    .get_typed_func::<i32, i32>(&*store, "trap_slice_null")
                    .unwrap();
                let mis = instance
                    .get_typed_func::<i32, i32>(&*store, "trap_slice_misaligned")
                    .unwrap();
                let ovf = instance
                    .get_typed_func::<i32, i32>(&*store, "trap_slice_overflow")
                    .unwrap();
                for kind in 0..4 {
                    assert!(null.call(&mut *store, kind).is_err(), "{label} null {kind}");
                    assert!(mis.call(&mut *store, kind).is_err(), "{label} mis {kind}");
                    assert!(ovf.call(&mut *store, kind).is_err(), "{label} ovf {kind}");
                }
            }
        };
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        for checks in [true, false] {
            let ws32 = Workspace::new("wasm32-typed-slices");
            let (mut store32, _, instance32) = instantiate(&ws32, source, backend, checks);
            verify_instance(
                &mut store32,
                &instance32,
                &format!("wasm32 {backend} checks={checks}"),
                checks,
            );

            let ws64 = Workspace::new("wasm64-typed-slices");
            ws64.write_file("input.zeo", source);
            super::wasm64::success(super::wasm64::compile(
                &ws64,
                backend,
                checks,
                &["-o", "module.wasm"],
            ));
            let bytes64 = std::fs::read(ws64.join("module.wasm")).unwrap();
            let (mut store64, instance64) = super::wasm64::instantiate(&bytes64);
            verify_instance(
                &mut store64,
                &instance64,
                &format!("wasm64 {backend} checks={checks}"),
                checks,
            );
        }
    }
}
