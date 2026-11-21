use crate::common;

use common::{Workspace, zeo_bin};
use std::process::Command;

fn run_zeo(source: &str, name: &str) -> i32 {
    let workspace = Workspace::new(name);
    let file = workspace.source(source);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = zeo_bin()
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Command::new(executable)
        .status()
        .unwrap()
        .code()
        .expect("process exit code")
}

fn check_fails(source: &str, name: &str) -> String {
    let workspace = Workspace::new(name);
    let file = workspace.source(source);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = zeo_bin()
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "expected build failure, but succeeded"
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn insert_overwrite_get_remove_integer_keys() {
    let code = run_zeo(
        r"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var m = try std.map.heap(i32, i32, &heap, 4);
    defer std.map.end(move m);

    match try std.map.insert(&mut m, 10, 100) {
        Option.Some(_) => { return Result.Ok(1); }
        Option.None => {}
    }
    match try std.map.insert(&mut m, 20, 200) {
        Option.Some(_) => { return Result.Ok(2); }
        Option.None => {}
    }
    match try std.map.insert(&mut m, 10, 150) {
        Option.Some(old) => {
            if old != 100 { return Result.Ok(3); }
        }
        Option.None => { return Result.Ok(4); }
    }

    if std.map.len(&m) != 2 { return Result.Ok(5); }
    if !std.map.contains(&m, 10) || std.map.contains(&m, 99) { return Result.Ok(6); }

    match std.map.get(&m, 10) {
        Option.Some(v) => {
            if *v != 150 { return Result.Ok(7); }
        }
        Option.None => { return Result.Ok(8); }
    }
    match std.map.get(&m, 99) {
        Option.Some(_) => { return Result.Ok(9); }
        Option.None => {}
    }

    match std.map.remove(&mut m, 10) {
        Option.Some(removed) => {
            if removed != 150 { return Result.Ok(10); }
        }
        Option.None => { return Result.Ok(11); }
    }
    match std.map.remove(&mut m, 10) {
        Option.Some(_) => { return Result.Ok(12); }
        Option.None => {}
    }
    if std.map.len(&m) != 1 || std.map.contains(&m, 10) { return Result.Ok(13); }

    var m2: HashMap<i32, i32> = try std.map.heap(&heap, 2);
    defer std.map.end(move m2);
    try std.map.insert(&mut m2, 7, 42);
    match std.map.get(&m2, 7) {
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
",
        "zeo-map-int",
    );
    assert_eq!(code, 42);
}

#[test]
fn get_mut_updates_value_in_place() {
    let code = run_zeo(
        r"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var m = try std.map.heap(i32, i32, &heap, 4);
    defer std.map.end(move m);

    try std.map.insert(&mut m, 1, 32);
    match std.map.get_mut(&mut m, 1) {
        Option.Some(v) => {
            *v = *v + 10;
        }
        Option.None => { return Result.Ok(1); }
    }
    match std.map.get(&m, 1) {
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
",
        "zeo-map-get-mut",
    );
    assert_eq!(code, 42);
}

#[test]
fn rehash_and_tombstone_growth() {
    let code = run_zeo(
        r"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var m = try std.map.heap(i32, i32, &heap, 0);
    defer std.map.end(move m);

    var i: i32 = 0;
    while i < 40 {
        try std.map.insert(&mut m, i, i * 3);
        i = i + 1;
    }
    if std.map.len(&m) != 40 { return Result.Ok(1); }
    if std.map.capacity(&m) < 40 { return Result.Ok(2); }

    i = 0;
    while i < 20 {
        match std.map.remove(&mut m, i) {
            Option.Some(v) => {
                if v != i * 3 { return Result.Ok(3); }
            }
            Option.None => { return Result.Ok(4); }
        }
        i = i + 1;
    }
    if std.map.len(&m) != 20 { return Result.Ok(5); }

    i = 40;
    while i < 70 {
        try std.map.insert(&mut m, i, i * 5);
        i = i + 1;
    }
    if std.map.len(&m) != 50 { return Result.Ok(6); }

    i = 20;
    while i < 40 {
        match std.map.get(&m, i) {
            Option.Some(v) => {
                if *v != i * 3 { return Result.Ok(7); }
            }
            Option.None => { return Result.Ok(8); }
        }
        i = i + 1;
    }
    i = 40;
    while i < 70 {
        match std.map.get(&m, i) {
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
",
        "zeo-map-rehash",
    );
    assert_eq!(code, 42);
}

#[test]
fn text_and_owned_string_keys() {
    let code = run_zeo(
        r#"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);

    var m = try std.map.heap(Text, i32, &heap, 2);
    defer std.map.end(move m);

    try std.map.insert(&mut m, "alpha", 10);
    try std.map.insert(&mut m, "beta", 20);
    try std.map.insert(&mut m, "gamma", 30);
    try std.map.insert(&mut m, "long-key-prefix-a", 15);
    try std.map.insert(&mut m, "long-key-prefix-b", 16);
    if std.map.contains(&m, "long-key-prefix") || std.map.contains(&m, "long-key-prefix-c") { return Result.Ok(21); }
    match std.map.get(&m, "long-key-prefix-b") {
        Option.Some(value) => { if *value != 16 { return Result.Ok(22); } }
        Option.None => { return Result.Ok(23); }
    }

    var backing: [u8; 16] = [0; 16];
    var fixed = std.mem.fixed(&mut backing);
    defer std.mem.end(move fixed);
    match std.text.copy(&mut fixed, "delta") {
        Result.Ok(owned) => {
            defer std.text.release(move owned);
            try std.map.insert(&mut m, std.text.view(&owned), 12);
        }
        Result.Err(_) => {
            return Result.Ok(20);
        }
    }

    match try std.map.insert(&mut m, "alpha", 15) {
        Option.Some(old) => {
            if old != 10 { return Result.Ok(1); }
        }
        Option.None => { return Result.Ok(2); }
    }

    if !std.map.contains(&m, "delta") { return Result.Ok(3); }
    var sum: i32 = 0;
    match std.map.get(&m, "alpha") {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(4); }
    }
    match std.map.get(&m, "delta") {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(5); }
    }
    match std.map.remove(&mut m, "alpha") {
        Option.Some(v) => { sum = sum + v; }
        Option.None => { return Result.Ok(6); }
    }
    if sum != 42 { return Result.Ok(7); }

    var owned_backing: [u8; 16] = [0; 16];
    var owned_fixed = std.mem.fixed(&mut owned_backing);
    defer std.mem.end(move owned_fixed);
    var om = try std.map.heap(OwnedString, i32, &heap, 2);
    defer std.map.end(move om);
    var out: i32 = 0;
    match std.text.copy(&mut owned_fixed, "owned") {
        Result.Ok(owned_key) => {
            try std.map.insert(&mut om, move owned_key, 42);
            match std.map.get(&om, "owned") {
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
"#,
        "zeo-map-text",
    );
    assert_eq!(code, 42);
}

#[test]
fn bool_and_wide_integer_keys() {
    let code = run_zeo(
        r"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);

    var bm = try std.map.heap(bool, i32, &heap, 2);
    defer std.map.end(move bm);
    try std.map.insert(&mut bm, true, 11);
    try std.map.insert(&mut bm, false, 12);

    var wm = try std.map.heap(u128, i32, &heap, 2);
    defer std.map.end(move wm);
    var big: u128 = 340282366920938463463374607431768211400;
    try std.map.insert(&mut wm, big, 19);

    var total: i32 = 0;
    match std.map.get(&bm, true) {
        Option.Some(v) => { total = total + *v; }
        Option.None => { return Result.Ok(1); }
    }
    match std.map.get(&bm, false) {
        Option.Some(v) => { total = total + *v; }
        Option.None => { return Result.Ok(2); }
    }
    match std.map.get(&wm, big) {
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
",
        "zeo-map-wide-bool",
    );
    assert_eq!(code, 42);
}

#[test]
fn rejects_missing_cleanup_and_invalid_borrows() {
    let missing_end = check_fails(
        r"
fn main() -> i32 {
    var heap = std.mem.heap();
    match std.map.heap(i32, i32, &heap, 4) {
        Result.Ok(m) => {
            std.mem.end(move heap);
            return 0;
        }
        Result.Err(_) => {
            std.mem.end(move heap);
            return 1;
        }
    }
}
",
        "zeo-map-missing-end",
    );
    assert!(!missing_end.is_empty());

    let borrow_across_end = check_fails(
        r"
fn main() -> i32 {
    var heap = std.mem.heap();
    match std.map.heap(i32, i32, &heap, 4) {
        Result.Ok(m) => {
            const borrowed = std.map.get(&m, 1);
            std.map.end(move m);
            std.mem.end(move heap);
            match borrowed {
                Option.Some(v) => { return *v; }
                Option.None => { return 0; }
            }
        }
        Result.Err(_) => {
            std.mem.end(move heap);
            return 1;
        }
    }
}
",
        "zeo-map-borrow-end",
    );
    assert!(!borrow_across_end.is_empty());

    let end_with_ref = check_fails(
        r"
fn main() -> i32 {
    var heap = std.mem.heap();
    match std.map.heap(i32, i32, &heap, 4) {
        Result.Ok(m) => {
            std.map.end(&m);
            std.map.end(move m);
            std.mem.end(move heap);
            return 0;
        }
        Result.Err(_) => {
            std.mem.end(move heap);
            return 1;
        }
    }
}
",
        "zeo-map-end-ref",
    );
    assert!(end_with_ref.contains("map.end consumes its map owner"));
}

#[test]
fn emits_freestanding_wasm_c() {
    let workspace = Workspace::new("zeo-map-wasm");
    let source = workspace.source(
        r#"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var m = try std.map.heap(Text, i32, &heap, 4);
    defer std.map.end(move m);
    try std.map.insert(&mut m, "ok", 42);
    match std.map.get(&m, "ok") {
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
"#,
    );
    let c_out = workspace.0.join("map.c");
    let output = zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&c_out)
        .arg("--platform")
        .arg("wasm32-freestanding")
        .arg("--kind")
        .arg("shared-library")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "emit-c failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let emitted = std::fs::read_to_string(&c_out).unwrap();
    assert!(emitted.contains("zeo_heap_alloc"));
    assert!(emitted.contains("zeo_map_hash_bytes"));
}

#[test]
fn supports_single_field_newtype_keys_and_rejects_invalid_wrappers() {
    let code = run_zeo(
        r#"
struct Port(pub u16);
repr(transparent) struct TPort(pub u16);
struct NamedKey { pub id: u32 }
struct OuterPort(pub Port);
struct BigId(pub u128);
struct Flag(pub bool);
struct Label(pub Text);
repr(transparent) struct TLabel(pub Text);

fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);

    var m_port = try std.map.heap(Port, i32, &heap, 4);
    defer std.map.end(move m_port);
    var i: u16 = 0;
    var val: i32 = 0;
    while i < 25 {
        try std.map.insert(&mut m_port, Port(i + 1), val);
        i = i + 1;
        val = val + 2;
    }
    try std.map.insert(&mut m_port, Port(5), 10);
    if !std.map.contains(&m_port, Port(5)) { return Result.Ok(1); }
    match std.map.get_mut(&mut m_port, Port(5)) {
        Option.Some(v) => { *v = *v + 2; }
        Option.None => { return Result.Ok(2); }
    }
    match std.map.remove(&mut m_port, Port(6)) {
        Option.Some(v) => { if v != 10 { return Result.Ok(3); } }
        Option.None => { return Result.Ok(4); }
    }

    var m_tport = try std.map.heap(TPort, i32, &heap, 2);
    defer std.map.end(move m_tport);
    try std.map.insert(&mut m_tport, TPort(80), 5);

    var m_named = try std.map.heap(NamedKey, i32, &heap, 2);
    defer std.map.end(move m_named);
    try std.map.insert(&mut m_named, NamedKey { id: 99 }, 5);

    var m_outer = try std.map.heap(OuterPort, i32, &heap, 2);
    defer std.map.end(move m_outer);
    try std.map.insert(&mut m_outer, OuterPort(Port(7)), 5);

    var m_big = try std.map.heap(BigId, i32, &heap, 2);
    defer std.map.end(move m_big);
    try std.map.insert(&mut m_big, BigId(123456789), 5);

    var m_flag = try std.map.heap(Flag, i32, &heap, 2);
    defer std.map.end(move m_flag);
    try std.map.insert(&mut m_flag, Flag(true), 5);

    var m_label = try std.map.heap(Label, i32, &heap, 2);
    defer std.map.end(move m_label);
    try std.map.insert(&mut m_label, Label("alpha"), 3);
    try std.map.insert(&mut m_label, Label("beta"), 2);

    var m_tlabel = try std.map.heap(TLabel, i32, &heap, 2);
    defer std.map.end(move m_tlabel);
    try std.map.insert(&mut m_tlabel, TLabel("gamma"), 3);

    var sum: i32 = 0;
    match std.map.get(&m_port, Port(5)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(5); }
    }
    match std.map.get(&m_tport, TPort(80)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(6); }
    }
    match std.map.get(&m_named, NamedKey { id: 99 }) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(7); }
    }
    match std.map.get(&m_outer, OuterPort(Port(7))) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(8); }
    }
    match std.map.get(&m_big, BigId(123456789)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(9); }
    }
    match std.map.get(&m_flag, Flag(true)) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(10); }
    }
    match std.map.get(&m_label, Label("beta")) {
        Option.Some(v) => { sum = sum + *v; }
        Option.None => { return Result.Ok(11); }
    }
    match std.map.get(&m_tlabel, TLabel("gamma")) {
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
"#,
        "zeo-map-newtypes",
    );
    assert_eq!(code, 42);

    for (source, name) in [
        (
            "struct Two { a: u16, b: u16 } fn main() -> i32 { var heap = std.mem.heap(); defer std.mem.end(move heap); var m: HashMap<Two, i32> = try std.map.heap(&heap, 2); std.map.end(move m); return 0; }",
            "zeo-map-two-fields",
        ),
        (
            "struct Metric(pub f64); fn main() -> i32 { var heap = std.mem.heap(); defer std.mem.end(move heap); var m: HashMap<Metric, i32> = try std.map.heap(&heap, 2); std.map.end(move m); return 0; }",
            "zeo-map-float-newtype",
        ),
        (
            "resource struct Handle(pub i32); fn main() -> i32 { var heap = std.mem.heap(); defer std.mem.end(move heap); var m: HashMap<Handle, i32> = try std.map.heap(&heap, 2); std.map.end(move m); return 0; }",
            "zeo-map-resource-newtype",
        ),
        (
            "struct OwnedWrap(pub OwnedString); fn main() -> i32 { var heap = std.mem.heap(); defer std.mem.end(move heap); var m: HashMap<OwnedWrap, i32> = try std.map.heap(&heap, 2); std.map.end(move m); return 0; }",
            "zeo-map-owned-wrap",
        ),
    ] {
        let error = check_fails(source, name);
        assert!(
            error.contains("single-field non-resource wrapper"),
            "unexpected error for {name}: {error}"
        );
    }
}
