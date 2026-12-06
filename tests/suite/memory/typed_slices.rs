use super::Workspace;
use crate::common;
use std::process::Command;

const POSITIVE_SOURCE: &str = r"
use intrinsic;

repr(C) struct Pair { pub a: u32, pub b: u64 }
repr(C, align(64)) struct Aligned64 { pub tag: u32, pub payload: u64 }
repr(C, packed) struct PackedU32 { pub tag: u8, pub value: u32 }
repr(C, packed) struct PackedArr { pub tag: u8, pub words: [u32; 2] }
repr(C, packed) struct PackedOuter { pub flag: u8, pub inner: Pair }
struct AtomicSlot { counter: AtomicI32 }

static STATIC_NUMS: [u32; 3] = [10, 20, 30];

fn static_nums() -> Slice<'static, u32> {
    return intrinsic.mem.slice_from_array(&STATIC_NUMS);
}

interface HasSliceLen {
    fn slice_len(value: &Self) -> usize;
}

impl<T> HasSliceLen for Slice<T> {
    fn slice_len(value: &Self) -> usize {
        return intrinsic.mem.len(*value);
    }
}

fn measure<U: HasSliceLen>(value: &U) -> usize {
    return U.slice_len(value);
}

fn first_elem<'a, T>(s: Slice<'a, T>) -> &'a T {
    return &s[0];
}

fn write_and_sum_halves(left: SliceMut<u32>, right: Slice<u32>) -> u32 {
    if intrinsic.mem.len(left) > 0 && intrinsic.mem.len(right) > 0 {
        left[0] += right[0];
    }
    var sum: u32 = 0;
    var i: usize = 0;
    while i < intrinsic.mem.len(left) {
        sum += left[i];
        i += 1;
    }
    i = 0;
    while i < intrinsic.mem.len(right) {
        sum += right[i];
        i += 1;
    }
    return sum;
}

fn main() -> i32 {
    // Generic functions and impls over Slice<T>.
    const st = static_nums();
    if *first_elem::<u32>(st) != 10 { return 1; }
    if measure::<Slice<u32>>(&st) != 3 { return 2; }

    var bytes: [u8; 4] = [1, 2, 3, 4];
    const b_ro: Slice = intrinsic.mem.slice_from_array(&bytes);
    if *first_elem::<u8>(b_ro) != 1 || intrinsic.mem.len(b_ro) != 4 { return 3; }

    var pairs = [Pair { a: 3, b: 4 }, Pair { a: 5, b: 6 }];
    const p_ro: Slice<Pair> = intrinsic.mem.slice_from_array(&pairs);
    if (*first_elem::<Pair>(p_ro)).a != 3 || p_ro[1].b != 6 { return 4; }

    // Typed Slice<u32> / SliceMut<u32>, rvalue indexing, subslice, fill, copy, as_const, as_mut.
    var src_u32: [u32; 5] = [10, 20, 30, 40, 50];
    const s32 = intrinsic.mem.slice_from_array(&src_u32);
    if intrinsic.mem.subslice(s32, 1, 3)[0] != 20 { return 5; }
    const sp = intrinsic.mem.split_at(s32, 2);
    if sp.0[0] + sp.0[1] + sp.1[0] + sp.1[1] + sp.1[2] != 150 { return 6; }
    const sp_zero = intrinsic.mem.split_at(s32, 0);
    if intrinsic.mem.len(sp_zero.0) != 0 || intrinsic.mem.len(sp_zero.1) != 5 { return 7; }
    const sp_end = intrinsic.mem.split_at(s32, 5);
    if intrinsic.mem.len(sp_end.0) != 5 || intrinsic.mem.len(sp_end.1) != 0 { return 8; }

    var dst_u32: [u32; 5] = [0; 5];
    var m32 = intrinsic.mem.slice_mut_from_array(&mut dst_u32);
    intrinsic.mem.fill(intrinsic.mem.slice_as_mut(&mut m32), 7);
    intrinsic.mem.copy(
        intrinsic.mem.subslice_mut(intrinsic.mem.slice_as_mut(&mut m32), 1, 3),
        intrinsic.mem.subslice(s32, 1, 3),
    );
    const view32 = intrinsic.mem.slice_as_const(&m32);
    if view32[0] != 7 || view32[1] != 20 || view32[3] != 40 || view32[4] != 7 { return 9; }

    // Simultaneous disjoint split_at_mut halves and simultaneous mutable element borrows.
    const halves = intrinsic.mem.split_at_mut(move m32, 2);
    halves.0[0] += halves.1[2];
    halves.1[0] = halves.0[1];
    if halves.0[0] != 14 || halves.1[0] != 20 { return 10; }
    var left = move halves.0;
    var right = move halves.1;
    const rl = &mut left[1];
    const rr = &mut right[1];
    *rl += 1;
    *rr += 2;
    if left[1] != 21 || right[1] != 42 { return 11; }

    const sub_halves = intrinsic.mem.split_at_mut(move right, 1);
    sub_halves.0[0] += 5;
    sub_halves.1[1] += 3;
    // sub_halves.0 is [25], sub_halves.1 is [42, 10]
    if write_and_sum_halves(move sub_halves.1, intrinsic.mem.slice_as_const(&sub_halves.0)) != 102 {
        return 12;
    }
    const left_zero = intrinsic.mem.split_at_mut(move left, 0);
    if intrinsic.mem.len(left_zero.0) != 0 || intrinsic.mem.len(left_zero.1) != 2 { return 13; }
    const left_end = intrinsic.mem.split_at_mut(move left_zero.1, 2);
    if intrinsic.mem.len(left_end.0) != 2 || intrinsic.mem.len(left_end.1) != 0 { return 14; }
    if dst_u32[0] != 14 || dst_u32[1] != 21 || dst_u32[2] != 25 || dst_u32[3] != 67 || dst_u32[4] != 10 {
        return 15;
    }

    // Iterative loop split via split_at_mut.
    var loop_arr: [u32; 4] = [1, 2, 3, 4];
    var cur = intrinsic.mem.slice_mut_from_array(&mut loop_arr);
    while intrinsic.mem.len(cur) > 0 {
        const step = intrinsic.mem.split_at_mut(move cur, 1);
        step.0[0] += 10;
        cur = move step.1;
    }
    if loop_arr[0] != 11 || loop_arr[1] != 12 || loop_arr[2] != 13 || loop_arr[3] != 14 {
        return 16;
    }

    // u64, Aligned64, PackedU32, zero-length array slices, AtomicSlot, and empty raw slices.
    var u64s: [u64; 2] = [100, 200];
    const mu64 = intrinsic.mem.slice_mut_from_array(&mut u64s);
    intrinsic.mem.fill(move mu64, 55);
    if u64s[0] != 55 || u64s[1] != 55 { return 17; }

    var aligned_arr: [Aligned64; 2] = [
        Aligned64 { tag: 1, payload: 10 },
        Aligned64 { tag: 2, payload: 20 },
    ];
    const m_al = intrinsic.mem.slice_mut_from_array(&mut aligned_arr);
    const al_pair = intrinsic.mem.split_at_mut(move m_al, 1);
    al_pair.0[0].payload += al_pair.1[0].payload;
    if aligned_arr[0].payload != 30 { return 18; }

    var packed_arr: [PackedU32; 2] = [
        PackedU32 { tag: 1, value: 111 },
        PackedU32 { tag: 2, value: 222 },
    ];
    const m_pk = intrinsic.mem.slice_mut_from_array(&mut packed_arr);
    m_pk[1].value = m_pk[0].value + 9;
    if packed_arr[1].value != 120 { return 19; }

    var empty_u32: [u32; 0] = [0; 0];
    const es32 = intrinsic.mem.slice_from_array(&empty_u32);
    if intrinsic.mem.len(es32) != 0 { return 20; }
    unsafe {
        const rp = intrinsic.mem.raw_slice(es32);
        if intrinsic.mem.raw_is_null(rp) || (intrinsic.mem.raw_addr(rp) % intrinsic.mem.align_of(u32)) != 0 {
            return 21;
        }
    }
    var empty_al: [Aligned64; 0] = [Aligned64 { tag: 0, payload: 0 }; 0];
    const es_al = intrinsic.mem.slice_from_array(&empty_al);
    unsafe {
        const rp = intrinsic.mem.raw_slice(es_al);
        if intrinsic.mem.raw_is_null(rp) || (intrinsic.mem.raw_addr(rp) % intrinsic.mem.align_of(Aligned64)) != 0 {
            return 22;
        }
    }

    var atom_arr: [AtomicSlot; 2] = [
        AtomicSlot { counter: intrinsic.atomic.i32(5) },
        AtomicSlot { counter: intrinsic.atomic.i32(9) },
    ];
    const sa = intrinsic.mem.slice_from_array(&atom_arr);
    const prev = intrinsic.atomic.wrapping_fetch_add(&sa[0].counter, 7);
    if prev != 5 || intrinsic.atomic.load(&sa[0].counter) != 12 || intrinsic.atomic.load(&sa[1].counter) != 9 {
        return 23;
    }

    // Raw constructors with RawPointer, RawPtr<T>, leases, frames, and null-empty normalization.
    var raw64: [u64; 2] = [70, 80];
    unsafe {
        const null_al = intrinsic.mem.raw_ptr_null(Aligned64);
        const eb = intrinsic.mem.borrow_slice_raw(null_al, 0);
        const em = intrinsic.mem.borrow_slice_raw_mut(null_al, 0);
        const eb_addr = intrinsic.mem.raw_addr(intrinsic.mem.raw_slice(eb));
        const em_addr = intrinsic.mem.raw_addr(intrinsic.mem.raw_slice_mut(&em));
        if eb_addr == 0 || (eb_addr % intrinsic.mem.align_of(Aligned64)) != 0 { return 24; }
        if em_addr == 0 || (em_addr % intrinsic.mem.align_of(Aligned64)) != 0 { return 25; }

        const p64 = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref_mut(&mut raw64[0]));
        const br = intrinsic.mem.borrow_slice_raw(p64, 2);
        if br[0] + br[1] != 150 { return 26; }
        const bm = intrinsic.mem.borrow_slice_raw_mut(p64, 2);
        bm[1] += 5;
        if raw64[1] != 85 { return 27; }
    }
    var raw64_ptr = unsafe_null_u64();
    unsafe {
        raw64_ptr = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref_mut(&mut raw64[0]));
    }
    const lr = make_leased_ro(&raw64, raw64_ptr, 2);
    if lr[0] + lr[1] != 155 { return 28; }
    const lm = make_leased_mut(&mut raw64, raw64_ptr, 2);
    lm[0] += 3;
    if raw64[0] != 73 { return 29; }

    var raw8: [u8; 2] = [3, 4];
    var raw8_ptr = intrinsic.mem.raw_null();
    unsafe {
        raw8_ptr = intrinsic.mem.raw_ref_mut(&mut raw8[0]);
    }
    const bm8 = make_leased_mut_bytes(&mut raw8, raw8_ptr, 2);
    bm8[1] = 10;
    if raw8[1] != 10 { return 30; }

    // Direct assignment, compound assignment, field projection, and borrow through temporary split halves.
    var split_assign: [u32; 4] = [1, 2, 3, 4];
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut split_assign), 2).0[0] = 7;
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut split_assign), 2).1[1] += 5;
    if split_assign[0] != 7 || split_assign[3] != 9 { return 31; }

    var pair_vec = [Pair { a: 1, b: 2 }, Pair { a: 3, b: 4 }];
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut pair_vec), 1).0[0].a = 77;
    intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut pair_vec), 1).1[0].b += 10;
    if pair_vec[0].a != 77 || pair_vec[1].b != 14 { return 32; }

    const elem = &mut intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut split_assign), 1).0[0];
    *elem = 88;
    if split_assign[0] != 88 { return 33; }

    // intrinsic.mem.len on temporary slices and non-consuming local SliceMut<T>.
    var len_arr: [u32; 3] = [4, 5, 6];
    if intrinsic.mem.len(intrinsic.mem.slice_from_array(&len_arr)) != 3 { return 34; }
    if intrinsic.mem.len(intrinsic.mem.slice_mut_from_array(&mut len_arr)) != 3 { return 35; }
    if intrinsic.mem.len(intrinsic.mem.subslice(intrinsic.mem.slice_from_array(&len_arr), 1, 2)) != 2 {
        return 36;
    }
    if intrinsic.mem.len(intrinsic.mem.split_at_mut(intrinsic.mem.slice_mut_from_array(&mut len_arr), 1).0) != 1 {
        return 37;
    }
    var ms_local = intrinsic.mem.slice_mut_from_array(&mut len_arr);
    if intrinsic.mem.len(ms_local) != 3 { return 38; }
    ms_local[0] = 99;
    if len_arr[0] != 99 { return 39; }

    // Field assignment, compound assignment, and borrow through a temporary RawPtr<T>.
    var raw_pairs = [Pair { a: 1, b: 2 }, Pair { a: 3, b: 4 }];
    unsafe {
        const pp = intrinsic.mem.raw_ptr_from_raw(Pair, intrinsic.mem.raw_ref_mut(&mut raw_pairs[0]));
        id_pair_ptr(pp)[0].a = 123;
        id_pair_ptr(pp)[0].b += 5;
        const field_ref = &mut id_pair_ptr(pp)[0].a;
        *field_ref += 7;
    }
    if raw_pairs[0].a != 130 || raw_pairs[0].b != 7 { return 40; }

    // Packed field assignment, compound assignment (single base evaluation), deref, and nested array writes.
    var packed_call_count: u32 = 0;
    unsafe {
        const pk_ptr = intrinsic.mem.raw_ptr_from_raw(PackedU32, intrinsic.mem.raw_ref_mut(&mut packed_arr[0]));
        count_packed_ptr(pk_ptr, &mut packed_call_count)[0].value = 321;
        if packed_call_count != 1 || packed_arr[0].value != 321 { return 41; }
        count_packed_ptr(pk_ptr, &mut packed_call_count)[0].value += 9;
        if packed_call_count != 2 || packed_arr[0].value != 330 { return 43; }
        (*count_packed_ptr(pk_ptr, &mut packed_call_count)).value += 1;
        if packed_call_count != 3 || packed_arr[0].value != 331 { return 44; }
    }
    var pa = PackedArr { tag: 9, words: [1, 2] };
    pa.words[1] = 10;
    pa.words[1] += 5;
    if pa.words[1] != 15 { return 45; }
    unsafe {
        const pap = intrinsic.mem.raw_ptr_from_raw(PackedArr, intrinsic.mem.raw_ref_mut(&mut pa));
        id_packed_arr_ptr(pap)[0].words[1] += 4;
    }
    if pa.words[1] != 19 { return 46; }
    pa.words = [11, 22];
    if pa.words[0] != 11 || pa.words[1] != 22 { return 47; }
    var po = PackedOuter { flag: 1, inner: Pair { a: 5, b: 6 } };
    po.inner.a = 55;
    po.inner.b += 7;
    if po.inner.a != 55 || po.inner.b != 13 { return 48; }

    return 42;
}

fn id_pair_ptr(p: RawPtr<Pair>) -> RawPtr<Pair> {
    return p;
}

fn count_packed_ptr(p: RawPtr<PackedU32>, calls: &mut u32) -> RawPtr<PackedU32> {
    *calls += 1;
    return p;
}

fn id_packed_arr_ptr(p: RawPtr<PackedArr>) -> RawPtr<PackedArr> {
    return p;
}

fn unsafe_null_u64() -> RawPtr<u64> {
    unsafe { return intrinsic.mem.raw_ptr_null(u64); }
}

fn make_leased_ro<'a>(owner: &'a [u64; 2], ptr: RawPtr<u64>, len: usize) -> Slice<'a, u64> {
    unsafe { return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(owner), ptr, len); }
}

fn make_leased_mut<'a>(owner: &'a mut [u64; 2], ptr: RawPtr<u64>, len: usize) -> SliceMut<'a, u64> {
    unsafe { return intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut *owner), ptr, len); }
}

fn make_leased_mut_bytes<'a>(owner: &'a mut [u8; 2], ptr: RawPointer, len: usize) -> SliceMut<'a> {
    unsafe { return intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut *owner), ptr, len); }
}
";

#[test]
fn typed_slices_work_with_generics_split_at_mut_and_raw_views() {
    for checks in ["on", "off"] {
        let ws = Workspace::new("zeo-typed-slices");
        let source = ws.source(POSITIVE_SOURCE);
        let exe =
            ws.0.join(format!("app-{checks}{}", std::env::consts::EXE_SUFFIX));
        let built = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .arg("--runtime-checks")
            .arg(checks)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "checks={checks}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = Command::new(&exe).output().unwrap();
        assert_eq!(run.status.code(), Some(42), "checks={checks}: {run:?}");
    }
}

const TRAPS_SOURCE: &str = r"
use intrinsic;

fn parse_kind() -> i32 {
    return TRAP_KIND;
}

fn main() -> i32 {
    const kind = parse_kind();
    var owner64: [u64; 3] = [10, 20, 30];
    var owner32: [u32; 3] = [1, 2, 3];
    var dst32: [u32; 2] = [0; 2];

    if kind == 0 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(u64);
            const s = intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&owner64), p, 1);
            return intrinsic.num.assert_exact(i32, s[0]);
        }
    }
    if kind == 1 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(u64);
            const s = intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut owner64), p, 1);
            s[0] = 1;
            return 0;
        }
    }
    if kind == 2 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(u64);
            const s = intrinsic.mem.borrow_slice_raw(p, 1);
            return intrinsic.num.assert_exact(i32, s[0]);
        }
    }
    if kind == 3 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(u64);
            const s = intrinsic.mem.borrow_slice_raw_mut(p, 1);
            s[0] = 1;
            return 0;
        }
    }
    if kind == 4 {
        unsafe {
            const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&owner64[0]));
            const p = intrinsic.mem.raw_ptr_from_addr(u64, base + 1);
            const s = intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&owner64), p, 1);
            return intrinsic.num.assert_exact(i32, s[0]);
        }
    }
    if kind == 5 {
        unsafe {
            const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut owner64[0]));
            const p = intrinsic.mem.raw_ptr_from_addr(u64, base + 1);
            const s = intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut owner64), p, 1);
            s[0] = 1;
            return 0;
        }
    }
    if kind == 6 {
        unsafe {
            const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&owner64[0]));
            const p = intrinsic.mem.raw_ptr_from_addr(u64, base + 1);
            const s = intrinsic.mem.borrow_slice_raw(p, 1);
            return intrinsic.num.assert_exact(i32, s[0]);
        }
    }
    if kind == 7 {
        unsafe {
            const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut owner64[0]));
            const p = intrinsic.mem.raw_ptr_from_addr(u64, base + 1);
            const s = intrinsic.mem.borrow_slice_raw_mut(p, 1);
            s[0] = 1;
            return 0;
        }
    }
    if kind == 8 {
        unsafe {
            const zero: usize = 0;
            const one: usize = 1;
            const two: usize = 2;
            const eight: usize = 8;
            const max_u = intrinsic.num.wrapping_sub(zero, one);
            const over_len = (max_u / two) / eight + one;
            const p = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref(&owner64[0]));
            const s = intrinsic.mem.borrow_slice_raw(p, over_len);
            return intrinsic.num.assert_exact(i32, s[0]);
        }
    }
    if kind == 9 {
        unsafe {
            const zero: usize = 0;
            const one: usize = 1;
            const two: usize = 2;
            const eight: usize = 8;
            const max_u = intrinsic.num.wrapping_sub(zero, one);
            const over_len = (max_u / two) / eight + one;
            const p = intrinsic.mem.raw_ptr_from_raw(u64, intrinsic.mem.raw_ref_mut(&mut owner64[0]));
            const s = intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut owner64), p, over_len);
            s[0] = 1;
            return 0;
        }
    }
    if kind == 10 {
        unsafe {
            const zero: usize = 0;
            const one: usize = 1;
            const eight: usize = 8;
            const max_u = intrinsic.num.wrapping_sub(zero, one);
            const aligned_top = (max_u / eight) * eight;
            const p = intrinsic.mem.raw_ptr_from_addr(u64, aligned_top - eight);
            const s = intrinsic.mem.borrow_slice_raw(p, 3);
            return intrinsic.num.assert_exact(i32, s[0]);
        }
    }
    if kind == 11 {
        unsafe {
            const zero: usize = 0;
            const one: usize = 1;
            const eight: usize = 8;
            const max_u = intrinsic.num.wrapping_sub(zero, one);
            const aligned_top = (max_u / eight) * eight;
            const p = intrinsic.mem.raw_ptr_from_addr(u64, aligned_top - eight);
            const s = intrinsic.mem.borrow_slice_raw_mut(p, 3);
            s[0] = 1;
            return 0;
        }
    }
    if kind == 12 {
        const s = intrinsic.mem.slice_from_array(&owner32);
        return intrinsic.num.assert_exact(i32, s[3]);
    }
    if kind == 13 {
        const s = intrinsic.mem.slice_from_array(&owner32);
        return intrinsic.num.assert_exact(i32, intrinsic.mem.subslice(s, 2, 2)[0]);
    }
    if kind == 14 {
        const s = intrinsic.mem.slice_from_array(&owner32);
        const sp = intrinsic.mem.split_at(s, 4);
        return intrinsic.num.assert_exact(i32, sp.0[0]);
    }
    if kind == 15 {
        const s = intrinsic.mem.slice_mut_from_array(&mut owner32);
        const sp = intrinsic.mem.split_at_mut(move s, 4);
        return intrinsic.num.assert_exact(i32, sp.0[0]);
    }
    const src = intrinsic.mem.slice_from_array(&owner32);
    const dst = intrinsic.mem.slice_mut_from_array(&mut dst32);
    intrinsic.mem.copy(move dst, src);
    return 0;
}
";

#[test]
fn typed_slices_enforce_runtime_traps() {
    let cases = [
        (0, "on", "null data for non-empty slice"),
        (1, "on", "null data for non-empty slice"),
        (2, "on", "null data for non-empty slice"),
        (3, "on", "null data for non-empty slice"),
        (4, "on", "misaligned data for non-empty slice"),
        (5, "on", "misaligned data for non-empty slice"),
        (6, "on", "misaligned data for non-empty slice"),
        (7, "on", "misaligned data for non-empty slice"),
        (8, "on", "slice length overflows address space"),
        (9, "on", "slice length overflows address space"),
        (10, "on", "slice range overflows address space"),
        (11, "on", "slice range overflows address space"),
        (12, "on", "slice index out of bounds"),
        (13, "on", "subslice out of bounds"),
        (14, "on", "split_at index out of bounds"),
        (15, "on", "split_at index out of bounds"),
        (14, "off", "split_at index out of bounds"),
        (15, "off", "split_at index out of bounds"),
        (16, "on", "copy destination too small"),
    ];
    for (kind, checks, expected) in cases {
        let ws = Workspace::new(&format!("zeo-typed-slice-trap-{kind}-{checks}"));
        let source = ws.source(&TRAPS_SOURCE.replace("TRAP_KIND", &kind.to_string()));
        let exe = ws.0.join(format!("trap{}", std::env::consts::EXE_SUFFIX));
        let built = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .arg("--runtime-checks")
            .arg(checks)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "kind={kind} checks={checks}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = Command::new(&exe).output().unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            !run.status.success() && stderr.contains(expected),
            "kind={kind} checks={checks}: status={:?} stderr={stderr}",
            run.status
        );
    }
}

#[test]
fn typed_slices_reject_unsafe_lifetime_and_alias_errors() {
    let ws = Workspace::new("zeo-typed-slice-negative");
    let cases = [
        // Unsafe boundaries.
        (
            "fn f(p: RawPtr<u32>, o: &mut [u32; 2]) -> void { _ = intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(o), p, 1); } fn main() -> i32 { return 0; }",
            "unsafe block",
        ),
        (
            "fn f(p: RawPtr<u32>) -> void { _ = intrinsic.mem.borrow_slice_raw(p, 1); } fn main() -> i32 { return 0; }",
            "unsafe block",
        ),
        (
            "fn f(p: RawPtr<u32>) -> void { _ = intrinsic.mem.borrow_slice_raw_mut(p, 1); } fn main() -> i32 { return 0; }",
            "unsafe block",
        ),
        // Frame escape rejections.
        (
            "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> Slice<'a, u32> { unsafe { return intrinsic.mem.borrow_slice_raw(p, 1); } } fn main() -> i32 { return 0; }",
            "returned borrow is not justified",
        ),
        (
            "fn f<'a>(_anchor: &'a mut u32, p: RawPtr<u32>) -> SliceMut<'a, u32> { unsafe { return intrinsic.mem.borrow_slice_raw_mut(p, 1); } } fn main() -> i32 { return 0; }",
            "returned borrow is not justified",
        ),
        (
            "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> void { unsafe { const s: Slice<'a, u32> = intrinsic.mem.borrow_slice_raw(p, 1); _ = s; } } fn main() -> i32 { return 0; }",
            "local initializer does not satisfy the declared lifetime",
        ),
        (
            "fn f(p: RawPtr<u32>) -> Slice<'static, u32> { unsafe { return intrinsic.mem.borrow_slice_raw_mut(p, 1); } } fn main() -> i32 { return 0; }",
            "expected Slice<u32>, found SliceMut<u32>",
        ),
        (
            "fn f(p: RawPtr<u32>) -> void { unsafe { const s: SliceMut<'static, u32> = intrinsic.mem.borrow_slice_raw_mut(p, 1); _ = move s; } } fn main() -> i32 { return 0; }",
            "local initializer does not satisfy the declared lifetime",
        ),
        // Local lease escape and lease mutability mismatch.
        (
            "fn f<'a>(a: &'a mut u32) -> SliceMut<'a, u32> { var local: [u32; 2] = [0; 2]; unsafe { const p = intrinsic.mem.raw_ptr_from_raw(u32, intrinsic.mem.raw_ref_mut(&mut local[0])); return intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease_mut(&mut local), p, 2); } } fn main() -> i32 { return 0; }",
            "returned borrow is not justified",
        ),
        (
            "fn f(a: &u32, p: RawPtr<u32>) -> void { unsafe { _ = intrinsic.mem.slice_mut_from_raw(intrinsic.mem.lease(a), p, 1); } } fn main() -> i32 { return 0; }",
            "expected LeaseMut, found Lease",
        ),
        // Array and slice reference strict mutability.
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; _ = intrinsic.mem.slice_from_array(&mut a); } fn main() -> i32 { return 0; }",
            "mem.slice_from_array requires &[T; N]",
        ),
        (
            "fn f() -> void { const a: [u32; 2] = [1, 2]; _ = intrinsic.mem.slice_mut_from_array(&a); } fn main() -> i32 { return 0; }",
            "mem.slice_mut_from_array requires &mut [T; N]",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_mut_from_array(&mut a); _ = intrinsic.mem.slice_as_const(&mut s); } fn main() -> i32 { return 0; }",
            "mem.slice_as_const requires &SliceMut<T>",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_mut_from_array(&mut a); _ = intrinsic.mem.slice_as_mut(&s); } fn main() -> i32 { return 0; }",
            "mem.slice_as_mut requires &mut SliceMut<T>",
        ),
        // Mutating immutable or shared slice/reference combinations.
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); s[0] = 9; } fn main() -> i32 { return 0; }",
            "shared reference",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_mut_from_array(&mut a); const ro = intrinsic.mem.slice_as_const(&s); ro[0] = 9; } fn main() -> i32 { return 0; }",
            "shared reference",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_mut_from_array(&mut a); const ro = intrinsic.mem.slice_as_const(&s); a[0] = 9; _ = ro[0]; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_mut_from_array(&mut a); const m = intrinsic.mem.slice_as_mut(&mut s); a[0] = 9; _ = move m; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_mut_from_array(&mut a); const m = intrinsic.mem.slice_as_mut(&mut s); s[0] = 9; _ = move m; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        // split_at_mut parent alias, double borrow on same half, and moved source reuse.
        (
            "fn f() -> void { var a: [u32; 4] = [1, 2, 3, 4]; const s = intrinsic.mem.slice_mut_from_array(&mut a); const sp = intrinsic.mem.split_at_mut(move s, 2); a[0] = 9; _ = sp.0[0]; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        (
            "fn f() -> void { var a: [u32; 4] = [1, 2, 3, 4]; const s = intrinsic.mem.slice_mut_from_array(&mut a); const sp = intrinsic.mem.split_at_mut(move s, 2); const x = &mut sp.0[0]; const y = &mut sp.0[1]; *x += 1; *y += 1; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        (
            "fn f() -> void { var a: [u32; 4] = [1, 2, 3, 4]; const s = intrinsic.mem.slice_mut_from_array(&mut a); const sp = intrinsic.mem.split_at_mut(move s, 2); _ = s[0]; _ = move sp; } fn main() -> i32 { return 0; }",
            "moved",
        ),
        (
            "fn f() -> void { var a: [u32; 4] = [1, 2, 3, 4]; const s = intrinsic.mem.slice_mut_from_array(&mut a); const sp = intrinsic.mem.split_at_mut(move s, 2); const l = move sp.0; _ = sp.0[0]; _ = move l; _ = move sp.1; } fn main() -> i32 { return 0; }",
            "moved",
        ),
        // Byte-only operations reject non-u8 typed slices.
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); _ = intrinsic.mem.ascii_prefix_len(s); } fn main() -> i32 { return 0; }",
            "expected Slice, found Slice<u32>",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); _ = intrinsic.mem.find_byte(s, 1); } fn main() -> i32 { return 0; }",
            "expected Slice, found Slice<u32>",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); _ = intrinsic.mem.slices_equal(s, s); } fn main() -> i32 { return 0; }",
            "mem.slices_equal requires Slice and Slice",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); _ = intrinsic.mem.cmp(s, s); } fn main() -> i32 { return 0; }",
            "mem.cmp requires Slice and Slice",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); _ = intrinsic.mem.index_of(s, s); } fn main() -> i32 { return 0; }",
            "mem.index_of requires Slice and Slice",
        ),
        // copy and fill type constraints.
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var b: [u64; 2] = [0; 2]; intrinsic.mem.copy(intrinsic.mem.slice_mut_from_array(&mut b), intrinsic.mem.slice_from_array(&a)); } fn main() -> i32 { return 0; }",
            "matching slice element types",
        ),
        (
            "struct S { cell: AtomicI32 } fn f() -> void { var a: [S; 1] = [S { cell: intrinsic.atomic.i32(0) }]; var b: [S; 1] = [S { cell: intrinsic.atomic.i32(0) }]; intrinsic.mem.copy(intrinsic.mem.slice_mut_from_array(&mut b), intrinsic.mem.slice_from_array(&a)); } fn main() -> i32 { return 0; }",
            "plain copyable element type",
        ),
        (
            "fn f() -> void { var b: [u8; 2] = [0; 2]; var s: [Slice<u8>; 1] = [intrinsic.mem.slice_from_array(&b)]; intrinsic.mem.fill(intrinsic.mem.slice_mut_from_array(&mut s), intrinsic.mem.slice_from_array(&b)); } fn main() -> i32 { return 0; }",
            "plain copyable element type",
        ),
        // Invalid element types and mismatched lifetimes.
        (
            "fn f(s: Slice<void>) -> void { _ = s; } fn main() -> i32 { return 0; }",
            "aggregate elements require sized values",
        ),
        (
            "fn f<'a>(s: Slice<'a, &'a u32>) -> void { _ = s; } fn main() -> i32 { return 0; }",
            "aggregate elements require sized values",
        ),
        (
            "fn f<'a, 'b>(s: Slice<'a, Slice<'b, u8>>) -> void { _ = s; } fn main() -> i32 { return 0; }",
            "one common lifetime",
        ),
        // Temporary split-half immutability, non-place value indexing, alias conflict on RHS, and mem.len flow checks.
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; const s = intrinsic.mem.slice_from_array(&a); intrinsic.mem.split_at(s, 1).0[0] = 7; } fn main() -> i32 { return 0; }",
            "cannot mutate through a shared reference",
        ),
        (
            "fn make_array_pair() -> ([u32; 2], [u32; 2]) { return ([1, 2], [3, 4]); } fn f() -> void { make_array_pair().0[0] = 7; } fn main() -> i32 { return 0; }",
            "assignment or borrow requires a local place",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_mut_from_array(&mut a); intrinsic.mem.split_at_mut(move s, 1).0[0] = a[0]; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var ms = intrinsic.mem.slice_mut_from_array(&mut a); _ = move ms; _ = intrinsic.mem.len(ms); } fn main() -> i32 { return 0; }",
            "moved",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var s = intrinsic.mem.slice_from_array(&a); const r = &mut s; _ = intrinsic.mem.len(s); _ = *r; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        (
            "fn f() -> void { var a: [u32; 2] = [1, 2]; var ms = intrinsic.mem.slice_mut_from_array(&mut a); _ = intrinsic.mem.len(intrinsic.mem.slice_from_array(&a)); ms[0] = 1; } fn main() -> i32 { return 0; }",
            "access conflicts with a live borrow",
        ),
        // Temporary RawPtr<T> field assignment/borrow guards.
        (
            "repr(C) struct Pair { pub a: u32, pub b: u64 } fn id_pair_ptr(p: RawPtr<Pair>) -> RawPtr<Pair> { return p; } fn f(p: RawPtr<Pair>) -> void { id_pair_ptr(p)[0].a = 7; } fn main() -> i32 { return 0; }",
            "raw pointer indexing requires an unsafe block",
        ),
        (
            "repr(C) struct Pair { pub a: u32, pub b: u64 } fn id_pair_ptr(p: RawPtr<Pair>) -> RawPtr<Pair> { return p; } fn f<'a>(_anchor: &'a u32, p: RawPtr<Pair>) -> &'a u32 { unsafe { return &id_pair_ptr(p)[0].a; } } fn main() -> i32 { return 0; }",
            "returned borrow is not justified",
        ),
        (
            "repr(C, packed) struct PackedU32 { pub tag: u8, pub value: u32 } fn id_packed_ptr(p: RawPtr<PackedU32>) -> RawPtr<PackedU32> { return p; } fn f(p: RawPtr<PackedU32>) -> void { unsafe { _ = &id_packed_ptr(p)[0].value; } } fn main() -> i32 { return 0; }",
            "packed fields may be copied by value but cannot form aligned references",
        ),
    ];

    for (source, expected) in cases {
        let path = ws.source(source);
        let checked = common::zeo_bin().arg("check").arg(path).output().unwrap();
        let stderr = String::from_utf8_lossy(&checked.stderr);
        assert!(
            !checked.status.success() && stderr.contains(expected),
            "expected '{expected}' for `{source}`, got: {stderr}"
        );
    }
}

#[test]
fn packed_field_writes_preserve_packed_member_access_in_emitted_c() {
    let source_text = r"
use intrinsic;

repr(C) struct Pair { pub a: u32, pub b: u64 }
repr(C, packed) struct PackedU32 { pub tag: u8, pub value: u32 }
repr(C, packed) struct PackedArr { pub tag: u8, pub words: [u32; 2] }
repr(C, packed) struct PackedOuter { pub flag: u8, pub inner: Pair }

fn id_packed_ptr(p: RawPtr<PackedU32>) -> RawPtr<PackedU32> { return p; }

export C fn write_packed(pa_ptr: RawPtr<PackedArr>, po_ptr: RawPtr<PackedOuter>) -> u32 {
    var arr: [PackedU32; 2] = [
        PackedU32 { tag: 1, value: 10 },
        PackedU32 { tag: 2, value: 20 },
    ];
    const s = intrinsic.mem.slice_mut_from_array(&mut arr);
    s[1].value = 9;
    var pa = PackedArr { tag: 3, words: [1, 2] };
    pa.words[1] += 5;
    pa.words = [11, 22];
    unsafe {
        const p = intrinsic.mem.raw_ptr_from_raw(PackedU32, intrinsic.mem.raw_ref_mut(&mut arr[0]));
        id_packed_ptr(p)[0].value = 7;
        id_packed_ptr(p)[0].value += 3;
        (*id_packed_ptr(p)).value += 1;
        pa_ptr[0].words[1] += 4;
        pa_ptr[0].words = [3, 4];
        po_ptr[0].inner.a += 3;
        po_ptr[0].inner.b += 7;
        return id_packed_ptr(p)[0].value + arr[1].value + pa.words[1];
    }
}

fn main() -> i32 {
    return 0;
}
";
    let ws = Workspace::new("zeo-packed-c-emit");
    let source = ws.source(source_text);
    let emitted_path = ws.0.join("emitted.c");
    let emitted = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&emitted_path)
        .output()
        .unwrap();
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let c_code = std::fs::read_to_string(&emitted_path).unwrap();
    let fn_start = c_code
        .rfind("uint32_t write_packed(")
        .expect("exported write_packed in emitted C");
    let fn_end = c_code[fn_start..]
        .find("\n}\n")
        .map(|len| fn_start + len + 3)
        .expect("closing brace for write_packed");
    let fn_body = &c_code[fn_start..fn_end];
    assert!(
        !fn_body.contains("uint32_t *") && !fn_body.contains("uint64_t *"),
        "packed field writes must not take an aligned scalar pointer:\n{fn_body}"
    );
    assert!(
        fn_body.contains("memcpy("),
        "packed field writes should lower through byte-offset memcpy:\n{fn_body}"
    );
}
