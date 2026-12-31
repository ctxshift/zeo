import assert from "node:assert/strict";
import { join } from "node:path";
import { read, succeed } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    borrow_raw_and_lease_promotions_work_and_honor_runtime_checks_mode(context) {
        const source = `
use intrinsic;

repr(C) struct Pair { pub a: u32, pub b: u32 }
repr(C, packed) struct PackedU32 { pub a: u8, pub b: u32 }
struct AtomicBox { counter: AtomicI32, tag: u32 }
struct Backing { bytes: [u8; 32], pair: Pair }

fn read_pair(pair: &Pair) -> u32 {
    return (*pair).a + (*pair).b;
}

fn add_pair(pair: &mut Pair, delta: u32) -> void {
    const a = &mut (*pair).a;
    const b = &mut (*pair).b;
    *a += delta;
    *b += delta * 2;
}

fn borrow_ref_from<'a>(owner: &'a Backing, ptr: RawPtr<Pair>) -> &'a Pair {
    unsafe { return intrinsic.mem.ref_from_raw(intrinsic.mem.lease(owner), ptr); }
}

fn borrow_mut_from<'a>(owner: &'a mut Backing, ptr: RawPtr<Pair>) -> &'a mut Pair {
    unsafe { return intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut *owner), ptr); }
}

export C fn exercise_frame(raw_pair: RawPtr<Pair>) -> u32 {
    unsafe {
        const pair = intrinsic.mem.borrow_raw_mut(raw_pair);
        add_pair(pair, 3);
        return read_pair(&*pair);
    }
}

fn exercise_atomic(raw_atomic: RawPtr<AtomicBox>) -> u32 {
    unsafe {
        const box = intrinsic.mem.borrow_raw_mut(raw_atomic);
        const prev = intrinsic.atomic.wrapping_fetch_add(&(*box).counter, 5);
        (*box).tag = 2;
        return intrinsic.num.assert_exact(u32, prev) + (*box).tag;
    }
}

fn main() -> i32 {
    var pair = Pair { a: 4, b: 6 };
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var atomic_buf = intrinsic.mem.allocate_heap_or_panic(&heap, intrinsic.mem.size_of(AtomicBox), 0);
    defer intrinsic.mem.release(move atomic_buf);
    var raw_pair = unsafe_null_pair();
    var raw_atomic = unsafe_null_atomic();
    unsafe {
        raw_pair = intrinsic.mem.raw_ptr_from_raw(Pair, intrinsic.mem.raw_ref_mut(&mut pair));
        raw_atomic = intrinsic.mem.raw_ptr_from_raw(AtomicBox, intrinsic.mem.raw(&mut atomic_buf));
        const init_box = intrinsic.mem.borrow_raw_mut(raw_atomic);
        intrinsic.atomic.store(&(*init_box).counter, 7);
        (*init_box).tag = 2;
    }
    // (4+3) + (6+6) = 19; prev(7) + tag(2) = 9; 19 + 9 = 28, atomic counter becomes 12
    const step1 = exercise_frame(raw_pair) + exercise_atomic(raw_atomic);
    if step1 != 28 { return 1; }
    unsafe {
        const check_box = intrinsic.mem.borrow_raw(raw_atomic);
        if intrinsic.atomic.load(&(*check_box).counter) != 12 { return 2; }
    }

    // u8 and packed structs tolerate unaligned (odd) addresses with checks enabled.
    var raw_bytes: [u8; 8] = [0; 8];
    unsafe {
        const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut raw_bytes[0]));
        const odd_addr = if (base & 1) == 1 { base } else { base + 1 };
        intrinsic.mem.raw_write(intrinsic.mem.raw_from_addr(odd_addr), 0, 9);
        const odd_u8 = intrinsic.mem.raw_ptr_from_addr(u8, odd_addr);
        const byte_ref = intrinsic.mem.borrow_raw(odd_u8);
        if *byte_ref != 9 { return 3; }
    }

    var packed_arr: [PackedU32; 2] = [
        PackedU32 { a: 1, b: 100 },
        PackedU32 { a: 1, b: 100 },
    ];
    unsafe {
        const p0 = intrinsic.mem.raw_ref(&packed_arr[0]);
        const p1 = intrinsic.mem.raw_ref(&packed_arr[1]);
        const odd_raw = if (intrinsic.mem.raw_addr(p0) & 1) == 1 {
            p0
        } else {
            p1
        };
        const packed_ptr = intrinsic.mem.raw_ptr_from_raw(PackedU32, odd_raw);
        const packed_ref = intrinsic.mem.borrow_raw(packed_ptr);
        if (*packed_ref).a != 1 || (*packed_ref).b != 100 { return 4; }
    }

    var backing = Backing { bytes: [0; 32], pair: Pair { a: 10, b: 20 } };
    var owner_ptr = unsafe_null_pair();
    unsafe {
        owner_ptr = intrinsic.mem.raw_ptr_from_raw(Pair, intrinsic.mem.raw_ref_mut(&mut backing.pair));
    }
    const shared = borrow_ref_from(&backing, owner_ptr);
    if (*shared).a + (*shared).b != 30 { return 5; }
    const exclusive = borrow_mut_from(&mut backing, owner_ptr);
    (*exclusive).a += 4;
    if backing.pair.a != 14 { return 6; }

    // Mutating owner again after lease-bound borrow ends is allowed.
    backing.pair.b = 0;
    return 42;
}

fn unsafe_null_pair() -> RawPtr<Pair> {
    unsafe { return intrinsic.mem.raw_ptr_null(Pair); }
}

fn unsafe_null_atomic() -> RawPtr<AtomicBox> {
    unsafe { return intrinsic.mem.raw_ptr_null(AtomicBox); }
}
`;
        for (const mode of ["on", "off"]) {
            const workspace = context.workspace();
            const file = workspace.source(source);
            const output = context.zeo([
                "build",
                "--runtime-checks",
                mode,
                "--no-cache",
                file,
                "-o",
                workspace.executable(),
            ]);
            succeed(output);
            assert.equal(workspace.runExe().status, 42, `${mode}`);
        }
        const unchecked_emit = context.workspace();
        const unchecked_file = unchecked_emit.source(source);
        const emitted_c = unchecked_emit.path("unchecked.c");
        const emit_out = context.zeo(["emit-c", unchecked_file, "-o", emitted_c, "--runtime-checks", "off"]);
        succeed(emit_out);
        const c_code = read(emitted_c);
        assert.ok(!c_code.includes("null pointer for checked reference"));
        assert.ok(!c_code.includes("misaligned pointer for checked reference"));
    },
    checked_raw_borrow_panics_on_null_or_misaligned_pointers(context) {
        const ops = [
            [
                "borrow_raw_null",
                "const p = intrinsic.mem.raw_ptr_null(u64); const r = intrinsic.mem.borrow_raw(p); _ = *r;",
                "null pointer for checked reference",
            ],
            [
                "borrow_raw_mut_null",
                "const p = intrinsic.mem.raw_ptr_null(u64); const r = intrinsic.mem.borrow_raw_mut(p); _ = *r;",
                "null pointer for checked reference",
            ],
            [
                "ref_from_raw_null",
                "var o: u64 = 1; const l = intrinsic.mem.lease(&o); const p = intrinsic.mem.raw_ptr_null(u64); const r = intrinsic.mem.ref_from_raw(l, p); _ = *r;",
                "null pointer for checked reference",
            ],
            [
                "mut_from_raw_null",
                "var o: u64 = 1; const l = intrinsic.mem.lease_mut(&mut o); const p = intrinsic.mem.raw_ptr_null(u64); const r = intrinsic.mem.mut_from_raw(move l, p); _ = *r;",
                "null pointer for checked reference",
            ],
            [
                "borrow_raw_misaligned_u64",
                "var buf: [u64; 2] = [0; 2]; const p = intrinsic.mem.raw_ptr_from_addr(u64, intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut buf[0])) + 1); const r = intrinsic.mem.borrow_raw(p); _ = *r;",
                "misaligned pointer for checked reference",
            ],
            [
                "borrow_raw_mut_misaligned_u64",
                "var buf: [u64; 2] = [0; 2]; const p = intrinsic.mem.raw_ptr_from_addr(u64, intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut buf[0])) + 4); const r = intrinsic.mem.borrow_raw_mut(p); _ = *r;",
                "misaligned pointer for checked reference",
            ],
            [
                "ref_from_raw_misaligned_align16",
                "var buf: [u8; 32] = [0; 32]; const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&buf[0])); const bad = if (base & 15) == 0 { base + 8 } else { base }; const p = intrinsic.mem.raw_ptr_from_addr(Aligned16, bad); const r = intrinsic.mem.ref_from_raw(intrinsic.mem.lease(&buf), p); _ = (*r).value;",
                "misaligned pointer for checked reference",
            ],
            [
                "mut_from_raw_misaligned_u64",
                "var buf: [u64; 2] = [0; 2]; const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref_mut(&mut buf[0])); const p = intrinsic.mem.raw_ptr_from_addr(u64, base + 2); const r = intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut buf), p); *r = 9;",
                "misaligned pointer for checked reference",
            ],
        ];
        for (const [name, body, expected_msg] of ops) {
            const workspace = context.workspace();
            const source = workspace.source(`use intrinsic;
repr(C, align(16)) struct Aligned16 { pub value: u32 }
fn main() -> i32 { unsafe { ${body} } return 0; }
`);
            const build = context.zeo([
                "build",
                "--runtime-checks",
                "on",
                source,
                "-o",
                workspace.executable(),
            ]);
            succeed(build);
            const run = context.exec(workspace.executable(), []);
            assert.equal(run.status, 101, `${name}: ${JSON.stringify(run)}`);
            assert.ok(run.stderr.includes(expected_msg), `${name}: ${run.stderr}`);
        }
    },
    rejects_unsafe_omission_frame_escapes_and_aliasing_on_promoted_raw_pointers(context) {
        const cases = [
            [
                "borrow_raw_requires_unsafe",
                "fn f(p: RawPtr<u32>) -> u32 { const r = intrinsic.mem.borrow_raw(p); return *r; }",
                "unsafe block",
            ],
            [
                "borrow_raw_mut_requires_unsafe",
                "fn f(p: RawPtr<u32>) -> void { const r = intrinsic.mem.borrow_raw_mut(p); *r = 1; }",
                "unsafe block",
            ],
            [
                "ref_from_raw_requires_unsafe",
                "fn f<'a>(o: &'a u32, p: RawPtr<u32>) -> &'a u32 { return intrinsic.mem.ref_from_raw(intrinsic.mem.lease(o), p); }",
                "unsafe block",
            ],
            [
                "mut_from_raw_requires_unsafe",
                "fn f<'a>(o: &'a mut u32, p: RawPtr<u32>) -> &'a mut u32 { return intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(o), p); }",
                "unsafe block",
            ],
            [
                "return_borrow_raw_rejected",
                "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> &'a u32 { unsafe { return intrinsic.mem.borrow_raw(p); } }",
                "returned borrow is not justified",
            ],
            [
                "return_borrow_raw_static_rejected",
                "fn f(p: RawPtr<u32>) -> &'static u32 { unsafe { return intrinsic.mem.borrow_raw(p); } }",
                "returned borrow is not justified",
            ],
            [
                "return_borrow_raw_mut_rejected",
                "fn f<'a>(_anchor: &'a mut u32, p: RawPtr<u32>) -> &'a mut u32 { unsafe { return intrinsic.mem.borrow_raw_mut(p); } }",
                "returned borrow is not justified",
            ],
            [
                "return_projected_field_from_borrow_raw_rejected",
                `repr(C) struct Pair { pub a: u32, pub b: u32 }
fn f<'a>(_anchor: &'a Pair, p: RawPtr<Pair>) -> &'a u32 { unsafe { const r = intrinsic.mem.borrow_raw_mut(p); return &(*r).a; } }`,
                "returned borrow is not justified",
            ],
            [
                "return_through_identity_callee_rejected",
                `fn id<'a>(x: &'a u32) -> &'a u32 { return x; }
fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> &'a u32 { unsafe { const r = intrinsic.mem.borrow_raw(p); return id(r); } }`,
                "returned borrow is not justified",
            ],
            [
                "return_raw_deref_ref_closed",
                "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> &'a u32 { unsafe { return &*p; } }",
                "returned borrow is not justified",
            ],
            [
                "return_raw_deref_mut_closed",
                "fn f<'a>(_anchor: &'a mut u32, p: RawPtr<u32>) -> &'a mut u32 { unsafe { return &mut *p; } }",
                "returned borrow is not justified",
            ],
            [
                "return_raw_index_ref_closed",
                "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> &'a u32 { unsafe { return &p[0]; } }",
                "returned borrow is not justified",
            ],
            [
                "return_slice_from_leased_raw_deref_closed",
                "fn f<'a>(_anchor: &'a u8, p: RawPtr<u8>, raw: RawPointer) -> Slice<'a> { unsafe { return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&*p), raw, 1); } }",
                "returned borrow is not justified",
            ],
            [
                "local_named_lifetime_const_borrow_raw_rejected",
                "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> void { unsafe { const r: &'a u32 = intrinsic.mem.borrow_raw(p); _ = r; } }",
                "local initializer does not satisfy the declared lifetime relationship",
            ],
            [
                "local_named_lifetime_reassign_borrow_raw_rejected",
                "fn f<'a>(anchor: &'a u32, p: RawPtr<u32>) -> void { var r: &'a u32 = anchor; unsafe { r = intrinsic.mem.borrow_raw(p); } _ = r; }",
                "local initializer does not satisfy the declared lifetime relationship",
            ],
            [
                "local_named_lifetime_raw_deref_closed",
                "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> void { unsafe { const r: &'a u32 = &*p; _ = r; } }",
                "local initializer does not satisfy the declared lifetime relationship",
            ],
            [
                "double_mut_reborrow_of_borrow_raw_mut_rejected",
                "fn f(p: RawPtr<u32>) -> void { unsafe { const r = intrinsic.mem.borrow_raw_mut(p); const a = &mut *r; const b = &mut *r; *a = 1; *b = 2; } }",
                "access conflicts with a live borrow",
            ],
            [
                "write_while_shared_reborrow_active_rejected",
                "fn f(p: RawPtr<u32>) -> void { unsafe { const r = intrinsic.mem.borrow_raw_mut(p); const a = &*r; *r = 1; _ = *a; } }",
                "access conflicts with a live borrow",
            ],
            [
                "mutate_through_shared_borrow_raw_rejected",
                "fn f(p: RawPtr<u32>) -> void { unsafe { const r = intrinsic.mem.borrow_raw(p); *r = 1; } }",
                "cannot mutate through a shared reference",
            ],
            [
                "opaque_lease_prevents_sibling_field_mutation",
                `repr(C) struct Pair { pub a: u32, pub b: u32 }
struct Owner { raw_data: u64, other: u32 }
fn f(p: RawPtr<Pair>) -> u32 {
    var owner = Owner { raw_data: 0, other: 5 };
    var projected: &u32 = &owner.other;
    unsafe {
        const view = intrinsic.mem.ref_from_raw(intrinsic.mem.lease(&owner), p);
        projected = &(*view).a;
    }
    owner.other = 9;
    return *projected;
}`,
                "access conflicts with a live borrow",
            ],
            [
                "opaque_mut_lease_prevents_sibling_field_mutation",
                `repr(C) struct Pair { pub a: u32, pub b: u32 }
struct Owner { raw_data: u64, other: u32 }
fn f(p: RawPtr<Pair>) -> void {
    var owner = Owner { raw_data: 0, other: 5 };
    unsafe {
        const view = intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut owner), p);
        (*view).a = 1;
        owner.other = 9;
        (*view).b = 2;
    }
}`,
                "access conflicts with a live borrow",
            ],
            [
                "mut_from_raw_arg_mutation_during_call_rejected",
                `fn take_mut(x: &mut u32) -> RawPtr<u32> { unsafe { return intrinsic.mem.raw_ptr_from_raw(u32, intrinsic.mem.raw_ref_mut(x)); } }
fn f() -> void {
    var owner: u32 = 1;
    unsafe {
        const r = intrinsic.mem.mut_from_raw(intrinsic.mem.lease_mut(&mut owner), take_mut(&mut owner));
        *r = 2;
    }
}`,
                "access conflicts with a live borrow",
            ],
            [
                "slice_from_raw_arg_mutation_during_call_rejected",
                `fn take_mut_ptr(x: &mut u8) -> RawPointer { unsafe { return intrinsic.mem.raw_ref_mut(x); } }
fn f() -> void {
    var owner: u8 = 1;
    unsafe {
        const s = intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&owner), take_mut_ptr(&mut owner), 1);
        _ = s[0];
    }
}`,
                "access conflicts with a live borrow",
            ],
            [
                "ref_from_raw_local_escape_rejected",
                "fn f<'a>(_anchor: &'a u32, p: RawPtr<u32>) -> &'a u32 { const local: u32 = 7; unsafe { return intrinsic.mem.ref_from_raw(intrinsic.mem.lease(&local), p); } }",
                "returned borrow is not justified",
            ],
            [
                "ref_from_raw_rejects_lease_mut",
                "fn f() -> void { var owner: u32 = 1; unsafe { const p = intrinsic.mem.raw_ptr_from_raw(u32, intrinsic.mem.raw_ref(&owner)); const r = intrinsic.mem.ref_from_raw(intrinsic.mem.lease_mut(&mut owner), p); _ = *r; } }",
                "expected Lease, found LeaseMut",
            ],
            [
                "mut_from_raw_rejects_shared_lease",
                "fn f() -> void { var owner: u32 = 1; unsafe { const p = intrinsic.mem.raw_ptr_from_raw(u32, intrinsic.mem.raw_ref_mut(&mut owner)); const r = intrinsic.mem.mut_from_raw(intrinsic.mem.lease(&owner), p); *r = 2; } }",
                "expected LeaseMut, found Lease",
            ],
            [
                "reused_lease_mut_rejected",
                "fn f(p: RawPtr<u32>) -> void { var owner: u32 = 1; const l = intrinsic.mem.lease_mut(&mut owner); unsafe { const a = intrinsic.mem.mut_from_raw(move l, p); *a = 1; const b = intrinsic.mem.mut_from_raw(move l, p); *b = 2; } }",
                "moved value",
            ],
            [
                "static_id_sentinel_does_not_claim_static_storage_on_borrow_raw",
                `static GLOBAL: u32 = 1;
struct NonCopy { cell: AtomicI32 }
fn f(p: RawPtr<NonCopy>) -> NonCopy {
    _ = GLOBAL;
    unsafe {
        const r = intrinsic.mem.borrow_raw_mut(p);
        return move *r;
    }
}`,
                "cannot move a non-copy value out of borrowed storage",
            ],
        ];
        for (const [name, snippet, expected] of cases) {
            const workspace = context.workspace();
            const source = workspace.source(`use intrinsic;
${snippet}
fn main() -> i32 { return 0; }
`);
            const checked = context.zeo(["check", source]);
            const error = checked.stderr;
            assert.ok(
                checked.status === 1 && error.includes(expected),
                `${name} expected \`${expected}\`, got:
${error}`,
            );
        }
    },
};
