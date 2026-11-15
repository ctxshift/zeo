use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn shortens_exclusive_borrows_across_fields_loops_and_cleanup() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn increment(value: &mut i32) -> void { *value = *value + 1; }
fn shorten<'a, 'b>(value: &'a mut i32) -> &'b mut i32 where 'a: 'b {
    return move value;
}
resource struct Handle { id: i32 }
fn release(handle: Handle) -> void { unsafe { std.ownership.assume_released(move handle); } }
fn main() -> i32 {
    var values = [19, 20];
    const left = &mut values[0];
    const right = &mut values[1];
    const child = shorten(&mut *left);
    increment(&mut *child);
    increment(&mut *left);
    increment(move right);
    var count = 0;
    while count < 2 {
        const item = &mut values[0];
        increment(move item);
        count = count + 1;
    }
    const stop = &values[0];
    while true {
        const saved = *stop;
        values[0] = saved;
        break;
    }
    const handle = new Handle { id: 1 };
    const borrowed = &handle;
    var observed = 0;
    {
        defer { release(move handle); }
        defer { observed = (*borrowed).id; }
    }
    return values[0] + values[1] - observed - 1;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_conflicting_borrows_and_unjustified_lifetimes() {
    for (source, message) in [
        (
            "fn bad() -> i32 { var x = 1; const p = &x; { x = 2; { const p = 0; } } return *p; }",
            "live borrow",
        ),
        (
            "struct P { value: i32, pending: Result<i32, i32> } fn get(p: &P) -> &i32 { return &(*p).value; } fn bad() -> i32 { const p = new P { value: 0, pending: Result.Err(1) }; return move *get(&p); }",
            "unhandled Result",
        ),
        (
            "enum E { A, B } fn change(p: &mut i32) -> bool { *p = 2; return true; } fn bad() -> i32 { var x = 1; const p = &x; match E.B { E.A => {} E.B if change(&mut x) => { return *p; } E.B => {} } return 0; }",
            "live borrow",
        ),
        (
            "struct Inner { x: i32 } struct Outer { dummy: i32, inner: Inner } fn get(p: &mut Outer) -> &mut Inner { return &mut (*p).inner; } fn bad() -> void { var v = new Outer { dummy: 0, inner: new Inner { x: 0 } }; const p = get(&mut v); const a = &mut (*p).x; const b = &mut v.inner.x; *a = 1; *b = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var x = 1; const p = &x; { const p = 0; x = 2; } return *p; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> void { const x = 1; const invalid: &'a i32 = &x; }",
            "declared lifetime relationship",
        ),
        (
            "fn consume(p: &mut i32) -> void { *p = 2; } fn bad() -> void { var x = 1; const p = &mut x; const child = &*p; consume(move p); const y = *child; }",
            "live borrow",
        ),
        (
            "fn bad(p: &mut i32) -> &i32 { defer { *p = 3; } return &*p; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; defer { const y = *p; } { defer { x = 2; } } }",
            "live borrow",
        ),
        (
            "resource struct H { id: i32 } fn bad() -> void { const h = new H { id: 1 }; const p = &h; defer { const y = (*p).id; } defer { std.ownership.leak(move h); } }",
            "live borrow",
        ),
        (
            "fn bad(a: &i32, b: &i32) -> &i32 { return a; }",
            "ambiguous returned borrow",
        ),
        (
            "fn bad<'a>(a: &'a i32) -> &'a i32 { const local = 1; return &local; }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a, 'b>(a: &'a i32, b: &'b i32) -> &'a i32 { return b; }",
            "input lifetime relationships",
        ),
        (
            "fn bad(a: &'missing i32) -> void {}",
            "undeclared parameter lifetime",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; x = 2; const y = *p; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const y = x; *p = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { const x = 1; const p = &mut x; }",
            "mutable storage",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; *p = 2; }",
            "shared reference",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const child = &mut *p; *p = 2; *child = 3; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const q = move p; *p = 2; *q = 3; }",
            "moved value",
        ),
        (
            "fn both(a: &mut i32, b: &i32) -> void {} fn bad() -> void { var x = 1; both(&mut x, &x); }",
            "live borrow",
        ),
        (
            "fn bad(i: usize) -> void { var x = [1, 2]; const p = &mut x[i]; const q = &x[0]; *p = *q; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; defer { const y = *p; } x = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; while x < 3 { const y = *p; x = x + 1; } }",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{source}\nfn main() -> i32 {{ return 0; }}"));
        let result = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && diagnostic.contains(message),
            "expected {message}: {diagnostic}"
        );
    }
}

#[test]
fn returns_borrows_using_declared_lifetime_relationships() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn choose<'a>(left: &'a i32, right: &'a i32, take_left: bool) -> &'a i32 {
    if take_left { return left; }
    return right;
}
fn identity(value: &i32) -> &i32 { return value; }
fn main() -> i32 {
    var left = 41;
    const right = 7;
    const selected = choose(&left, &right, true);
    const value = *identity(selected);
    left = 1;
    return value + left;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn executes_returned_borrows_with_runtime_c_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn choose<'a>(a: &'a i32, b: &'a i32, first: bool) -> &'a i32 {
    if first { return a; } return b;
}
fn increment(value: &mut i32) -> void { *value = *value + 1; }
fn scenario(input: i32) -> i32 {
    var left = 40;
    const right = 6;
    const selected = choose(&left, &right, input == 0);
    const answer = *selected;
    increment(&mut left);
    const second = choose(&answer, &left, true);
    return *second + 2;
}
fn main() -> i32 { return 0; }
"#,
    );
    for checks in ["on", "off"] {
        let generated = workspace.0.join("generated.c");
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let code = std::fs::read_to_string(&generated).unwrap();
        let prototypes: Vec<_> = code
            .lines()
            .filter(|line| {
                line.ends_with(';') && line.contains("zeo_v0") && line.contains("zeo_v2")
            })
            .collect();
        assert_eq!(
            prototypes.len(),
            1,
            "one version of the lifetime-parameterized choose function"
        );
        let prototype = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(int32_t zeo_v0);"))
            .unwrap();
        let scenario = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(int32_t zeo_v0);");
        let driver = workspace.write_file("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {scenario}((int32_t)strtol(argv[1], 0, 10)); }}"));
        for optimized in [false, true] {
            let compile = crate::compile_float_driver(&workspace, &driver, optimized);
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            for (input, expected) in [("0", 42), ("1", 8)] {
                assert_eq!(
                    Command::new(workspace.executable())
                        .arg(input)
                        .status()
                        .unwrap()
                        .code(),
                    Some(expected)
                );
            }
        }
    }
}

#[test]
fn executes_resource_transfer_with_runtime_c_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
resource struct Handle { id: i32 }
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { std.ownership.assume_released(move handle); }
    return id;
}
fn work(fail: bool) -> Result<Handle, i32> {
    var released = 0;
    defer {
        if fail { if released != 42 { std.num.assert_exact(i8, 1000); } }
        else { if released != 0 { std.num.assert_exact(i8, 1000); } }
    }
    const handle = new Handle { id: 42 };
    errdefer { released = release(move handle); }
    if fail { return Result.Err(7); }
    return Result.Ok(move handle);
}
fn scenario(input: i32) -> i32 {
    match work(input != 0) {
        Result.Ok(handle) => { return release(move handle); }
        Result.Err(code) => { return code; }
    }
}
fn main() -> i32 { return 0; }
"#,
    );
    for checks in ["on", "off"] {
        let generated = workspace.0.join("generated.c");
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let code = std::fs::read_to_string(generated).unwrap();
        let prototype = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(int32_t zeo_v0);"))
            .unwrap();
        let scenario = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(int32_t zeo_v0);");
        let driver = workspace.write_file("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {scenario}((int32_t)strtol(argv[1], 0, 10)); }}"));
        for optimized in [false, true] {
            let compile = crate::compile_float_driver(&workspace, &driver, optimized);
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            for (input, expected) in [("0", 42), ("1", 7), ("2", 7)] {
                let run = Command::new(workspace.executable())
                    .arg(input)
                    .output()
                    .unwrap();
                assert_eq!(
                    run.status.code(),
                    Some(expected),
                    "{checks}/{optimized}: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
            }
        }
    }
}

#[test]
fn transfers_resources_and_runs_explicit_release() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
resource struct Handle { id: i32 }
struct Pair { first: Handle, second: Handle }
fn acquire(id: i32) -> Handle { return new Handle { id: id }; }
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { std.ownership.assume_released(move handle); }
    return id;
}

fn transfer(handle: Handle) -> Handle { return move handle; }
fn return_from_loop(stop: bool) -> i32 {
    const handle = acquire(9);
    while stop { release(move handle); return 9; }
    return release(move handle);
}
fn main() -> i32 {
    var order = 0;
    {
        const pair = new Pair { first: acquire(1), second: transfer(acquire(2)) };
        defer { order = order * 10 + release(move pair.first); }
        defer { order = order * 10 + release(move pair.second); }
        if pair.first.id != 1 || pair.second.id != 2 { return 1; }
    }
    const intentionally_leaked = acquire(3);
    std.ownership.leak(move intentionally_leaked);
    var initialized: Handle;
    initialized.id = 8;
    initialized.id = 9;
    if release(move initialized) != 9 { return 3; }
    if order != 21 { return 2; }
    if return_from_loop(true) != 9 || return_from_loop(false) != 9 { return 4; }
    var repeated = acquire(4);
    var iteration = 0;
    while iteration < 2 {
        release(move repeated);
        repeated = acquire(4);
        iteration = iteration + 1;
    }
    release(move repeated);
    return 42;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn releases_partial_resources_and_preserves_retry_owners() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(r#"
resource struct Handle { id: i32 }
struct Pair { first: Handle, second: Handle }
struct Retry { code: i32, handle: Handle }
fn acquire(id: i32, fail: bool) -> Result<Handle, i32> {
    if fail { return Result.Err(id); }
    return Result.Ok(new Handle { id: id });
}
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { std.ownership.assume_released(move handle); }
    return id;
}
fn prepare(fail_second: bool) -> Result<Pair, i32> {
    var order = 0;
    defer {
        if fail_second { if order != 1 { std.num.assert_exact(i8, 1000); } }
        else { if order != 0 { std.num.assert_exact(i8, 1000); } }
    }
    var pair: Pair;
    pair.first = try acquire(1, false);
    errdefer { order = order * 10 + release(move pair.first); }
    pair.second = try acquire(2, fail_second);
    errdefer { order = order * 10 + release(move pair.second); }
    return Result.Ok(move pair);
}
fn close_consuming(handle: Handle) -> Result<void, i32> {
    const id = release(move handle);
    return Result.Err(id);
}
fn close_retry(handle: Handle, fail: bool) -> Result<void, Retry> {
    if fail { return Result.Err(new Retry { code: 7, handle: move handle }); }
    release(move handle);
    return Result.Ok();
}
fn main() -> i32 {
    match prepare(true) {
        Result.Err(code) => { if code != 2 { return 1; } }
        Result.Ok(pair) => { release(move pair.first); release(move pair.second); return 2; }
    }
    const prepared = prepare(false);
    match move prepared {
        Result.Err(_) => { return 3; }
        Result.Ok(pair) => {
            match close_consuming(move pair.first) { Result.Err(code) => { if code != 1 { release(move pair.second); return 4; } } Result.Ok => {} }
            match close_retry(move pair.second, true) {
                Result.Ok => { return 5; }
                Result.Err(retry) => {
                    if retry.code != 7 { release(move retry.handle); return 6; }
                    match close_retry(move retry.handle, false) {
                        Result.Ok => { return 42; }
                        Result.Err(again) => { release(move again.handle); return 7; }
                    }
                }
            }
        }
    }
}
"#);
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_lost_copied_reserved_and_moved_resources() {
    let prefix = "resource struct Handle { id: i32 } struct Pair { a: Handle, b: Handle } fn acquire() -> Handle { return new Handle { id: 1 }; } fn release(handle: Handle) -> void { unsafe { std.ownership.assume_released(move handle); } } fn fail() -> Result<void,i32> { return Result.Err(7); } ";
    for (body, expected) in [
        (
            "fn main() -> i32 { var h = acquire(); var i = 0; while i < 2 { release(move h); i = i + 1; } h.id = 1; release(move h); return 0; }",
            "later loop iteration",
        ),
        (
            "fn main() -> i32 { const h = acquire(); return 0; }",
            "unreleased resource",
        ),
        (
            "fn main() -> i32 { var h = acquire(); h.id = 2; return 0; }",
            "unreleased resource",
        ),
        (
            "fn main() -> i32 { var h: Handle; h.id = 1; return 0; }",
            "unreleased resource",
        ),
        (
            "fn main() -> i32 { var pair: Pair; pair.a.id = 1; pair.b.id = 2; release(move pair.a); return 0; }",
            "unreleased resource",
        ),
        (
            "fn main() -> i32 { const h = acquire(); const copy = h; release(move copy); release(move h); return 0; }",
            "explicit move",
        ),
        (
            "fn main() -> i32 { const h = acquire(); release(move h); return h.id; }",
            "moved value",
        ),
        (
            "fn main() -> i32 { const h = acquire(); release(move h); release(move h); return 0; }",
            "moved value",
        ),
        (
            "fn bad() -> Handle { const h = acquire(); defer release(move h); return move h; } fn main() -> i32 { return 0; }",
            "reserved by unconditional",
        ),
        (
            "fn bad() -> Result<Handle,i32> { const h = acquire(); errdefer release(move h); const transferred = move h; try fail(); return Result.Ok(move transferred); } fn main() -> i32 { return 0; }",
            "moved value",
        ),
        (
            "fn main() -> i32 { var h = acquire(); h = acquire(); release(move h); return 0; }",
            "overwrite an unreleased",
        ),
        (
            "fn main() -> i32 { const h = acquire(); _ = move h; return 0; }",
            "cannot discard a resource",
        ),
        (
            "fn main() -> i32 { const value: Option<Handle> = Option.Some(acquire()); match move value { Option.Some(_) => {} Option.None => {} } return 0; }",
            "owning payload",
        ),
        (
            "fn main() -> i32 { const pair = new Pair { a: acquire(), b: acquire() }; release(move pair.a); release(move pair.b); return pair.a.id; }",
            "moved value",
        ),
        (
            "fn main() -> i32 { const h = acquire(); const borrowed = &h; release(move h); return (*borrowed).id; }",
            "live borrow",
        ),
        (
            "fn main() -> i32 { const h = acquire(); std.ownership.assume_released(move h); return 0; }",
            "requires an unsafe block",
        ),
        (
            "fn main() -> i32 { const h = acquire(); const copies = [move h; 2]; std.ownership.leak(move copies); return 0; }",
            "cannot be copied",
        ),
    ] {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{prefix}{body}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn rebinds_local_references_and_views_across_control_flow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
fn pick<'a>(first: &'a i32, second: &'a i32, choose_second: bool) -> &'a i32 {
    var current: &'a i32 = first;
    if choose_second {
        current = second;
    }
    return current;
}
fn main() -> i32 {
    var a: i32 = 10;
    var b: i32 = 32;
    var r = &a;
    if *r != 10 { return 1; }
    r = &b;
    a = 1;
    if *r != 32 { return 2; }
    var m = &mut a;
    *m = 5;
    m = &mut b;
    *m = 37;
    a = 4;
    if *m != 37 { return 3; }
    if a != 4 || b != 37 { return 3; }

    var storage_a: [u8; 8] = [0; 8];
    var storage_b: [u8; 8] = [0; 8];
    var alloc_a = std.mem.fixed(&mut storage_a);
    defer std.mem.end(move alloc_a);
    var alloc_b = std.mem.fixed(&mut storage_b);
    defer std.mem.end(move alloc_b);
    var buf_a = std.mem.allocate_or_panic(&mut alloc_a, 4, 0);
    var buf_b = std.mem.allocate_or_panic(&mut alloc_b, 4, 0);
    {
        const ma = std.mem.slice_mut(&mut buf_a);
        ma[0] = 10;
        ma[1] = 20;
        ma[2] = 30;
        ma[3] = 40;
    }
    var ok: bool = true;
    var view = std.mem.slice(&buf_a);
    var i: usize = 0;
    while i < 2 {
        view = std.mem.subslice(view, 1, std.mem.len(view) - 1);
        i = i + 1;
    }
    if view[0] != 30 { ok = false; }
    view = std.mem.slice(&buf_b);
    std.mem.release(move buf_a);
    if std.mem.len(view) != 4 { ok = false; }
    var mut_view = std.mem.slice_mut(&mut buf_b);
    mut_view = std.mem.subslice_mut(move mut_view, 1, 2);
    mut_view[0] = 12;
    std.mem.release(move buf_b);
    if !ok { return 4; }

    var text: Text = "first";
    text = "second";
    if std.text.len(text) != 6 { return 6; }

    const chosen = pick(&a, &b, true);
    return *chosen + 5;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_unsound_local_reference_reassignment() {
    let cases = [
        (
            "fn bad() -> i32 { var a: i32 = 1; var r = &a; { var b: i32 = 2; r = &b; } return *r; }",
            "outlive",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var i: i32 = 0; var r = &a; while i < 1 { var b: i32 = 2; r = &b; break; } return *r; }",
            "outlive",
        ),
        (
            "fn bad(flag: bool) -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; if flag { r = &b; } b = 9; return *r; }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; var i: i32 = 0; while i < 2 { const prev = *r; b = 9; r = &b; i = i + 1; } return 0; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> &'a i32 { var r: &'a i32 = p; var local: i32 = 1; r = &local; return r; }",
            "local initializer",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; r = &b; b = 9; return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn stores_borrows_in_options_structs_enums_and_tuples() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
struct SlicePair {
    head: Slice,
    label: Text,
}
enum EitherView {
    Bytes(Slice),
    Empty,
}
enum MutView {
    Writable(SliceMut),
    Done,
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var alloc = std.mem.fixed(&mut storage);
    var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0);
    {
        const s = std.mem.slice_mut(&mut buf);
        s[0] = 20;
        s[1] = 22;
    }
    const opt: Option<Slice> = Option.Some(std.mem.slice(&buf));
    const pair = new SlicePair { head: std.mem.slice(&buf), label: "ok" };
    const tuple: (Slice, Text) = (pair.head, pair.label);
    const either: EitherView = EitherView.Bytes(tuple.0);
    var total: i32 = 0;
    var ok: bool = true;
    match opt {
        Option.Some(s) => { total = total + std.num.assert_exact(i32, s[0]); }
        Option.None => { ok = false; }
    }
    match either {
        EitherView.Bytes(s) => { total = total + std.num.assert_exact(i32, s[1]); }
        EitherView.Empty => { ok = false; }
    }
    if std.text.len(tuple.1) != 2 { ok = false; }

    const wrapped: Option<SliceMut> = Option.Some(std.mem.slice_mut(&mut buf));
    match move wrapped {
        Option.Some(mut_s) => { mut_s[2] = 42; }
        Option.None => { ok = false; }
    }
    const tagged = MutView.Writable(std.mem.slice_mut(&mut buf));
    match move tagged {
        MutView.Writable(mut_s) => {
            if mut_s[2] != 42 { ok = false; }
        }
        MutView.Done => { ok = false; }
    }
    std.mem.release(move buf);
    std.mem.end(move alloc);
    if !ok { return 1; }
    return total;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_aliasing_and_escape_through_borrow_containers() {
    let cases = [
        (
            "fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const opt: Option<Slice> = Option.Some(std.mem.slice(&buf)); std.mem.release(move buf); match opt { Option.Some(s) => { const _x = s[0]; } Option.None => {} } std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "struct BoxedSlice { slice: Slice } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const boxed = new BoxedSlice { slice: std.mem.slice(&buf) }; std.mem.release(move buf); const _x = boxed.slice[0]; std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "struct MutBox { slice: SliceMut } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const boxed = new MutBox { slice: std.mem.slice_mut(&mut buf) }; const other = std.mem.slice(&buf); const _y = other[0]; const _x = boxed.slice[0]; std.mem.release(move buf); std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> Option<Slice<'a>> { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const opt = Option.Some(std.mem.slice(&buf)); std.mem.release(move buf); std.mem.end(move alloc); return opt; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("use std; {body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn validates_second_pass_assign_continue_and_defer_borrows() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
fn next_slice_idx(idx: &mut usize) -> u8 {
    *idx = 2;
    return 10;
}
fn main() -> i32 {
    var x: i32 = 10;
    var y: i32 = 20;
    var p = &mut x;
    *p = *p + 5;
    if x != 15 { return 1; }

    var storage: [u8; 8] = [0; 8];
    var alloc = std.mem.fixed(&mut storage);
    defer std.mem.end(move alloc);
    var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0);
    defer std.mem.release(move buf);
    const s = std.mem.slice_mut(&mut buf);
    s[0] = 7;
    s[1] = s[0] + 3;
    var si: usize = 0;
    s[si] = next_slice_idx(&mut si);
    if s[1] != 10 || s[2] != 10 { return 2; }

    var r = &x;
    var i: i32 = 0;
    while i < 2 {
        if i == 0 {
            r = &y;
            i = i + 1;
            continue;
        }
        i = i + 1;
    }
    if *r != 20 { return 3; }

    var a: i32 = 1;
    var b: i32 = 2;
    var dr = &a;
    {
        defer { a = 9; }
        defer { dr = &b; }
    }
    if a != 9 || *dr != 2 { return 4; }
    return *r + a + std.num.assert_exact(i32, s[2]) + 3;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_second_pass_assign_continue_and_defer_borrow_holes() {
    let cases = [
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; var p = &mut x; *p = take_mut(move p); return 0; }",
            "live borrow",
        ),
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; var p = &mut x; *p = take_mut(move p); return 0; }",
            "live borrow",
        ),
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; const p = &mut x; *p = take_mut(&mut *p); return *p; }",
            "live borrow",
        ),
        (
            "fn take_slice(s: SliceMut) -> u8 { return s[0]; } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const s = std.mem.slice_mut(&mut buf); s[0] = take_slice(move s); std.mem.release(move buf); std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "fn rebind_slice<'a>(s: &mut SliceMut<'a>, next: SliceMut<'a>) -> u8 { *s = move next; return 1; } fn bad() -> void { var st_a: [u8; 8] = [0; 8]; var st_b: [u8; 8] = [0; 8]; var al_a = std.mem.fixed(&mut st_a); var al_b = std.mem.fixed(&mut st_b); var buf_a = std.mem.allocate_or_panic(&mut al_a, 4, 0); var buf_b = std.mem.allocate_or_panic(&mut al_b, 4, 0); var s = std.mem.slice_mut(&mut buf_a); s[0] = rebind_slice(&mut s, std.mem.slice_mut(&mut buf_b)); std.mem.release(move buf_a); std.mem.release(move buf_b); std.mem.end(move al_a); std.mem.end(move al_b); }",
            "live borrow",
        ),
        (
            "fn drop_buf<'a>(b: Buffer<'a>) -> u8 { std.mem.release(move b); return 1; } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const s = std.mem.slice_mut(&mut buf); s[0] = drop_buf(move buf); std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "resource struct Idx { val: usize } fn drop_idx(i: Idx) -> i32 { unsafe { std.ownership.assume_released(move i); } return 1; } fn bad() -> i32 { var arr = [0, 0]; const r = new Idx { val: 0 }; arr[r.val] = drop_idx(move r); return arr[0]; }",
            "moved value",
        ),
        (
            "fn bad() -> i32 { var x = 1; var y = 2; var r = &mut x; var i = 0; while i < 2 { if i == 0 { r = &mut y; i = i + 1; continue; } y = 9; i = i + 1; } return *r; }",
            "live borrow",
        ),
        (
            "fn bad(c: bool) -> i32 { var x = 1; var y = 2; var r = &mut x; var i = 0; while i < 2 { r = &mut y; if c { i = i + 1; continue; } else { r = &mut x; } y = 9; i = i + 1; } return *r; }",
            "live borrow",
        ),
        (
            "fn bad(c: bool) -> i32 { var a = 1; var b = 2; var r = &a; while true { if c { r = &b; continue; } break; } b = 9; return *r; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var a = 1; var b = 2; var r = &a; defer { b = 9; const _v = *r; } defer { r = &b; } }",
            "live borrow",
        ),
        (
            "fn bad() -> Result<i32, i32> { var a = 1; var b = 2; var r = &a; errdefer { a = 9; const _v = *r; } r = &b; return Result.Ok(0); }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var a = 1; var b = 2; var r = &a; { defer { r = &b; } } b = 9; return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("use std; {body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}
