import assert from "node:assert/strict";
import { reject, read, succeed, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

function runMap(context: Context, source: string): number | null {
    const workspace = context.workspace();
    succeed(context.zeo(["build", workspace.source(source), "-o", workspace.executable()]));
    return workspace.runExe().status;
}

function rejectMap(context: Context, source: string): string {
    const workspace = context.workspace();
    const result = context.zeo(["build", workspace.source(source), "-o", workspace.executable()]);
    reject(result);
    return result.stderr;
}

export const cases: Suite = {
    insert_overwrite_get_remove_integer_keys(context) {
        const code = runMap(
            context,
            `
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var m = try intrinsic.map.heap(i32, i32, &heap, 4);
    defer intrinsic.map.end(move m);

    match try intrinsic.map.insert(&mut m, 10, 100) {
        Option.Some(_) => { return Result.Ok(1); }
        Option.None => {}
    }
    match try intrinsic.map.insert(&mut m, 20, 200) {
        Option.Some(_) => { return Result.Ok(2); }
        Option.None => {}
    }
    match try intrinsic.map.insert(&mut m, 10, 150) {
        Option.Some(old) => {
            if old != 100 { return Result.Ok(3); }
        }
        Option.None => { return Result.Ok(4); }
    }

    if intrinsic.map.len(&m) != 2 { return Result.Ok(5); }
    if !intrinsic.map.contains(&m, 10) || intrinsic.map.contains(&m, 99) { return Result.Ok(6); }

    match intrinsic.map.get(&m, 10) {
        Option.Some(v) => {
            if *v != 150 { return Result.Ok(7); }
        }
        Option.None => { return Result.Ok(8); }
    }
    match intrinsic.map.get(&m, 99) {
        Option.Some(_) => { return Result.Ok(9); }
        Option.None => {}
    }

    match intrinsic.map.remove(&mut m, 10) {
        Option.Some(removed) => {
            if removed != 150 { return Result.Ok(10); }
        }
        Option.None => { return Result.Ok(11); }
    }
    match intrinsic.map.remove(&mut m, 10) {
        Option.Some(_) => { return Result.Ok(12); }
        Option.None => {}
    }
    if intrinsic.map.len(&m) != 1 || intrinsic.map.contains(&m, 10) { return Result.Ok(13); }

    var m2: HashMap<i32, i32> = try intrinsic.map.heap(&heap, 2);
    defer intrinsic.map.end(move m2);
    try intrinsic.map.insert(&mut m2, 7, 42);
    match intrinsic.map.get(&m2, 7) {
        Option.Some(v) => { return Result.Ok(*v); }
        Option.None => { return Result.Ok(14); }
    }
}

fn main() -> i32 {
    match work() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 99; }
    }
}
`,
        );
        assert.equal(code, 42);
    },
    get_mut_updates_value_in_place(context) {
        const code = runMap(
            context,
            `
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var m = try intrinsic.map.heap(i32, i32, &heap, 4);
    defer intrinsic.map.end(move m);

    try intrinsic.map.insert(&mut m, 1, 32);
    match intrinsic.map.get_mut(&mut m, 1) {
        Option.Some(v) => {
            *v = *v + 10;
        }
        Option.None => { return Result.Ok(1); }
    }
    match intrinsic.map.get(&m, 1) {
        Option.Some(v) => { return Result.Ok(*v); }
        Option.None => { return Result.Ok(2); }
    }
}

fn main() -> i32 {
    match work() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 99; }
    }
}
`,
        );
        assert.equal(code, 42);
    },
    rehash_and_tombstone_growth(context) {
        const code = runMap(
            context,
            `
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var m = try intrinsic.map.heap(i32, i32, &heap, 0);
    defer intrinsic.map.end(move m);

    var i: i32 = 0;
    while i < 40 {
        try intrinsic.map.insert(&mut m, i, i * 3);
        i = i + 1;
    }
    if intrinsic.map.len(&m) != 40 { return Result.Ok(1); }
    if intrinsic.map.capacity(&m) < 40 { return Result.Ok(2); }

    i = 0;
    while i < 20 {
        match intrinsic.map.remove(&mut m, i) {
            Option.Some(v) => {
                if v != i * 3 { return Result.Ok(3); }
            }
            Option.None => { return Result.Ok(4); }
        }
        i = i + 1;
    }
    if intrinsic.map.len(&m) != 20 { return Result.Ok(5); }

    i = 40;
    while i < 70 {
        try intrinsic.map.insert(&mut m, i, i * 5);
        i = i + 1;
    }
    if intrinsic.map.len(&m) != 50 { return Result.Ok(6); }

    i = 20;
    while i < 40 {
        match intrinsic.map.get(&m, i) {
            Option.Some(v) => {
                if *v != i * 3 { return Result.Ok(7); }
            }
            Option.None => { return Result.Ok(8); }
        }
        i = i + 1;
    }
    i = 40;
    while i < 70 {
        match intrinsic.map.get(&m, i) {
            Option.Some(v) => {
                if *v != i * 5 { return Result.Ok(9); }
            }
            Option.None => { return Result.Ok(10); }
        }
        i = i + 1;
    }
    return Result.Ok(42);
}

fn main() -> i32 {
    match work() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 99; }
    }
}
`,
        );
        assert.equal(code, 42);
    },
    text_and_owned_string_keys(context) {
        const code = runMap(
            context,
            `
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);

    var m = try intrinsic.map.heap(Text, i32, &heap, 2);
    defer intrinsic.map.end(move m);

    try intrinsic.map.insert(&mut m, "alpha", 10);
    try intrinsic.map.insert(&mut m, "beta", 20);
    try intrinsic.map.insert(&mut m, "gamma", 30);
    try intrinsic.map.insert(&mut m, "long-key-prefix-a", 15);
    try intrinsic.map.insert(&mut m, "long-key-prefix-b", 16);
    if intrinsic.map.contains(&m, "long-key-prefix") || intrinsic.map.contains(&m, "long-key-prefix-c") { return Result.Ok(21); }
    match intrinsic.map.get(&m, "long-key-prefix-b") {
        Option.Some(value) => { if *value != 16 { return Result.Ok(22); } }
        Option.None => { return Result.Ok(23); }
    }

    var backing: [u8; 16] = [0; 16];
    var fixed = intrinsic.mem.fixed(&mut backing);
    defer intrinsic.mem.end(move fixed);
    match intrinsic.text.copy(&mut fixed, "delta") {
        Result.Ok(owned) => {
            defer intrinsic.text.release(move owned);
            try intrinsic.map.insert(&mut m, intrinsic.text.view(&owned), 12);
        }
        Result.Err(_) => {
            return Result.Ok(20);
        }
    }

    match try intrinsic.map.insert(&mut m, "alpha", 15) {
        Option.Some(old) => {
            if old != 10 { return Result.Ok(1); }
        }
        Option.None => { return Result.Ok(2); }
    }

    if !intrinsic.map.contains(&m, "delta") { return Result.Ok(3); }
    var sum: i32 = 0;
    match intrinsic.map.get(&m, "alpha") {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(4); }
    }
    match intrinsic.map.get(&m, "delta") {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(5); }
    }
    match intrinsic.map.remove(&mut m, "alpha") {
        Option.Some(v) => { sum = sum + v; }
        Option.None => { return Result.Ok(6); }
    }
    if sum != 42 { return Result.Ok(7); }

    var owned_backing: [u8; 16] = [0; 16];
    var owned_fixed = intrinsic.mem.fixed(&mut owned_backing);
    defer intrinsic.mem.end(move owned_fixed);
    var om = try intrinsic.map.heap(OwnedString, i32, &heap, 2);
    defer intrinsic.map.end(move om);
    var out: i32 = 0;
    match intrinsic.text.copy(&mut owned_fixed, "owned") {
        Result.Ok(owned_key) => {
            try intrinsic.map.insert(&mut om, move owned_key, 42);
            match intrinsic.map.get(&om, "owned") {
                Option.Some(v) => { out = *v; }
                Option.None => { out = 8; }
            }
        }
        Result.Err(_) => {
            out = 21;
        }
    }
    return Result.Ok(out);
}

fn main() -> i32 {
    match work() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 99; }
    }
}
`,
        );
        assert.equal(code, 42);
    },
    bool_and_wide_integer_keys(context) {
        const code = runMap(
            context,
            `
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);

    var bm = try intrinsic.map.heap(bool, i32, &heap, 2);
    defer intrinsic.map.end(move bm);
    try intrinsic.map.insert(&mut bm, true, 11);
    try intrinsic.map.insert(&mut bm, false, 12);

    var wm = try intrinsic.map.heap(u128, i32, &heap, 2);
    defer intrinsic.map.end(move wm);
    var big: u128 = 340282366920938463463374607431768211400;
    try intrinsic.map.insert(&mut wm, big, 19);

    var total: i32 = 0;
    match intrinsic.map.get(&bm, true) {
        Option.Some(v) => { total = total + *v; }
        Option.None => { return Result.Ok(1); }
    }
    match intrinsic.map.get(&bm, false) {
        Option.Some(v) => { total = total + *v; }
        Option.None => { return Result.Ok(2); }
    }
    match intrinsic.map.get(&wm, big) {
        Option.Some(v) => { total = total + *v; }
        Option.None => { return Result.Ok(3); }
    }
    return Result.Ok(total);
}

fn main() -> i32 {
    match work() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 99; }
    }
}
`,
        );
        assert.equal(code, 42);
    },
    rejects_missing_cleanup_and_invalid_borrows(context) {
        const missing_end = rejectMap(
            context,
            `
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    match intrinsic.map.heap(i32, i32, &heap, 4) {
        Result.Ok(m) => {
            intrinsic.mem.end(move heap);
            return 0;
        }
        Result.Err(_) => {
            intrinsic.mem.end(move heap);
            return 1;
        }
    }
}
`,
        );
        assert.ok(!(missing_end.length === 0));
        const borrow_across_end = rejectMap(
            context,
            `
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    match intrinsic.map.heap(i32, i32, &heap, 4) {
        Result.Ok(m) => {
            const borrowed = intrinsic.map.get(&m, 1);
            intrinsic.map.end(move m);
            intrinsic.mem.end(move heap);
            match borrowed {
                Option.Some(v) => { return *v; }
                Option.None => { return 0; }
            }
        }
        Result.Err(_) => {
            intrinsic.mem.end(move heap);
            return 1;
        }
    }
}
`,
        );
        assert.ok(!(borrow_across_end.length === 0));
        const end_with_ref = rejectMap(
            context,
            `
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    match intrinsic.map.heap(i32, i32, &heap, 4) {
        Result.Ok(m) => {
            intrinsic.map.end(&m);
            intrinsic.map.end(move m);
            intrinsic.mem.end(move heap);
            return 0;
        }
        Result.Err(_) => {
            intrinsic.mem.end(move heap);
            return 1;
        }
    }
}
`,
        );
        assert.ok(end_with_ref.includes("map.end consumes its map owner"));
    },
    emits_freestanding_wasm_c(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var m = try intrinsic.map.heap(Text, i32, &heap, 4);
    defer intrinsic.map.end(move m);
    try intrinsic.map.insert(&mut m, "ok", 42);
    match intrinsic.map.get(&m, "ok") {
        Option.Some(v) => { return Result.Ok(*v); }
        Option.None => { return Result.Ok(0); }
    }
}

export C fn run() -> i32 {
    match work() {
        Result.Ok(v) => { return v; }
        Result.Err(_) => { return 1; }
    }
}
`);
        const c_out = workspace.path("map.c");
        const output = context.zeo([
            "emit-c",
            source,
            "-o",
            c_out,
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ]);
        succeed(output);
        const emitted = read(c_out);
        assert.ok(emitted.includes("zeo_heap_alloc"));
        assert.ok(emitted.includes("zeo_map_hash_bytes"));
    },
    supports_single_field_newtype_keys_and_rejects_invalid_wrappers(context) {
        const code = runMap(
            context,
            `
struct Port(pub u16);
repr(transparent) struct TPort(pub u16);
struct NamedKey { pub id: u32 }
struct OuterPort(pub Port);
struct BigId(pub u128);
struct Flag(pub bool);
struct Label(pub Text);
repr(transparent) struct TLabel(pub Text);

fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);

    var m_port = try intrinsic.map.heap(Port, i32, &heap, 4);
    defer intrinsic.map.end(move m_port);
    var i: u16 = 0;
    var val: i32 = 0;
    while i < 25 {
        try intrinsic.map.insert(&mut m_port, Port(i + 1), val);
        i = i + 1;
        val = val + 2;
    }
    try intrinsic.map.insert(&mut m_port, Port(5), 10);
    if !intrinsic.map.contains(&m_port, Port(5)) { return Result.Ok(1); }
    match intrinsic.map.get_mut(&mut m_port, Port(5)) {
        Option.Some(v) => { *v = *v + 2; }
        Option.None => { return Result.Ok(2); }
    }
    match intrinsic.map.remove(&mut m_port, Port(6)) {
        Option.Some(v) => { if v != 10 { return Result.Ok(3); } }
        Option.None => { return Result.Ok(4); }
    }

    var m_tport = try intrinsic.map.heap(TPort, i32, &heap, 2);
    defer intrinsic.map.end(move m_tport);
    try intrinsic.map.insert(&mut m_tport, TPort(80), 5);

    var m_named = try intrinsic.map.heap(NamedKey, i32, &heap, 2);
    defer intrinsic.map.end(move m_named);
    try intrinsic.map.insert(&mut m_named, NamedKey { id: 99 }, 5);

    var m_outer = try intrinsic.map.heap(OuterPort, i32, &heap, 2);
    defer intrinsic.map.end(move m_outer);
    try intrinsic.map.insert(&mut m_outer, OuterPort(Port(7)), 5);

    var m_big = try intrinsic.map.heap(BigId, i32, &heap, 2);
    defer intrinsic.map.end(move m_big);
    try intrinsic.map.insert(&mut m_big, BigId(123456789), 5);

    var m_flag = try intrinsic.map.heap(Flag, i32, &heap, 2);
    defer intrinsic.map.end(move m_flag);
    try intrinsic.map.insert(&mut m_flag, Flag(true), 5);

    var m_label = try intrinsic.map.heap(Label, i32, &heap, 2);
    defer intrinsic.map.end(move m_label);
    try intrinsic.map.insert(&mut m_label, Label("alpha"), 3);
    try intrinsic.map.insert(&mut m_label, Label("beta"), 2);

    var m_tlabel = try intrinsic.map.heap(TLabel, i32, &heap, 2);
    defer intrinsic.map.end(move m_tlabel);
    try intrinsic.map.insert(&mut m_tlabel, TLabel("gamma"), 3);

    var sum: i32 = 0;
    match intrinsic.map.get(&m_port, Port(5)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(5); }
    }
    match intrinsic.map.get(&m_tport, TPort(80)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(6); }
    }
    match intrinsic.map.get(&m_named, NamedKey { id: 99 }) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(7); }
    }
    match intrinsic.map.get(&m_outer, OuterPort(Port(7))) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(8); }
    }
    match intrinsic.map.get(&m_big, BigId(123456789)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(9); }
    }
    match intrinsic.map.get(&m_flag, Flag(true)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(10); }
    }
    match intrinsic.map.get(&m_label, Label("beta")) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(11); }
    }
    match intrinsic.map.get(&m_tlabel, TLabel("gamma")) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(12); }
    }
    return Result.Ok(sum);
}

fn main() -> i32 {
    match work() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 99; }
    }
}
`,
        );
        assert.equal(code, 42);
        for (const [source, name] of [
            [
                "struct Two { a: u16, b: u16 } fn main() -> i32 { var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap); var m: HashMap<Two, i32> = try intrinsic.map.heap(&heap, 2); intrinsic.map.end(move m); return 0; }",
                "zeo-map-two-fields",
            ],
            [
                "struct Metric(pub f64); fn main() -> i32 { var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap); var m: HashMap<Metric, i32> = try intrinsic.map.heap(&heap, 2); intrinsic.map.end(move m); return 0; }",
                "zeo-map-float-newtype",
            ],
            [
                "resource struct Handle(pub i32); fn main() -> i32 { var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap); var m: HashMap<Handle, i32> = try intrinsic.map.heap(&heap, 2); intrinsic.map.end(move m); return 0; }",
                "zeo-map-resource-newtype",
            ],
            [
                "struct OwnedWrap(pub OwnedString); fn main() -> i32 { var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap); var m: HashMap<OwnedWrap, i32> = try intrinsic.map.heap(&heap, 2); intrinsic.map.end(move m); return 0; }",
                "zeo-map-owned-wrap",
            ],
        ]) {
            const error = rejectMap(context, source);
            assert.ok(
                error.includes("single-field non-resource wrapper"),
                `unexpected error for ${name}: ${error}`,
            );
        }
    },
};
