mod support;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicUsize = AtomicUsize::new(0);

#[test]
fn shortens_exclusive_borrows_across_fields_loops_and_cleanup() {
    let workspace = Workspace::new();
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
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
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
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{source}\nfn main() -> i32 {{ return 0; }}"));
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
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
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn executes_returned_borrows_with_runtime_c_inputs() {
    let workspace = Workspace::new();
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
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        let driver = workspace.write("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {scenario}((int32_t)strtol(argv[1], 0, 10)); }}"));
        for optimized in [false, true] {
            let compile = compile_float_driver(&workspace, &driver, optimized);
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
    let workspace = Workspace::new();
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
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        let driver = workspace.write("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {scenario}((int32_t)strtol(argv[1], 0, 10)); }}"));
        for optimized in [false, true] {
            let compile = compile_float_driver(&workspace, &driver, optimized);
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
    let workspace = Workspace::new();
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
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn releases_partial_resources_and_preserves_retry_owners() {
    let workspace = Workspace::new();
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
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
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
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{prefix}{body}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
fn runs_result_cleanup_on_every_structured_exit() {
    let workspace = Workspace::new();
    let source = workspace.source(r#"
fn fail() -> Result<void, i32> { return Result.Err(7); }
fn work(propagate: bool) -> Result<i32, i32> {
    var order = 0;
    defer { if order != 321 { std.num.assert_exact(i8, 1000); } }
    errdefer { order = order * 10 + 1; }
    defer { order = order * 10 + 2; }
    {
        errdefer { order = order * 10 + 3; }
        if propagate { try fail(); }
        return Result.Err(7);
    }
}
fn success() -> Result<void, i32> {
    errdefer { std.num.assert_exact(i8, 1000); }
    return Result.Ok();
}
struct Both { operation: i32, cleanup: i32 }
fn preserve() -> Result<void, Both> {
    var cleanup = 0;
    var operation = 0;
    {
        defer { match fail() { Result.Err(code) => { cleanup = code; } Result.Ok => {} } }
        match fail() { Result.Err(code) => { operation = code; } Result.Ok => {} }
    }
    return Result.Err(new Both { operation: operation, cleanup: cleanup });
}
fn main() -> i32 {
    _ = success();
    match work(true) { Result.Err(code) => { if code != 7 { return 1; } } _ => { return 2; } }
    match work(false) { Result.Err(code) => { if code != 7 { return 3; } } _ => { return 4; } }
    match preserve() { Result.Err(both) => { if both.operation != 7 || both.cleanup != 7 { return 5; } } _ => { return 6; } }
    var count = 0;
    var i = 0;
    while i < 3 {
        defer { count = count + 1; }
        i = i + 1;
        if i == 1 { continue; }
        if i == 3 { break; }
    }
    if count != 3 { return 7; }
    var later: i32;
    var saved = 0;
    {
        defer { saved = later; }
        later = 42;
        const later = 1;
    }
    return saved;
}
"#);
    for profile in ["debug", "shipping"] {
        for checks in ["on", "off"] {
            let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args(["--profile", profile, "--runtime-checks", checks])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            assert_eq!(workspace.run().code(), Some(42), "{profile} / {checks}");
        }
    }
}

#[test]
fn rejects_invalid_error_and_deferred_control_flow() {
    let prefix = "fn fail() -> Result<i32, i32> { return Result.Err(7); } ";
    for (body, expected) in [
        (
            "fn main() -> i32 { fail(); return 0; }",
            "Result must be handled",
        ),
        (
            "fn main() -> i32 { var r = fail(); r = fail(); _ = r; return 0; }",
            "overwrite an unhandled Result",
        ),
        (
            "fn main() -> i32 { const r = fail(); if true { _ = r; } return 0; }",
            "unhandled Result",
        ),
        (
            "fn main() -> i32 { const r = fail(); const borrowed = &r; return 0; }",
            "unhandled Result",
        ),
        (
            "fn ignore(r: Result<i32, i32>) -> void {} fn main() -> i32 { return 0; }",
            "unhandled Result",
        ),
        (
            "fn main() -> i32 { while true { const r = fail(); break; } return 0; }",
            "unhandled Result",
        ),
        (
            "fn main() -> i32 { return try fail(); }",
            "function returning Result",
        ),
        (
            "fn bad() -> Result<i32, bool> { return Result.Ok(try fail()); } fn main() -> i32 { return 0; }",
            "expected bool, found i32",
        ),
        (
            "fn main() -> i32 { defer { return 1; } return 0; }",
            "deferred code cannot return",
        ),
        (
            "fn bad() -> Result<i32, i32> { defer { const n = try fail(); } return Result.Ok(0); } fn main() -> i32 { return 0; }",
            "try cannot propagate",
        ),
        (
            "fn main() -> i32 { defer { await fail(); } return 0; }",
            "cleanup cannot suspend",
        ),
        (
            "fn main() -> i32 { while true { defer { break; } break; } return 0; }",
            "loop control outside a loop",
        ),
        (
            "fn main() -> i32 { errdefer {} return 0; }",
            "errdefer requires",
        ),
        (
            "fn main() -> i32 { var n: i32; defer { const read = n; } return 0; }",
            "uninitialized",
        ),
        (
            "fn main() -> i32 { var n: i32; defer { const read = n; } if true { return 0; } n = 1; return 0; }",
            "uninitialized",
        ),
    ] {
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{prefix}{body}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
fn panic_terminates_without_running_deferred_cleanup() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
fn main() -> i32 {
    defer { std.num.assert_exact(i8, 1000); }
    var zero = 0;
    return 1 / zero;
}
"#,
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(workspace.executable()).output().unwrap();
    assert_eq!(run.status.code(), Some(101));
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("division by zero") && !stderr.contains("conversion"),
        "{stderr}"
    );
}

#[test]
fn propagates_typed_results_and_runs_deferred_cleanup() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
enum Failure { Bad(i32) }
fn operation(ok: bool) -> Result<i32, Failure> {
    if ok { return Result.Ok(42); }
    return Result.Err(Failure.Bad(7));
}
fn forwarded(ok: bool) -> Result<i32, Failure> {
    const value = try operation(ok);
    return Result.Ok(value);
}
fn saved() -> i32 {
    var value = 42;
    defer { value = 1; }
    return value;
}
fn main() -> i32 {
    var order = 0;
    {
        defer { order = order * 10 + 1; }
        defer { order = order * 10 + 2; }
        { defer { order = order * 10 + 3; } }
    }
    if order != 321 || saved() != 42 { return 1; }
    match forwarded(false) {
        Result.Err(error) => {
            match error { Failure.Bad(code) => { if code != 7 { return 2; } } }
        }
        _ => { return 3; }
    }
    match forwarded(true) {
        Result.Ok(value) => { return value; }
        Result.Err(_) => { return 4; }
    }
}
"#,
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn rejects_unhandled_result_bindings() {
    let workspace = Workspace::new();
    let source = workspace.source("fn failure() -> Result<i32, i32> { return Result.Err(7); } fn main() -> i32 { const ignored = failure(); return 0; }");
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(workspace.0.join("ignored.c"))
        .output()
        .unwrap();
    assert!(
        !emit.status.success()
            && String::from_utf8_lossy(&emit.stderr).contains("unhandled Result")
    );
}

#[test]
fn keeps_results_pending_through_aggregates_and_evaluation() {
    let prefix = "fn fail() -> Result<i32, i32> { return Result.Err(7); } fn consume(r: Result<i32,i32>, n: i32) -> Result<i32,i32> { _ = r; return Result.Ok(n); } ";
    for body in [
        "fn main() -> i32 { const wrapped = [fail()]; return 0; }",
        "fn main() -> i32 { const wrapped = (fail(), 1); return 0; }",
        "fn main() -> i32 { const wrapped = Option.Some(fail()); return 0; }",
        "fn main() -> i32 { const wrapped = [fail(), fail()]; _ = wrapped[0]; return 0; }",
        "fn main() -> i32 { const wrapped = [fail(), fail()]; const i = 0; _ = wrapped[i]; return 0; }",
        "fn main() -> i32 { const wrapped = (fail(), fail()); const borrowed = &wrapped.0; _ = *borrowed; return 0; }",
        "fn main() -> i32 { var a = [fail()]; _ = a; const i = 0; a[i] = fail(); return 0; }",
        "fn main() -> i32 { var r = fail(); _ = r; var i = 0; while i < 2 { r = fail(); i = i + 1; } _ = r; return 0; }",
        "fn main() -> i32 { var r = fail(); _ = r; var i = 0; while i < 2 { r = fail(); i = i + 1; continue; } _ = r; return 0; }",
        "fn bad() -> Result<i32,i32> { const r = fail(); return consume(r, try fail()); } fn main() -> i32 { return 0; }",
        "fn bad() -> Result<i32,i32> { return consume(fail(), try fail()); } fn main() -> i32 { return 0; }",
        "fn bad() -> Result<i32,i32> { const pair = (fail(), try fail()); _ = pair; return Result.Ok(0); } fn main() -> i32 { return 0; }",
        "fn main() -> i32 { const number = (fail(), 42).1; return number; }",
        "fn main() -> i32 { const empty = [fail(); 0]; return 0; }",
    ] {
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{prefix}{body}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains("unhandled Result"),
            "{body}: {diagnostic}"
        );
    }
    let workspace = Workspace::new();
    let source = workspace.source(&format!(
        r#"{prefix}
fn main() -> i32 {{
    var pair = (fail(), fail());
    _ = pair.0;
    pair.0 = fail();
    _ = pair.0;
    _ = pair.1;
    const array = [fail(), fail()];
    _ = array[0];
    _ = array[1];
    const wrapped = Option.Some(fail());
    match wrapped {{ Option.Some(result) => {{ _ = result; }} Option.None => {{}} }}
    var next = fail();
    _ = next;
    var i = 0;
    while i < 2 {{ next = fail(); _ = next; i = i + 1; }}
    while true {{ next = fail(); break; }}
    _ = next;
    const held = fail();
    while i < 3 {{ i = i + 1; }}
    _ = held;
    var dynamic = [fail()];
    _ = dynamic;
    const index = 0;
    dynamic[index] = fail();
    _ = dynamic;
    const result = fail();
    defer {{ _ = result; }}
    return 42;
}}
"#
    ));
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn matches_tagged_variants_and_nested_options() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
enum Reading { Missing, Value(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    match value {
        Reading.Missing => { return 0; }
        Reading.Value(number) => { return number; }
        Reading.Point { x: a, y: b } => { return a + b; }
    }
}
fn optional(ok: bool) -> Option<Reading> {
    if ok { return Option.Some(new Reading.Point { y: 30, x: 12 }); }
    return Option.None();
}
fn main() -> i32 {
    const nested: Option<Option<Reading>> = Option.Some(optional(true));
    match nested {
        Option.Some(inner) => {
            match inner {
                Option.Some(value) => { return read(value); }
                Option.None => { return 1; }
            }
        }
        Option.None => { return 2; }
    }
}
"#,
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn matches_variant_guards_copies_and_loop_exits() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
enum Choice { Number(i32), Pair { values: [i32; 2], enabled: bool }, Empty }
fn evaluate(choice: Choice) -> i32 {
    const result: i32;
    match choice {
        Choice.Number(n) if n < 0 => { result = -n; }
        Choice.Number(n) => { result = n; }
        Choice.Pair { values: a, enabled: enabled } if enabled => { result = a[0] + a[1]; }
        Choice.Pair { values: _, enabled: _ } => { return 1; }
        Choice.Empty => { result = 0; }
    }
    return result;
}
fn main() -> i32 {
    var choice = new Choice.Pair { values: [12, 30], enabled: true };
    const copy = choice;
    choice = Choice.Empty;
    if evaluate(choice) != 0 || evaluate(Choice.Number(-42)) != 42 { return 1; }
    const optional = Option.Some(copy);
    var total = 0; var i = 0;
    while i < 3 {
        i = i + 1;
        match Choice.Number(i) {
            Choice.Number(n) if n == 1 => { continue; }
            Choice.Number(n) if n == 3 => { break; }
            _ => { total = total + 1; }
        }
    }
    if total != 1 { return 2; }
    match optional {
        Option.Some(value) => { return evaluate(value); }
        _ => { return 3; }
    }
}
"#,
    );
    for profile in ["debug", "shipping"] {
        for checks in ["on", "off"] {
            let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args(["--profile", profile, "--runtime-checks", checks])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            assert_eq!(workspace.run().code(), Some(42));
        }
    }
}

#[test]
fn rejects_invalid_variant_construction_and_matches() {
    let workspace = Workspace::new();
    for (body, diagnostic) in [
        (
            "match Choice.None { Choice.None => { return 0; } }",
            "non-exhaustive",
        ),
        (
            "match Choice.None { _ if true => { return 0; } }",
            "non-exhaustive",
        ),
        (
            "match Choice.Some(1) { Choice.Some(n) if true => { return n; } Choice.None => { return 0; } }",
            "non-exhaustive",
        ),
        (
            "match Choice.None { Other.None => { return 0; } _ => { return 1; } }",
            "expected",
        ),
        (
            "match Choice.None { Choice.Missing => { return 0; } _ => { return 1; } }",
            "unknown enum variant",
        ),
        (
            "match Choice.None { _ => { return 0; } Choice.None => { return 1; } }",
            "unreachable match arm",
        ),
        (
            "match Choice.None { Choice.Some => { return 0; } _ => { return 1; } }",
            "pattern bindings",
        ),
        (
            "match Choice.None { Choice.None(n) => { return n; } _ => { return 1; } }",
            "pattern bindings",
        ),
        (
            "match Choice.None { Choice.Some(a, b) => { return a; } _ => { return 1; } }",
            "pattern bindings",
        ),
        ("const bad = Choice.Some(); return 0;", "number of variant"),
        ("const bad = Choice.None(1); return 0;", "unit variant"),
        ("const bad = Choice.Some(true); return 0;", "expected i32"),
        ("const bad = Choice.Some; return 0;", "requires payload"),
        ("const bad = Choice.Some(1); return bad.0;", "field access"),
        (
            "var bad: Choice; match bad { _ => { return 0; } }",
            "uninitialized",
        ),
        (
            "var result: i32; match Choice.None { Choice.None => { result = 1; } _ => {} } return result;",
            "uninitialized",
        ),
        (
            "match Choice.None { Choice.Some(n) => {} _ => {} } return n;",
            "unknown binding",
        ),
        (
            "match Choice.None { Choice.Some(n) => { n = 2; } _ => {} } return 0;",
            "cannot assign",
        ),
        (
            "const bad: Option<i32> = Option.Some(true); return 0;",
            "expected i32",
        ),
        (
            "const bad: Option<i32> = Option.Unknown(); return 0;",
            "unknown enum variant",
        ),
        ("match 1 { _ => { return 0; } }", "expected an enum"),
    ] {
        let source = workspace.source(&format!(
            "enum Choice {{ None, Some(i32) }} enum Other {{ None }} fn main() -> i32 {{ {body} }}"
        ));
        let build = workspace.build(&source);
        let stderr = String::from_utf8_lossy(&build.stderr);
        assert!(
            !build.status.success() && stderr.contains(diagnostic),
            "{body}: {stderr}"
        );
    }
    for declaration in [
        "enum Bad { X, X }",
        "enum Bad { X(Bad) }",
        "enum Bad {}",
        "enum Bad { X() }",
        "enum Bad { X(void) }",
        "enum Bad {} struct Bad {}",
    ] {
        let source = workspace.source(&format!("{declaration} fn main() -> i32 {{ return 0; }}"));
        assert!(!workspace.build(&source).status.success(), "{declaration}");
    }
}

#[test]
fn preserves_variant_visibility_and_option_shadowing() {
    let workspace = Workspace::new();
    let declaration = "pub enum Answer { Missing, Number(i32), Pair { pub x: i32, pub y: i32 } } pub fn make() -> Answer { return new Answer.Pair { x: 12, y: 30 }; }";
    workspace.write("app/lib/answer.zeo", declaration);
    let source = workspace.write("app/main.zeo", "use lib; fn main() -> i32 { match lib.make() { lib.Answer.Missing => { return 1; } lib.Answer.Number(n) => { return n; } lib.Answer.Pair { x: a, y: b } => { return a + b; } } }");
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    workspace.write("app/lib/answer.zeo", &declaration.replace("pub x", "x"));
    let build = workspace.build(&source);
    assert!(
        !build.status.success() && String::from_utf8_lossy(&build.stderr).contains("not visible")
    );

    let source = workspace.source("enum Option { None, Some(bool) } fn main() -> i32 { const value = Option.Some(true); match value { Option.Some(yes) if yes => { return 42; } _ => { return 1; } } }");
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    for declaration in ["enum i32 { Bad }", "struct bool {}"] {
        let source = workspace.source(&format!("{declaration} fn main() -> i32 {{ return 0; }}"));
        let build = workspace.build(&source);
        assert!(
            !build.status.success()
                && String::from_utf8_lossy(&build.stderr).contains("built-in type")
        );
    }
}

#[test]
fn executes_variant_selection_with_runtime_c_inputs() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
enum Choice { Missing, Number(i32), Pair { x: i32, y: i32 } }
fn choose(n: i32) -> i32 {
    var value: Choice;
    if n < 0 { value = Choice.Missing; }
    else if n == 100 { value = new Choice.Pair { x: 12, y: 30 }; }
    else { value = Choice.Number(n); }
    match value {
        Choice.Missing => { return 5; }
        Choice.Number(v) if v == 42 => { return 42; }
        Choice.Number(v) => { return v + 1; }
        Choice.Pair { x: a, y: b } => { return a + b; }
    }
}
fn main() -> i32 { return 0; }
"#,
    );
    let generated = workspace.0.join("generated.c");
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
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
    let choose = prototype
        .trim_start_matches("int32_t ")
        .trim_end_matches("(int32_t zeo_v0);");
    let driver = workspace.write("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {choose}((int32_t)strtol(argv[1], 0, 10)); }}"));
    for optimized in [false, true] {
        let compile = compile_float_driver(&workspace, &driver, optimized);
        assert!(
            compile.status.success(),
            "{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        for (input, expected) in [("-1", 5), ("42", 42), ("7", 8), ("100", 42)] {
            let output = Command::new(workspace.executable())
                .arg(input)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(expected));
        }
    }
}

#[test]
fn constructs_and_copies_structured_values() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
struct Point { x: i32, y: i32 }
struct Shape { points: [Point; 2], extra: (i7, f32) }
fn copy(value: Shape) -> Shape { return value; }
fn main() -> i32 {
    var p: Point;
    p.x = 10;
    p.y = 20;
    var shape = new Shape { extra: (3, 0.5), points: [p, new Point { y: 9, x: 8 }] };
    const original = copy(shape);
    shape.points[0].x = 100;
    const borrowed = &original;
    if (*borrowed).extra.0 != 3 || original.extra.1 != 0.5 { return 1; }
    return original.points[0].x + original.points[0].y + original.points[1].x + 4;
}
"#,
    );
    let output = workspace.build(&source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn tracks_structured_initialization_across_control_flow() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
struct Pair { x: i32, y: i32 }
struct Empty {}
fn choose(ok: bool) -> Pair {
    const p: Pair;
    if ok { p.x = 10; } else { p.x = 11; }
    p.y = 20;
    return p;
}
fn main() -> i32 {
    var matrix: [[i32; 2]; 2];
    matrix[0][0] = 1; matrix[0][1] = 2;
    matrix[1] = [3, 4];
    var p = choose(true);
    { const r = &p; if (*r).x != 10 { return 1; } }
    p.x = 11;
    const empty: [Empty; 0] = [];
    const copied = empty;
    const repeated: [i7; 3] = [2; 3];
    const tuple: ((i32,), bool) = ((6,), true);
    return p.y + p.x + matrix[1][1] + std.num.assert_exact(i32, repeated[2]) + tuple.0.0 - 1;
}
"#,
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn rejects_invalid_structured_construction_and_initialization() {
    let cases = [
        ("return 0; const invalid: i32 = true;", "expected i32"),
        (
            "while flag() { break; const invalid: i32 = true; } return 0;",
            "expected i32",
        ),
        (
            "while flag() { continue; const invalid: i32 = true; } return 0;",
            "expected i32",
        ),
        (
            "if flag() { return 0; } else { return 1; } const invalid: i32 = true;",
            "expected i32",
        ),
        ("var p: Pair; p.x = 1; return p.y;", "uninitialized"),
        (
            "var p: Pair; p.x = 1; const copy = p; return 0;",
            "uninitialized",
        ),
        (
            "var p: Pair; p.x = 1; const r = &p; return 0;",
            "uninitialized",
        ),
        (
            "var p: Pair; if flag() { p.x = 1; } p.y = 2; return p.x;",
            "uninitialized",
        ),
        (
            "var p: Pair; while flag() { p.x = 1; break; } return p.x;",
            "uninitialized",
        ),
        ("var p: Pair; p.x = p.y; return 0;", "uninitialized"),
        (
            "var a: [i32; 2]; a[0] = 1; const i: usize = 0; return a[i];",
            "uninitialized",
        ),
        (
            "var a: [i32; 2]; const i: usize = 0; a[i] = 1; return a[0];",
            "uninitialized",
        ),
        ("const p = new Pair { x: 1 }; return 0;", "every field"),
        (
            "const p = new Pair { x: 1, x: 2 }; return 0;",
            "duplicate field",
        ),
        (
            "const p = new Pair { x: 1, z: 2 }; return 0;",
            "unknown field",
        ),
        (
            "const p = new Pair { x: 1, y: true }; return 0;",
            "expected i32",
        ),
        (
            "const p: Pair; p.x = 1; p.x = 2; return 0;",
            "cannot assign",
        ),
        (
            "const p: Pair; if flag() { p.x = 1; } p.x = 2; return 0;",
            "cannot assign",
        ),
        (
            "const p: Pair; while flag() { p.x = 1; } return 0;",
            "cannot assign",
        ),
        (
            "var p = new Pair { x: 1, y: 2 }; const r = &p; p.x = 2; return (*r).x;",
            "live borrow",
        ),
        ("const t = (1, 2); return t.2;", "out of bounds"),
        ("const a = [1, 2]; return a[2];", "out of bounds"),
        (
            "const a = [1, 2]; return a[true];",
            "index must be an integer",
        ),
        ("var p; return 0;", "explicit type"),
        ("const a = [1, true]; return 0;", "expected i32"),
        ("const a: [i32; 3] = [1, 2]; return 0;", "expected"),
        (
            "const p: Pair = new Other { x: 1, y: 2 }; return 0;",
            "expected",
        ),
    ];
    let workspace = Workspace::new();
    for (body, message) in cases {
        let source = workspace.source(&format!("struct Pair {{ x: i32, y: i32 }} struct Other {{ x: i32, y: i32 }} fn flag() -> bool {{ return true; }} fn main() -> i32 {{ {body} }}"));
        let build = workspace.build(&source);
        let stderr = String::from_utf8_lossy(&build.stderr);
        assert!(
            !build.status.success() && stderr.contains(message),
            "{body}: {stderr}"
        );
    }
    for declaration in [
        "struct Bad { x: Bad }",
        "struct Bad { x: [Bad; 1] }",
        "struct Bad { x: void }",
        "struct Bad { x: i32, x: i32 }",
        "struct Bad {} struct Bad {}",
    ] {
        let source = workspace.source(&format!("{declaration} fn main() -> i32 {{ return 0; }}"));
        assert!(!workspace.build(&source).status.success(), "{declaration}");
    }
}

#[test]
fn enforces_structured_visibility_across_modules() {
    let workspace = Workspace::new();
    workspace.write("app/lib/point.zeo", "pub struct Point { pub x: i32, pub y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }");
    let source = workspace.write("app/main.zeo", "use lib; fn main() -> i32 { const p = new lib.Point { x: 12, y: 30 }; return lib.sum(p); }");
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    workspace.write(
        "app/lib/point.zeo",
        "pub struct Point { pub x: i32, y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }",
    );
    let build = workspace.build(&source);
    assert!(
        !build.status.success() && String::from_utf8_lossy(&build.stderr).contains("not visible")
    );
    workspace.write(
        "app/lib/point.zeo",
        "struct Point { pub x: i32, pub y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }",
    );
    let build = workspace.build(&source);
    assert!(
        !build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
}

#[test]
fn guards_structured_indices_and_can_omit_dynamic_checks() {
    let workspace = Workspace::new();
    for (ty, index) in [
        ("i32", "-1"),
        ("u128", "18446744073709551616"),
        ("usize", "2"),
    ] {
        let source = workspace.source(&format!("fn at(index: {ty}) -> i32 {{ const a = [40, 42]; return a[index]; }} fn main() -> i32 {{ return at({index}); }}"));
        let build = workspace.build(&source);
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(workspace.executable()).output().unwrap();
        assert_eq!(run.status.code(), Some(101));
        assert!(String::from_utf8_lossy(&run.stderr).contains("array index out of bounds"));
    }
    let source = workspace.source("fn at(index: usize) -> i32 { var a = [40, 1]; a[index] = 42; return a[index]; } fn main() -> i32 { return at(1); }");
    for profile in ["debug", "shipping"] {
        for checks in ["on", "off"] {
            let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args(["--profile", profile, "--runtime-checks", checks])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            assert_eq!(workspace.run().code(), Some(42));
        }
    }
}
#[test]
fn renders_structured_source_diagnostics_and_validated_repairs() {
    let workspace = Workspace::new();
    let text = "/* café */\r\nfn main() -> i32 {\r\n\treturn true;\r\n}\r\nfn other() -> i32 { return missing; }\r\n";
    let source = workspace.source(text);
    let diagnose = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--diagnostic-format=json")
            .env("CC", "")
            .output()
            .unwrap()
    };
    let output = diagnose();
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 2, "{report}");
    assert_eq!(errors[0]["code"], "E0301");
    let primary = &errors[0]["primary"];
    assert_eq!(primary["byte_start"], text.find("true").unwrap());
    assert_eq!(primary["byte_end"], text.find("true").unwrap() + 4);
    assert_eq!(primary["line"], 3);
    assert_eq!(primary["column"], 9);
    assert_eq!(
        errors[0]["related"][0]["byte_start"],
        text.find("i32").unwrap()
    );
    assert_eq!(errors[1]["code"], "E0201");
    assert_eq!(diagnose().stderr, output.stderr);
    let terminal = workspace.build(&source);
    let terminal = String::from_utf8_lossy(&terminal.stderr);
    assert!(
        terminal.contains("return true;") && terminal.contains("^^^^"),
        "{terminal}"
    );
    assert!(terminal.contains("return type declared here"), "{terminal}");
    let broken = "fn main() -> i32 { return 42 }";
    workspace.source(broken);
    let output = diagnose();
    let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let suggestion = &report["diagnostics"][0]["suggestions"][0];
    assert_eq!(suggestion["applicability"], "machine-applicable");
    let mut repaired = broken.to_owned();
    repaired.replace_range(
        suggestion["byte_start"].as_u64().unwrap() as usize
            ..suggestion["byte_end"].as_u64().unwrap() as usize,
        suggestion["replacement"].as_str().unwrap(),
    );
    workspace.source(&repaired);
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn validates_structured_layout_and_indices_in_independent_c() {
    let workspace = Workspace::new();
    let source = workspace.source("struct Value { flag: bool, small: u7, wide: i128 } fn sample() -> Value { return new Value { flag: true, small: 42, wide: -170141183460469231731687303715884105728 }; } fn at(index: u128) -> i32 { const a = [40, 42]; return a[index]; } fn main() -> i32 { return 0; }");
    let generated = workspace.0.join("generated.c");
    for checks in ["on", "off"] {
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        assert_eq!(code.contains("zeo_bounds_failure"), checks == "on");
        let prototype = code
            .lines()
            .find(|line| line.starts_with("zeo_type_") && line.ends_with("(void);"))
            .unwrap();
        let (ty, sample) = prototype
            .trim_end_matches("(void);")
            .split_once(' ')
            .unwrap();
        let at = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(zeo_wide zeo_v0);"))
            .unwrap();
        let at = at
            .trim_start_matches("int32_t ")
            .trim_end_matches("(zeo_wide zeo_v0);");
        let driver = workspace.write("driver.c", &format!(r#"
        #define main zeo_generated_main
        #include "generated.c"
        #undef main
        #include <stddef.h>
        _Static_assert(offsetof({ty}, f2) % _Alignof(zeo_wide) == 0, "wide field alignment");
        _Static_assert(sizeof({ty}) % _Alignof({ty}) == 0, "array element alignment");
        int main(int argc, char **argv) {{
            if (argc != 3) return 1;
            {ty} values[2]; values[0] = {sample}(); values[1] = values[0];
            values[0].f1 = 0;
            if (!values[1].f0 || values[1].f1 != 42 || values[1].f2.lo != 0 || values[1].f2.hi != UINT64_C(9223372036854775808)) return 2;
            zeo_wide index = {{ strtoull(argv[1], 0, 10), strtoull(argv[2], 0, 10) }};
            return {at}(index);
        }}
        "#));
        for optimized in [false, true] {
            let compile = compile_float_driver(&workspace, &driver, optimized);
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            let run = Command::new(workspace.executable())
                .args(["1", "0"])
                .output()
                .unwrap();
            assert_eq!(run.status.code(), Some(42));
            if checks == "on" {
                for index in [["2", "0"], ["1", "1"]] {
                    let run = Command::new(workspace.executable())
                        .args(index)
                        .output()
                        .unwrap();
                    assert_eq!(run.status.code(), Some(101));
                }
            }
        }
    }
}

#[test]
fn diagnostic_ranges_cover_eof_multiline_and_unicode() {
    let workspace = Workspace::new();
    for (text, start, end) in [
        ("fn main() -> i32 { return 42;", 29, 29),
        ("/* café\r\nunfinished", 0, "/* café\r\nunfinished".len()),
        ("fn main() -> i32 { return é; }", 26, 28),
    ] {
        let source = workspace.source(text);
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(!output.status.success());
        let primary = &report["diagnostics"][0]["primary"];
        assert_eq!(primary["byte_start"], start, "{report}");
        assert_eq!(primary["byte_end"], end, "{report}");
        if text.starts_with("/*") {
            assert_eq!(primary["end_line"], 2);
            assert_eq!(primary["snippet"].as_array().unwrap().len(), 2);
        }
    }
}

#[test]
fn recovers_at_function_boundaries_without_type_cascades() {
    let workspace = Workspace::new();
    let diagnose = |text: &str| {
        let source = workspace.source(text);
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--diagnostic-format=json", "--explain"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        serde_json::from_slice::<serde_json::Value>(&result.stderr).unwrap()
    };
    let syntax = diagnose("fn first() -> i32 { return true } fn main() -> i32 { return missing }");
    assert_eq!(syntax["diagnostics"].as_array().unwrap().len(), 2);
    assert!(
        syntax["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["code"] == "E0001")
    );
    let independent = diagnose(
        "fn main() -> i32 { const bad = missing; return bad; } fn second() -> i32 { return true; }",
    );
    assert_eq!(
        independent["diagnostics"].as_array().unwrap().len(),
        2,
        "{independent}"
    );
    assert_eq!(independent["diagnostics"][0]["code"], "E0201");
    assert_eq!(independent["diagnostics"][1]["code"], "E0301");
    let duplicates =
        diagnose("fn main() -> i32 { return 42; } fn main() -> i32 { return missing; }");
    assert_eq!(duplicates["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(duplicates["diagnostics"][0]["related"][0]["byte_start"], 3);
    let mut many = String::from("fn main() -> i32 { return 42; }");
    for index in 0..30 {
        many.push_str(&format!("fn f{index}() -> i32 {{ return missing; }}"));
    }
    let bounded = diagnose(&many);
    assert_eq!(bounded["diagnostics"].as_array().unwrap().len(), 20);
    assert!(
        bounded["diagnostics"][19]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("Stopped after 20"))
    );
    workspace.write("app/a.zeo", "fn broken() -> i32 { return 42 }");
    workspace.write(
        "app/b.zeo",
        "use math as m; use math as m; fn main() -> i32 { return 42; }",
    );
    let mixed = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(workspace.0.join("app"))
        .arg("-o")
        .arg(workspace.executable())
        .arg("--diagnostic-format=json")
        .output()
        .unwrap();
    let mixed: serde_json::Value = serde_json::from_slice(&mixed.stderr).unwrap();
    assert_eq!(mixed["diagnostics"].as_array().unwrap().len(), 2, "{mixed}");
    assert_eq!(mixed["diagnostics"][0]["code"], "E0001");
    assert_eq!(mixed["diagnostics"][1]["code"], "E0202");
}

#[test]
fn diagnoses_cross_file_types_and_tentative_name_repairs() {
    let workspace = Workspace::new();
    let main = "use math; fn main() -> i32 { return math.take(true); }";
    let library = "/* café */\r\npub fn take(value: i32) -> i32 { return value; }";
    workspace.write("app/main.zeo", main);
    let library_path = workspace.write("app/math/math.zeo", library);
    let diagnose = || {
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        assert!(!result.status.success());
        serde_json::from_slice::<serde_json::Value>(&result.stderr).unwrap()
    };
    let report = diagnose();
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(
        diagnostic["primary"]["byte_start"],
        main.find("true").unwrap()
    );
    assert_eq!(
        Path::new(diagnostic["related"][0]["path"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        library_path.canonicalize().unwrap()
    );
    assert_eq!(
        diagnostic["related"][0]["byte_start"],
        library.find("i32").unwrap()
    );
    let typo = "use math; fn main() -> i32 { return math . /* π */ tak(42); }";
    workspace.write("app/main.zeo", typo);
    let report = diagnose();
    let diagnostic = &report["diagnostics"][0];
    let suggestion = &diagnostic["suggestions"][0];
    assert_eq!(suggestion["applicability"], "maybe-incorrect");
    assert_eq!(suggestion["replacement"], "math.take");
    assert_eq!(suggestion["byte_start"], typo.find("math .").unwrap());
    assert_eq!(suggestion["byte_end"], typo.find("tak(42)").unwrap() + 3);
    let hidden = "use math; fn main() -> i32 { return math . /* π */ take(42); }";
    workspace.write("app/main.zeo", hidden);
    workspace.write("app/math/math.zeo", &library.replace("pub fn", "fn"));
    let visibility = diagnose();
    assert_eq!(visibility["diagnostics"][0]["code"], "E0203");
    assert_eq!(
        visibility["diagnostics"][0]["primary"]["byte_start"],
        hidden.find("math .").unwrap()
    );
    assert_eq!(
        visibility["diagnostics"][0]["primary"]["byte_end"],
        hidden.find("take(42)").unwrap() + 4
    );
    workspace.write("app/math/math.zeo", library);
    workspace.write("app/main.zeo", &main.replace("true", "42"));
    let result = workspace.build(&workspace.0.join("app"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    // Successful cache entries must not supply stale diagnostic snippets later.
    workspace.write("app/main.zeo", &format!("// changed\r\n{main}"));
    let changed = diagnose();
    assert_eq!(changed["diagnostics"][0]["primary"]["line"], 2);
    assert_eq!(
        changed["diagnostics"][0]["primary"]["byte_start"],
        main.find("true").unwrap() + 12
    );
}

#[test]
fn resolves_locked_package_namespaces_without_root_sources() {
    let workspace = Workspace::new();
    let manifest = workspace.write(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = '../dep'\n[dependencies.remote]\nregistry = 'team'\npackage = 'codec'\nversion = '1.0.0'\n",
    );
    let app = workspace.write(
        "app/src/main.zeo",
        "use dep; use remote as external; fn read(value: dep.tools.math.Value) -> i32 { return value.number; } fn main() -> i32 { return read(dep.tools.math.make()) + dep.tools.math.ready(dep.tools.math.State.Ready) + external.tools.offset.get(); } test \"namespace assertion\" { try dep.testing.expect(true); }",
    );
    workspace.write(
        "dep/package.toml",
        "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write(
        "dep/src/tools/math/math.zeo",
        "pub struct Value { pub number: i32 } pub enum State { Ready } pub fn ready(value: State) -> i32 { match value { State.Ready => { return 1; } } } pub fn make() -> Value { return new Value { number: 42 }; } private fn hidden() -> i32 { return 7; }",
    );
    workspace.write(
        "dep/src/testing/testing.zeo",
        "pub fn expect(condition: bool) -> Result<void, i32> { if !condition { return Result.Err(1); } return Result.Ok; }",
    );
    workspace.write("dep/src/tools/missing/readme.txt", "empty module");
    workspace.write(
        "packages/team/codec/1.0.0/package.toml",
        "manifest-version = 1\n[package]\nname = 'codec'\nversion = '1.0.0'\nsource-root = 'src'\n",
    );
    workspace.write(
        "packages/team/codec/1.0.0/src/tools/offset/offset.zeo",
        "pub fn get() -> i32 { return 0; }",
    );
    let package_cache = workspace.0.join("packages");
    let run = |command: &str| {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg(command)
            .arg(&manifest)
            .arg("--locked")
            .arg("--package-cache")
            .arg(&package_cache)
            .output()
            .unwrap()
    };
    let lock = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("lock")
        .arg(&manifest)
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let check = run("check");
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(workspace.executable())
        .args(["--target", "app", "--locked"])
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(43));
    let test = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("test")
        .arg(&manifest)
        .args(["--filter", "namespace assertion", "--locked"])
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        test.status.success(),
        "{}",
        String::from_utf8_lossy(&test.stderr)
    );
    for (call, expected) in [
        ("dep.tools.math.hidden()", "not visible"),
        (
            "dep.tools.missing.make()",
            "module 'dep.tools.missing' has no .zeo files",
        ),
        ("dep.tools.math.absent()", "unknown function"),
    ] {
        support::write(
            &app,
            format!("use dep; fn main() -> i32 {{ return {call}; }}"),
        )
        .unwrap();
        let check = run("check");
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && stderr.contains(expected),
            "{call}: {stderr}"
        );
        assert!(stderr.contains("main.zeo"), "{stderr}");
    }
}

#[test]
fn resolves_explicit_self_package_namespace() {
    let workspace = Workspace::new();
    let manifest = workspace.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'zeo-core'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'core'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write(
        "src/app/main.zeo",
        "use core; fn main() -> i32 { const data = b\"X\"; if core.mem.len(data) == 1 { return core.testing.answer(); } return 0; }",
    );
    workspace.write(
        "src/testing/testing.zeo",
        "pub fn answer() -> i32 { return 42; }",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(workspace.executable())
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn source_files_can_import_qualified_std_intrinsics() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "use std; fn main() -> i32 { const data = b\"X\"; if std.mem.len(data) == 1 { return 42; } return 0; }",
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn qualified_intrinsics_ignore_local_namespace_names() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "use std; fn main() -> i32 { const text = \"abc\"; const view = std.text.bytes(text); if std.mem.len(view) == 3 { return 42; } return 1; }",
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn intrinsic_namespaces_require_an_explicit_import() {
    let workspace = Workspace::new();
    let source = workspace.0.join("input.zeo");
    std::fs::write(
        &source,
        "fn main() -> i32 { const data = b\"X\"; if mem.len(data) == 1 { return 42; } return 0; }",
    )
    .unwrap();
    let build = workspace.build(&source);
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("unqualified intrinsic namespace 'mem'"),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    std::fs::write(
        &source,
        "use std; fn main() -> i32 { const rounded = std.num.round(i32, 2.5, num.nearest_even); return 0; }",
    )
    .unwrap();
    let build = workspace.build(&source);
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("unqualified intrinsic namespace 'num'"),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let source = workspace.source(
        "use std.mem as memory; fn main() -> i32 { const data = b\"X\"; if memory.len(data) == 1 { return 42; } return 0; }",
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn rejects_every_unqualified_intrinsic_namespace() {
    let workspace = Workspace::new();
    let source = workspace.0.join("input.zeo");
    for namespace in [
        "mem",
        "num",
        "arena",
        "region",
        "storage",
        "text",
        "atomic",
        "cell",
        "cpu",
        "thread",
        "cancel",
        "task",
        "view",
        "ffi",
        "ownership",
        "closure",
        "comptime",
        "test",
    ] {
        std::fs::write(
            &source,
            format!("fn main() -> i32 {{ {namespace}.invalid(); return 0; }}"),
        )
        .unwrap();
        let build = workspace.build(&source);
        let error = String::from_utf8_lossy(&build.stderr);
        assert!(!build.status.success(), "{namespace}: {error}");
        assert!(
            error.contains(&format!("unqualified intrinsic namespace '{namespace}'")),
            "{namespace}: {error}"
        );
    }
}

#[test]
fn package_aliases_named_std_do_not_claim_intrinsics() {
    let workspace = Workspace::new();
    let manifest = workspace.write(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\nstd = { path = '../fake' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write(
        "fake/package.toml",
        "manifest-version = 1\n[package]\nname = 'fake-std'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write(
        "fake/src/mem/mem.zeo",
        "pub fn len(value: i32) -> i32 { return value + 1; }",
    );
    workspace.write(
        "app/src/app/main.zeo",
        "use std; fn main() -> i32 { return std.mem.len(41); }",
    );
    let lock = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let build = workspace.build(&manifest);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn builds_locked_versions_and_editable_dependencies() {
    let workspace = Workspace::new();
    let root = workspace.write("app/package.toml", "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\nold = { registry = 'team', package = 'codec', version = '1.0.0' }\nlatest = { registry = 'team', package = 'codec', version = '2.0.0' }\nlocal = { path = '../local' }\n");
    workspace.write("app/src/main.zeo", "use old; use latest; use local; fn main() -> i32 { if old.value() == 1 && latest.value() == 2 { return local.answer(); } return 0; }");
    workspace.write(
        "local/package.toml",
        "manifest-version = 1\n[package]\nname = 'local'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write(
        "local/src/local.zeo",
        "pub fn answer() -> i32 { return 42; }",
    );
    for (version, value) in [("1.0.0", 1), ("2.0.0", 2)] {
        workspace.write(&format!("packages/team/codec/{version}/package.toml"), &format!("manifest-version = 1\n[package]\nname = 'codec'\nversion = '{version}'\nsource-root = 'src'\n"));
        workspace.write(
            &format!("packages/team/codec/{version}/src/codec.zeo"),
            &format!("pub fn value() -> i32 {{ return {value}; }}"),
        );
    }
    let package_cache = workspace.0.join("packages");
    workspace.write(
        "packages/team/codec/1.0.0/src/assets.zeo/metadata.txt",
        "data",
    );
    let lock = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("lock")
        .arg(&root)
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let lock_path = workspace.0.join("app/package.lock");
    let locked = std::fs::read(&lock_path).unwrap();
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&root)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--package-cache")
            .arg(&package_cache)
            .args(["--locked", "--explain"])
            .output()
            .unwrap()
    };
    let first = build();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    workspace.write(
        "local/src/local.zeo",
        "pub fn answer() -> i32 { return 43; }",
    );
    let edited = build();
    assert!(
        edited.status.success(),
        "{}",
        String::from_utf8_lossy(&edited.stderr)
    );
    let reasons = String::from_utf8_lossy(&edited.stderr);
    if !reasons.contains("reuse disabled") {
        assert!(
            reasons
                .lines()
                .any(|line| line.contains("object ") && line.contains("/main.zeo: reused")),
            "{reasons}"
        );
    }
    assert_eq!(workspace.run().code(), Some(43));
    assert_eq!(std::fs::read(&lock_path).unwrap(), locked);
    workspace.write(
        "packages/team/codec/2.0.0/src/codec.zeo",
        "pub fn value() -> i32 { return 99; }",
    );
    let tampered = build();
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("integrity"));
    assert_eq!(std::fs::read(&lock_path).unwrap(), locked);
    std::fs::remove_file(workspace.0.join("packages/team/codec/1.0.0/package.toml")).unwrap();
    let missing = build();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing locked package"));
}

#[test]
fn rejects_package_cycles_and_stale_alias_resolution() {
    let workspace = Workspace::new();
    let base = "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n";
    let manifest = workspace.write(
        "app/package.toml",
        &format!("{base}[dependencies]\nsupport = {{ path = '../support' }}\n"),
    );
    workspace.write(
        "app/src/main.zeo",
        "use support; fn main() -> i32 { return support.answer(); }",
    );
    let support = "manifest-version = 1\n[package]\nname = 'support'\nversion = '0.1.0'\nsource-root = 'src'\n";
    workspace.write(
        "support/package.toml",
        &format!("{support}[dependencies]\napp = {{ path = '../app' }}\n"),
    );
    workspace.write(
        "support/src/support.zeo",
        "use app; pub fn answer() -> i32 { return 42; }",
    );
    let lock = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("lock")
            .arg(&manifest)
            .output()
            .unwrap()
    };
    let cycle = lock();
    assert!(!cycle.status.success());
    assert!(
        String::from_utf8_lossy(&cycle.stderr).contains("cross-package dependency/import cycle")
    );
    assert!(!workspace.0.join("app/package.lock").exists());
    workspace.write("support/package.toml", support);
    workspace.write(
        "support/src/support.zeo",
        "pub fn answer() -> i32 { return 42; }",
    );
    let result = lock();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let original = std::fs::read(workspace.0.join("app/package.lock")).unwrap();
    workspace.write(
        "app/package.toml",
        &format!("{base}[dependencies]\nrenamed = {{ path = '../support' }}\n"),
    );
    let stale = workspace.build(&manifest);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("differs from the lockfile"));
    assert_eq!(
        std::fs::read(workspace.0.join("app/package.lock")).unwrap(),
        original
    );
    std::fs::remove_file(workspace.0.join("app/package.lock")).unwrap();
    let missing = workspace.build(&manifest);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing lockfile"));
}

#[test]
fn builds_manifest_profiles_and_preserves_safety() {
    let workspace = Workspace::new();
    let manifest = workspace.write("package.toml", "manifest-version = 1\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n");
    workspace.write(
        "src/app/main.zeo",
        "use math; fn main() -> i32 { return math.answer(); }",
    );
    workspace.write("src/math/math.zeo", "pub fn answer() -> i32 { return 42; }");
    for profile in ["debug", "iteration", "shipping"] {
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--target", "app", "--profile", profile, "--explain"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let reason = String::from_utf8_lossy(&result.stderr);
        assert!(reason.contains(&format!("profile: {profile}")), "{reason}");
        if profile != "debug" {
            assert!(reason.contains("profile changed"), "{reason}");
        }
        assert_eq!(workspace.run().code(), Some(42));
    }
    workspace.write(
        "src/math/math.zeo",
        "pub fn answer() -> i32 { return true; }",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--target", "app", "--profile", profile])
            .env("PATH", "")
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        assert!(
            diagnostic.contains("math.zeo:1:") && diagnostic.contains("expected i32, found bool"),
            "{diagnostic}"
        );
    }
    workspace.write("package.toml", "manifest-version = 99\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n");
    let invalid = workspace.build(&manifest);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("unsupported manifest-version"));
}

#[test]
fn rejects_unsupported_or_conflicting_build_configuration() {
    let workspace = Workspace::new();
    let base = "manifest-version = 1\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n";
    for (extra, expected) in [
        ("[profiles.iteration]\nlto = 'auto'\n", "lto must be 'off'"),
        (
            "[profiles.iteration]\ncross-unit-inlining = 'allowed'\n",
            "requires cross-unit-inlining",
        ),
        ("[profiles.debug]\nsafety = false\n", "unknown field"),
        ("[profiles.turbo]\n", "unknown profile"),
        ("[targets.app]\nkind = 'executable'\n", "duplicate key"),
    ] {
        let manifest = workspace.write("package.toml", &format!("{base}{extra}"));
        let output = workspace.build(&manifest);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(error.contains(expected), "{error}");
        assert!(error.contains("package.toml"), "{error}");
    }
}

fn configured_compiler() -> std::ffi::OsString {
    std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into())
}

#[test]
fn executes_native_integer_operations() {
    let workspace = Workspace::new();
    let mut source = String::new();
    let mut calls = Vec::new();
    for ty in ["i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"] {
        source.push_str(&format!(
            "fn check_{ty}(a: {ty}, b: {ty}) -> bool {{
            return a + b == 9 && a - b == 5 && a * b == 14 && a / b == 3 && a % b == 1
                && (a << b) == 28 && (a >> b) == 1 && (a & b) == 2 && (a | b) == 7
                && (a ^ b) == 5 && ~~a == a && 1 + 2 * 3 == a;
        }}\n"
        ));
        calls.push(format!("check_{ty}(7, 2)"));
    }
    source.push_str("fn main() -> i32 {\n");
    for call in calls {
        source.push_str(&format!("if !({call}) {{ return 1; }}\n"));
    }
    source.push_str("return 42; }");
    let source = workspace.source(&source);
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn executes_explicit_integer_alternatives_across_profiles() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn edges(a: i64, b: u64, minimum: i64) -> bool {
        const overflow = std.num.checked_add(a, 1);
        const valid = std.num.checked_sub(a, 1);
        return !std.num.is_ok(overflow) && std.num.value_or(overflow, 42) == 42
            && std.num.is_ok(valid) && std.num.value_or(valid, 0) == 9223372036854775806
            && std.num.wrapping_add(a, 1) == minimum
            && std.num.saturating_add(a, 1) == a
            && std.num.wrapping_add(b, 1) == 0 && std.num.saturating_add(b, 1) == b
            && std.num.wrapping_sub(b, b) == 0 && std.num.saturating_sub(0, 1) == -1
            && std.num.wrapping_mul(a, 2) == -2 && std.num.saturating_mul(a, 2) == a
            && std.num.wrapping_neg(minimum) == minimum && std.num.saturating_neg(minimum) == a
            && std.num.wrapping_div(minimum, -1) == minimum && std.num.saturating_div(minimum, -1) == a
            && std.num.is_ok(std.num.checked_rem(minimum, -1))
            && minimum % -1 == 0 && minimum >> 63 == -1
            && std.num.wrapping_shl(b, 1) == 18446744073709551614
            && std.num.saturating_shl(a, 1) == a;
    }
    fn signed(a: i8, count: u64) -> bool {
        return a < 0 && 0 > a && a <= 0 && 0 >= a && a != 0
            && a << 1 == -128 && a >> count == -1 && -a == 64 && ~a == 63
            && -7 / 2 == -3 && -7 % 2 == -1 && -3 >> 1 == -2
            && !std.num.is_ok(std.num.checked_shl(a, -1))
            && !std.num.is_ok(std.num.checked_shr(a, 8))
            && !std.num.is_ok(std.num.checked_div(a, 0))
            && std.num.saturating_sub(a, 100) == -128
            && std.num.saturating_mul(a, 3) == -128;
    }
    fn unsigned(a: u64) -> bool {
        return a / 3 == 6148914691236517205 && a >> 63 == 1
            && ~a == 0 && std.num.wrapping_mul(a, a) == 1;
    }
    fn main() -> i32 { if edges(9223372036854775807, 18446744073709551615, -9223372036854775808)
        && signed(-64, 7) && unsigned(18446744073709551615) { return 42; } return 1; }",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run().code(), Some(42), "{profile}");
    }
}

#[test]
fn checks_long_logical_chains_without_exhausting_the_compiler_stack() {
    let workspace = Workspace::new();
    for operator in ["&&", "||"] {
        let condition = vec!["true"; 100].join(&format!(" {operator} "));
        let source = workspace.source(&format!(
            "fn main() -> i32 {{ if {condition} {{ return 42; }} return 1; }}"
        ));
        let check = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("check")
            .arg(source)
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "{operator}: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn guards_invalid_integer_operations_in_every_profile() {
    let workspace = Workspace::new();
    for (ty, expression, a, b, reason) in [
        (
            "i64",
            "a + b",
            "9223372036854775807",
            "1",
            "integer overflow",
        ),
        (
            "u64",
            "a + b",
            "18446744073709551615",
            "1",
            "integer overflow",
        ),
        ("u8", "a - b", "0", "1", "integer overflow"),
        ("i8", "a * b", "-128", "-1", "integer overflow"),
        (
            "i64",
            "a / b",
            "-9223372036854775808",
            "-1",
            "integer overflow",
        ),
        ("i32", "a / b", "7", "0", "division by zero"),
        ("u64", "a % b", "7", "0", "division by zero"),
        ("i64", "-a", "-9223372036854775808", "0", "integer overflow"),
        ("i8", "a << b", "-65", "1", "integer overflow"),
        ("u8", "a << b", "128", "1", "integer overflow"),
        ("i8", "a >> b", "-8", "-1", "invalid shift count"),
        ("u64", "a << b", "0", "64", "invalid shift count"),
        (
            "u8",
            "std.num.wrapping_shl(a, b)",
            "1",
            "8",
            "invalid shift count",
        ),
        (
            "i32",
            "std.num.saturating_div(a, b)",
            "1",
            "0",
            "division by zero",
        ),
    ] {
        let source = workspace.source(&format!("fn edge(a: {ty}, b: {ty}) -> {ty} {{ return {expression}; }} fn main() -> i32 {{ edge({a}, {b}); return 42; }}"));
        for profile in ["debug", "iteration", "shipping"] {
            let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args(["--profile", profile])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{ty} {expression} {profile}: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            let run = Command::new(workspace.executable()).output().unwrap();
            assert_eq!(run.status.code(), Some(101), "{ty} {expression} {profile}");
            assert!(
                String::from_utf8_lossy(&run.stderr).contains(reason),
                "{run:?}"
            );
        }
    }
}

#[test]
fn infers_integer_values_independently_of_shift_counts() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn main() -> i32 {
        const count: u64 = 1;
        const x: u8 = 1 + (1 << count);
        const y: u8 = 1 + std.num.wrapping_shl(1, count);
        var result = std.num.checked_add(x, 1);
        result = std.num.checked_add(1, 1);
        const z: u8 = std.num.value_or(std.num.checked_add(1, 1), 0);
        if x == 3 && y == 3 && z == 2 && std.num.value_or(result, 0) == 2 { return 42; } return 1;
    }",
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn executes_emitted_integer_code_with_runtime_inputs() {
    let workspace = Workspace::new();
    let generated = workspace.0.join("generated.c");
    for checks in ["on", "off"] {
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .args(["emit-c", "tests/fixtures/native_integer_edges.zeo", "-o"])
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        // At the emit-c boundary, discover the emitted function's C name from its
        // public declaration rather than depending on the symbol hash algorithm.
        let code = std::fs::read_to_string(&generated).unwrap();
        let function = code
            .lines()
            .find_map(|line| line.strip_prefix("int64_t "))
            .and_then(|line| line.split('(').next())
            .unwrap();
        let driver = workspace.write(
            "driver.c",
            &format!(
                r#"
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {{
            if (argc != 4) return 2;
            int32_t operation = (int32_t)strtol(argv[1], NULL, 10);
            int64_t a = strtoll(argv[2], NULL, 10);
            int64_t b = strtoll(argv[3], NULL, 10);
            printf("%" PRId64 "\n", {function}(operation, a, b));
            return 0;
        }}
    "#
            ),
        );
        let compiler = configured_compiler();
        let msvc = Path::new(&compiler)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        for optimized in [false, true] {
            let mut command = Command::new(&compiler);
            if matches!(msvc.as_str(), "cl" | "clang-cl") {
                command
                    .args([
                        "/nologo",
                        "/std:c11",
                        "/TC",
                        if optimized { "/O2" } else { "/Od" },
                    ])
                    .arg(format!("/Fo{}", workspace.0.join("driver.obj").display()))
                    .arg(format!("/Fe{}", workspace.executable().display()));
            } else {
                command
                    .args([
                        "-std=c11",
                        "-pedantic-errors",
                        if optimized { "-O3" } else { "-O0" },
                    ])
                    .arg("-o")
                    .arg(workspace.executable());
            }
            let build = command.arg(&driver).output().unwrap();
            assert!(build.status.success(), "{build:?}");
            for (arguments, expected) in [
                (["0", "40", "2"], Some("42")),
                (["0", "9223372036854775807", "1"], None),
                (["1", "-7", "2"], Some("-3")),
                (["1", "-9223372036854775808", "-1"], None),
                (["1", "7", "0"], None),
                (["2", "-9223372036854775808", "-1"], Some("0")),
                (["3", "-1", "63"], Some("-9223372036854775808")),
                (["3", "1", "63"], None),
                (["4", "-3", "1"], Some("-2")),
                (["4", "1", "64"], None),
                (["4", "1", "-1"], None),
                (
                    ["5", "9223372036854775807", "1"],
                    Some("-9223372036854775808"),
                ),
                (
                    ["6", "-9223372036854775808", "2"],
                    Some("-9223372036854775808"),
                ),
                (["7", "9223372036854775807", "1"], Some("42")),
            ] {
                if checks == "off" && expected.is_none() {
                    continue;
                }
                let output = Command::new(workspace.executable())
                    .args(arguments)
                    .output()
                    .unwrap();
                if let Some(expected) = expected {
                    assert!(output.status.success(), "{arguments:?}: {output:?}");
                    assert_eq!(
                        String::from_utf8_lossy(&output.stdout).trim(),
                        expected,
                        "{arguments:?}"
                    );
                } else {
                    assert_eq!(output.status.code(), Some(101), "{arguments:?}: {output:?}");
                    assert!(
                        String::from_utf8_lossy(&output.stderr).contains("Zeo panic:"),
                        "{output:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn executes_every_logical_integer_width() {
    let workspace = Workspace::new();
    let mut source = String::new();
    let mut calls = Vec::new();
    for bits in 1..=128 {
        let unsigned_max = if bits == 128 {
            u128::MAX
        } else {
            (1_u128 << bits) - 1
        };
        let sign = 1_u128 << (bits - 1);
        source.push_str(&format!(
            "fn unsigned_{bits}(a: u{bits}) -> bool {{
            return std.num.wrapping_add(a, 1) == 0 && !std.num.is_ok(std.num.checked_add(a, 1))
                && std.num.saturating_add(a, 1) == a && a >> {} == 1;
        }}
        fn signed_{bits}(a: i{bits}, b: i{bits}) -> bool {{
            return a < 0 && a >> {} == -1 && std.num.wrapping_sub(b, -1) == a
                && !std.num.is_ok(std.num.checked_sub(b, -1)) && std.num.saturating_sub(b, -1) == b
                && std.num.wrapping_neg(a) == a;
        }}\n",
            bits - 1,
            bits - 1
        ));
        calls.push(format!(
            "unsigned_{bits}({unsigned_max}) && signed_{bits}(-{sign}, {})",
            sign - 1
        ));
    }
    source.push_str("fn main() -> i32 {\n");
    for call in calls {
        source.push_str(&format!("if !({call}) {{ return 1; }}\n"));
    }
    source.push_str("return 42; }");
    let source = workspace.source(&source);
    for checks in ["on", "off"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run().code(), Some(42));
    }
}

#[test]
fn executes_host_index_types_with_target_layout_validation() {
    let workspace = Workspace::new();
    let source = workspace.source(&format!(
        "fn indices(a: usize, b: isize) -> bool {{
        return std.num.wrapping_add(a, 1) == 0 && b < 0 && b >> {} == -1;
    }} fn main() -> i32 {{ if indices({}, {}) {{ return 42; }} return 1; }}",
        usize::BITS - 1,
        usize::MAX,
        isize::MIN
    ));
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    let generated = workspace.0.join("indices.c");
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(emit.status.success());
    // Emulate an incompatible target index representation at the C boundary.
    let driver = workspace.write("wrong-target.c", "#include <stdint.h>\n#define uintptr_t uint8_t\n#define intptr_t int8_t\n#include \"indices.c\"\n");
    let compiler = configured_compiler();
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut command = Command::new(&compiler);
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args(["/nologo", "/std:c11", "/TC", "/c"])
            .arg(format!("/Fo{}", workspace.0.join("wrong.obj").display()));
    } else {
        command
            .args(["-std=c11", "-c", "-o"])
            .arg(workspace.0.join("wrong.o"));
    }
    let mismatch = command.arg(driver).output().unwrap();
    assert!(!mismatch.status.success());
    let messages = format!(
        "{}{}",
        String::from_utf8_lossy(&mismatch.stdout),
        String::from_utf8_lossy(&mismatch.stderr)
    );
    assert!(
        messages.contains("unsupported C target index width"),
        "{messages}"
    );
}

#[test]
fn executes_wide_products_division_and_cross_limb_shifts() {
    let workspace = Workspace::new();
    let source = workspace.source("fn unsigned(a: u128, limb: u128, half: u128) -> bool {
        return a / 3 == 113427455640312821154458202477256070485 && a % 3 == 0
            && a / half == 1 && a % half == 170141183460469231731687303715884105726
            && limb * limb == 340282366920938463426481119284349108225
            && std.num.wrapping_mul(limb + 2, limb + 2) == 36893488147419103233
            && std.num.saturating_mul(a, 2) == a && !std.num.is_ok(std.num.checked_mul(a, 2))
            && (limb + 2) >> 64 == 1 && (limb + 2) >> 63 == 2
            && std.num.wrapping_shl(limb + 2, 64) == 18446744073709551616
            && (limb >> 63) << 64 == 18446744073709551616;
    }
    fn signed(a: i128, maximum: i128) -> bool {
        return a % -1 == 0 && !std.num.is_ok(std.num.checked_div(a, -1))
            && std.num.wrapping_div(a, -1) == a && std.num.saturating_div(a, -1) == maximum
            && std.num.saturating_mul(a, 2) == a && a / 2 == -85070591730234615865843651857942052864
            && -7 / 2 == -3 && -7 % 2 == -1 && a >> 127 == -1
            && !std.num.is_ok(std.num.checked_shl(a, 128)) && !std.num.is_ok(std.num.checked_shr(a, -1));
    }
    fn narrow(a: u7, count: u128) -> bool { return !std.num.is_ok(std.num.checked_shl(a, count)); }
    fn main() -> i32 {
        if unsigned(340282366920938463463374607431768211455, 18446744073709551615, 170141183460469231731687303715884105729)
            && signed(-170141183460469231731687303715884105728, 170141183460469231731687303715884105727)
            && narrow(1, 18446744073709551616) { return 42; } return 1;
    }");
    for profile in ["debug", "iteration", "shipping"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run().code(), Some(42), "{profile}");
    }
}

#[test]
fn rejects_out_of_range_logical_integer_literals() {
    let workspace = Workspace::new();
    for (ty, value) in [
        ("i1", "1"),
        ("u1", "2"),
        ("i7", "-65"),
        ("u24", "16777216"),
        ("i128", "170141183460469231731687303715884105728"),
        ("i128", "-170141183460469231731687303715884105729"),
        ("u128", "340282366920938463463374607431768211456"),
    ] {
        let source = workspace.source(&format!(
            "fn main() -> i32 {{ const x: {ty} = {value}; return 0; }}"
        ));
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(&format!("outside {ty} range")),
            "{result:?}"
        );
    }
}

#[test]
fn configures_runtime_checks_independently_of_profiles() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { const a: i32 = 40; return a + 2; }");
    for profile in ["debug", "iteration", "shipping"] {
        for checks in ["off", "on"] {
            let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args([
                    "--profile",
                    profile,
                    "--runtime-checks",
                    checks,
                    "--explain",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains(&format!("runtime-checks={checks}"))
            );
            if checks == "on" {
                let reasons = String::from_utf8_lossy(&output.stderr);
                assert!(reasons.contains("profile changed"), "{reasons}");
                assert!(reasons.contains("object /input.zeo: compiled"), "{reasons}");
            }
            assert_eq!(workspace.run().code(), Some(42));
        }
    }
}

#[test]
fn emits_unchecked_arithmetic_without_implicit_guards() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { const a: i64 = -7; const b: i128 = -7; if a / 2 != -3 || b / 2 != -3 { return 1; } return 42; }");
    let generated = workspace.0.join("unchecked.c");
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .args(["--runtime-checks", "off"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let code = std::fs::read_to_string(generated).unwrap();
    // The public emitted-C boundary must not call panic guards for ordinary
    // arithmetic, even before the downstream C optimizer runs.
    let bodies = code.split_once("#line ").unwrap().1;
    assert!(!bodies.contains("require_number"), "{bodies}");
}

#[test]
fn emits_direct_unsigned_constant_shifts_and_truncations() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn main() -> i32 {
        const value: u32 = 0x12345678;
        var count: u32 = 8;
        const fixed = value >> 8;
        const dynamic = value >> count;
        const low = std.num.truncate(u8, value);
        if fixed != 0x123456 || dynamic != fixed || low != 0x78 { return 1; }
        return 42;
    }",
    );
    let generated = workspace.0.join("direct.c");
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(emit.status.success(), "{emit:?}");
    let code = std::fs::read_to_string(generated).unwrap();
    let bodies = code.split_once("#line ").unwrap().1;
    assert!(bodies.contains(" >> "), "{bodies}");
    assert_eq!(
        bodies.matches("zeo_require_number(zeo_calculate").count(),
        1
    );
    assert!(!bodies.contains("zeo_convert_integer"), "{bodies}");
    let build = workspace.build(&source);
    assert!(build.status.success(), "{build:?}");
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn preserves_explicit_numeric_contracts_in_unchecked_builds() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 {
        const a: i64 = -9223372036854775808;
        const b: i128 = -170141183460469231731687303715884105728;
        if a % -1 != 0 || b % -1 != 0 { return 1; }
        if a >> 63 != -1 || b >> 127 != -1 { return 2; }
        if std.num.is_ok(std.num.checked_div(a, 0)) || std.num.is_ok(std.num.checked_div(b, 0)) { return 3; }
        if std.num.is_ok(std.num.checked_shl(a, -1)) || std.num.is_ok(std.num.checked_shl(b, 128)) { return 4; }
        if std.num.wrapping_neg(a) != a || std.num.saturating_neg(b) != 170141183460469231731687303715884105727 { return 5; }
        const c: u128 = 18446744073709551616;
        if c * 2 != 36893488147419103232 || c / 2 != 9223372036854775808 { return 6; }
        return 42;
    }");
    for profile in ["debug", "shipping"] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile, "--runtime-checks", "off"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(workspace.run().code(), Some(42));
    }
    for expression in ["std.num.wrapping_div(7, 0)", "std.num.wrapping_shl(1, 32)"] {
        let source = workspace.source(&format!("fn main() -> i32 {{ return {expression}; }}"));
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", "off"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(workspace.run().code(), Some(101));
    }
}

#[test]
fn validates_runtime_check_configuration_and_cli_precedence() {
    let workspace = Workspace::new();
    let base = "manifest-version = 1\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n";
    workspace.write(
        "src/main.zeo",
        "fn main() -> i32 { const a: i32 = 40; return a + 2; }",
    );
    for (setting, override_value, guarded) in [
        (false, None, false),
        (false, Some("on"), true),
        (true, Some("off"), false),
    ] {
        let manifest = workspace.write(
            "package.toml",
            &format!("{base}[profiles.debug]\nruntime-checks = {setting}\n"),
        );
        let output_dir = workspace.0.join(format!("c-{setting}-{guarded}"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_zeo"));
        command
            .arg("emit-c")
            .arg(manifest)
            .arg("-o")
            .arg(&output_dir);
        if let Some(value) = override_value {
            command.args(["--runtime-checks", value]);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let generated = std::fs::read_dir(output_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let code = std::fs::read_to_string(generated).unwrap();
        assert_eq!(
            code.split_once("#line ")
                .unwrap()
                .1
                .contains("require_number"),
            guarded
        );
    }
    let manifest = workspace.write(
        "package.toml",
        &format!("{base}[profiles.debug]\nruntime-checks = 'off'\n"),
    );
    assert!(!workspace.build(&manifest).status.success());
    let source = workspace.source("fn main() -> i32 { return true; }");
    for value in ["off", "invalid"] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .args(["--runtime-checks", value])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains(if value == "off" {
                "expected i32"
            } else {
                "expects on or off"
            }),
            "{error}"
        );
    }
}

#[test]
fn executes_strict_floating_arithmetic_across_profiles() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn single(a: f32, b: f32) -> bool {
        const c: f32 = 0.1;
        return a + b == 3.5 && a - b == 0.5 && a * b == 3.0 && a / b > 1.3333
            && -a < 0.0 && c == 0.100000001490116119384765625;
    }
    fn double(a: f64, b: f64) -> bool {
        return a + b == 3.5 && a - b == 0.5 && a * b == 3.0 && a / b > 1.3333333333333;
    }
    fn main() -> i32 { if single(2.0, 1.5) && double(2.0, 1.5) { return 42; } return 1; }",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run().code(), Some(42), "{profile}");
    }
}

#[test]
fn preserves_float_rounding_special_values_and_explicit_fma() {
    let workspace = Workspace::new();
    let source = workspace.source("fn single(n: f32, tiny: f32, maximum: f32, a: f32, b: f32) -> bool {
        const zero: f32 = 0.0;
        const nan = zero / zero;
        return n + 1.0 == n && (n + 1.0) - n == 0.0 && n + 3.0 == 16777220.0
            && tiny > zero && tiny * 0.5 == zero && tiny * 1.5 == tiny + tiny
            && std.num.signbit(-zero) && !std.num.signbit(zero) && std.num.signbit(-tiny * 0.5)
            && std.num.is_nan(nan) && nan != nan && !(nan < zero) && !(nan >= zero)
            && std.num.is_inf(maximum * 2.0) && std.num.is_inf(1.0 / zero) && std.num.signbit(-1.0 / zero)
            && a * b - 1.0 == zero && std.num.fma(a, b, -1.0) == -1.4210854715202004e-14;
    }
    fn double(n: f64, tiny: f64, maximum: f64, a: f64, b: f64) -> bool {
        const zero: f64 = 0.0;
        return n + 1.0 == n && n + 3.0 == 9007199254740996.0
            && tiny > zero && tiny * 0.5 == zero && std.num.signbit(-zero)
            && std.num.is_inf(maximum * 2.0) && std.num.is_nan(zero / zero)
            && a * b - 1.0 == zero && std.num.fma(a, b, -1.0) == -4.930380657631324e-32;
    }
    fn main() -> i32 {
        if single(16777216.0, 1.401298464324817e-45, 340282346638528859811704183484516925440.0, 1.00000011920928955078125, 0.99999988079071044921875)
            && double(9007199254740992.0, 4.9406564584124654e-324, 1.7976931348623157e308, 1.0000000000000002220446049250313080847263336181640625, 0.9999999999999997779553950749686919152736663818359375) { return 42; } return 1;
    }");
    for profile in ["debug", "iteration", "shipping"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run().code(), Some(42), "{profile}");
    }
}

#[test]
fn preserves_exact_float_bits_across_profiles() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"use std;
fn f32_bits(value: f32) -> u32 { return std.num.to_bits(value); }
fn f64_bits(value: f64) -> u64 { return std.num.to_bits(value); }
fn main() -> i32 {
    if std.num.to_bits(std.num.from_bits(f32, 0x80000000)) != 0x80000000 { return 1; }
    if std.num.to_bits(std.num.from_bits(f64, 0x8000000000000000)) != 0x8000000000000000 { return 2; }
    if f32_bits(std.num.from_bits(f32, 1)) != 1 { return 3; }
    if f64_bits(std.num.from_bits(f64, 1)) != 1 { return 4; }
    if f32_bits(std.num.from_bits(f32, 0x7f7fffff)) != 0x7f7fffff { return 5; }
    if f64_bits(std.num.from_bits(f64, 0x7fefffffffffffff)) != 0x7fefffffffffffff { return 6; }
    if !std.num.is_inf(std.num.from_bits(f64, 0x7ff0000000000000)) { return 7; }
    if f64_bits(std.num.from_bits(f64, 0x7ff8000000001234)) != 0x7ff8000000001234 { return 8; }
    if std.num.to_bits(-0.0) != 0x8000000000000000 { return 9; }
    return 42;
}"#,
    );
    for profile in ["debug", "iteration", "shipping"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run().code(), Some(42), "{profile}");
    }
}

#[test]
fn zeo_source_helper_bootstraps_without_its_native_counterpart() {
    let workspace = Workspace::new();
    let manifest = workspace.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'bootstrap'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write(
        "src/app/main.zeo",
        "use ascii; fn main() -> i32 { const bytes = [b'4', b'2']; if ascii.digits(bytes) { return 42; } return 1; }",
    );
    workspace.write(
        "src/ascii/ascii.zeo",
        "pub fn digits(bytes: [u8; 2]) -> bool { var i: usize = 0; while i < 2 { if bytes[i] < b'0' || bytes[i] > b'9' { return false; } i = i + 1; } return true; }",
    );
    let built = workspace.build(&manifest);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));

    let output = workspace.0.join("emitted");
    let emitted = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["emit-c"])
        .arg(&manifest)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let code = std::fs::read_dir(output)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default())
        .collect::<String>();
    assert!(code.contains("ascii.zeo"));
    assert!(!code.contains("zeo_text_valid("));

    workspace.write(
        "src/ascii/ascii.zeo",
        "pub fn digits(bytes: [u8; 2]) -> bool { return false; }",
    );
    let rebuilt = workspace.build(&manifest);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_eq!(workspace.run().code(), Some(1));
}

#[test]
fn rejects_invalid_floating_literals_and_implicit_conversions() {
    let workspace = Workspace::new();
    for (body, expected) in [
        (
            "const x: f32 = 340282346638528859811704183484516925441.0;",
            "outside f32 finite range",
        ),
        ("const x: f32 = 1e100;", "outside f32 finite range"),
        ("const x: f64 = 1e309;", "outside f64 finite range"),
        ("const x: f32 = 1e_2;", "malformed floating literal"),
        (
            "const x: f64 = 1.0; const y: f32 = x;",
            "expected f32, found f64",
        ),
        ("const x = 1; const y: f32 = x;", "expected f32, found i32"),
        ("const x: u8 = 1.0;", "expected u8, found f64"),
        (
            "const x = std.num.to_bits(1);",
            "to_bits requires f32 or f64",
        ),
        (
            "const x = std.num.from_bits(f32, 0x8000000000000000);",
            "outside u32 range",
        ),
    ] {
        let source = workspace.source(&format!("use std; fn main() -> i32 {{ {body} return 0; }}"));
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .output()
            .unwrap();
        assert!(!output.status.success(), "{body}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
    }
}

#[test]
fn establishes_float_state_at_function_entry_for_runtime_inputs() {
    let workspace = Workspace::new();
    let source = workspace.source("pub fn single(a: f32, b: f32) -> f32 { return a + b; } pub fn double(a: f64, b: f64) -> f64 { return a + b; } fn main() -> i32 { return 0; }");
    let generated = workspace.0.join("generated.c");
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let code = std::fs::read_to_string(&generated).unwrap();
    let function = |ty: &str| {
        code.lines()
            .find_map(|line| line.strip_prefix(ty))
            .unwrap()
            .split('(')
            .next()
            .unwrap()
    };
    let driver = workspace.write(
        "driver.c",
        &format!(
            r#"
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {{
            if (argc != 4) return 2;
            uint64_t a = strtoull(argv[2], NULL, 10), b = strtoull(argv[3], NULL, 10), bits;
            fesetround(FE_UPWARD);
            _mm_setcsr(_mm_getcsr() | 0x8040);
            if (argv[1][0] == 's') {{
                uint32_t aa = (uint32_t)a, bb = (uint32_t)b, result;
                float x, y, z; memcpy(&x, &aa, 4); memcpy(&y, &bb, 4);
                z = {single}(x, y); memcpy(&result, &z, 4); bits = result;
            }} else {{
                double x, y, z; memcpy(&x, &a, 8); memcpy(&y, &b, 8);
                z = {double}(x, y); memcpy(&bits, &z, 8);
            }}
            printf("%" PRIu64 "\n", bits); return 0;
        }}
    "#,
            single = function("float "),
            double = function("double ")
        ),
    );
    for optimized in [false, true] {
        let build = compile_float_driver(&workspace, &driver, optimized);
        assert!(build.status.success(), "{build:?}");
        for (ty, a, b, expected) in [
            ("s", 0x4b800000_u64, 0x3f800000_u64, 0x4b800000_u64),
            ("s", 1, 0, 1),
            ("s", 0x80000000, 0x80000000, 0x80000000),
            (
                "d",
                0x4340000000000000,
                0x3ff0000000000000,
                0x4340000000000000,
            ),
            ("d", 1, 0, 1),
            (
                "d",
                0x8000000000000000,
                0x8000000000000000,
                0x8000000000000000,
            ),
        ] {
            let result = Command::new(workspace.executable())
                .args([ty, &a.to_string(), &b.to_string()])
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                String::from_utf8_lossy(&result.stdout).trim(),
                expected.to_string()
            );
        }
    }
    // State setup belongs at the emitted function entry, not each arithmetic helper.
    assert!(
        !code
            .split_once("#line ")
            .unwrap()
            .0
            .contains("zeo_float_environment();")
    );
}

#[test]
fn rejects_c_targets_and_modes_without_strict_float_support() {
    let workspace = Workspace::new();
    let source = workspace
        .source("fn main() -> i32 { const x: f32 = 0.1; if x > 0.0 { return 42; } return 0; }");
    let generated = workspace.0.join("generated.c");
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    for (prefix, expected) in [
        (
            "#include <stdio.h>\n#include <stdlib.h>\n#include <stdint.h>\n#include <stdbool.h>\n#include <limits.h>\n#include <float.h>\n#include <fenv.h>\n#include <string.h>\n#include <math.h>\n#include <xmmintrin.h>\n#undef __x86_64__\n#undef _M_X64\n",
            "validated x86-64 or WASI wasm32 target",
        ),
        ("#define __FAST_MATH__ 1\n", "requires fast-math"),
        ("#define _M_FP_FAST 1\n", "requires fast-math"),
        ("#define _M_FP_CONTRACT 1\n", "requires fast-math"),
    ] {
        let driver = workspace.write("driver.c", &format!("{prefix}\n#include \"generated.c\"\n"));
        let build = compile_float_driver(&workspace, &driver, true);
        let messages = format!(
            "{}{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        assert!(!build.status.success(), "{prefix}");
        assert!(messages.contains(expected), "{messages}");
    }
}

fn compile_float_driver(workspace: &Workspace, source: &Path, optimized: bool) -> Output {
    let compiler = configured_compiler();
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut command = Command::new(compiler);
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args([
                "/nologo",
                "/std:c11",
                "/TC",
                "/fp:strict",
                if optimized { "/O2" } else { "/Od" },
            ])
            .arg(format!("/Fo{}", workspace.0.join("driver.obj").display()))
            .arg(format!("/Fe{}", workspace.executable().display()))
            .arg(source);
    } else {
        command
            .args([
                "-std=c11",
                "-pedantic-errors",
                "-ffp-contract=off",
                "-frounding-math",
                "-fexcess-precision=standard",
                if optimized { "-O3" } else { "-O0" },
            ])
            .arg("-o")
            .arg(workspace.executable())
            .arg(source)
            .arg("-lm");
    }
    command.output().unwrap()
}

#[test]
fn converts_integer_values_explicitly_across_logical_widths() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn convert(a: i128, b: u128) -> bool {
        const small = std.num.exact(i7, a);
        var positive: i32 = 42;
        return std.num.is_ok(small) && std.num.value_or(small, 0) == -64
            && !std.num.is_ok(std.num.exact(u7, a))
            && !std.num.is_ok(std.num.exact(i64, b))
            && std.num.assert_exact(i128, std.num.assert_exact(i8, a)) == a
            && std.num.truncate(u8, a) == 192
            && std.num.truncate(i8, b) == -1
            && std.num.assert_exact(u32, positive) == 42
            && std.num.assert_exact(u128, std.num.assert_exact(u64, b)) == b;
    } fn main() -> i32 { if convert(-64, 18446744073709551615) { return 42; } return 1; }",
    );
    for checks in ["on", "off"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        assert_eq!(workspace.run().code(), Some(42));
    }
}

#[test]
fn converts_floats_with_explicit_rounding_and_range_errors() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn convert(x: f64, large: u128) -> bool {
        const narrowed = std.num.exact(f32, x);
        const rounded = std.num.round(f32, x, std.num.nearest_even);
        const nan: f64 = 0.0 / 0.0;
        const infinity: f64 = 1.0 / 0.0;
        const negative_zero: f64 = -0.0;
        return !std.num.is_ok(narrowed) && std.num.is_ok(rounded)
            && std.num.value_or(rounded, 0.0) == 0.1
            && std.num.value_or(std.num.round(i8, -1.5, std.num.nearest_even), 0) == -2
            && std.num.value_or(std.num.round(i8, 2.5, std.num.nearest_even), 0) == 2
            && std.num.value_or(std.num.round(i8, -1.5, std.num.toward_zero), 0) == -1
            && std.num.value_or(std.num.round(i8, -1.5, std.num.toward_positive), 0) == -1
            && std.num.value_or(std.num.round(i8, -1.5, std.num.toward_negative), 0) == -2
            && !std.num.is_ok(std.num.round(u8, -1.0, std.num.nearest_even))
            && !std.num.is_ok(std.num.round(i128, infinity, std.num.nearest_even))
            && !std.num.is_ok(std.num.exact(f64, nan))
            && !std.num.is_ok(std.num.round(i8, nan, std.num.toward_zero))
            && !std.num.is_ok(std.num.round(i8, 127.5, std.num.nearest_even))
            && std.num.signbit(std.num.assert_exact(f32, negative_zero))
            && std.num.is_ok(std.num.exact(f64, large))
            && std.num.assert_exact(u128, std.num.assert_exact(f64, large)) == large;
    } fn main() -> i32 { if convert(0.1, 18446744073709551616) { return 42; } return 1; }",
    );
    for profile in ["debug", "shipping"] {
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        assert_eq!(workspace.run().code(), Some(42));
    }
}

#[test]
fn converts_original_exact_literals_before_contextual_rounding() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 {
        const rounded: f32 = 0.1;
        if std.num.is_ok(std.num.exact(f32, 0.1)) || std.num.is_ok(std.num.exact(f64, 0.1)) || std.num.is_ok(std.num.exact(f64, -(0.1))) { return 1; }
        if !std.num.is_ok(std.num.exact(f64, rounded)) { return 2; }
        if std.num.is_ok(std.num.exact(f64, 9007199254740993)) { return 3; }
        if std.num.assert_exact(u128, 340282366920938463463374607431768211455) != 340282366920938463463374607431768211455 { return 4; }
        if std.num.truncate(u8, 0x100000000000000000000000000000000ff) != 255 { return 5; }
        if std.num.is_ok(std.num.exact(i8, 127.000000000000000000000000000001)) { return 6; }
        if std.num.value_or(std.num.round(i8, 2.500000000000000000000000000001, std.num.nearest_even), 0) != 3 { return 7; }
        if !std.num.is_inf(std.num.value_or(std.num.round(f32, 1e100, std.num.nearest_even), 0.0)) { return 8; }
        if std.num.value_or(std.num.round(f64, 1e-99999999999999999999, std.num.toward_positive), 0.0) != 4.9406564584124654e-324 { return 9; }
        if !std.num.signbit(std.num.assert_exact(f32, -0.0)) { return 10; }
        return 42;
    }");
    let build = workspace.build(&source);
    assert!(build.status.success(), "{build:?}");
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn executes_numeric_conversions_with_runtime_inputs() {
    let workspace = Workspace::new();
    let source = workspace.source("pub fn wide(x: u128, floor: bool) -> f32 { if floor { return std.num.value_or(std.num.round(f32, x, std.num.toward_zero), 0.0); } return std.num.value_or(std.num.round(f32, x, std.num.nearest_even), 0.0); } pub fn narrow(x: f64) -> i32 { return std.num.value_or(std.num.round(i32, x, std.num.nearest_even), -1); } fn main() -> i32 { return 0; }");
    let generated = workspace.0.join("generated.c");
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(emit.status.success(), "{emit:?}");
    let code = std::fs::read_to_string(&generated).unwrap();
    let wide = code
        .lines()
        .find_map(|line| line.strip_prefix("float "))
        .unwrap()
        .split('(')
        .next()
        .unwrap();
    let narrow = code
        .lines()
        .filter(|line| line.contains("(double "))
        .find_map(|line| line.strip_prefix("int32_t "))
        .unwrap()
        .split('(')
        .next()
        .unwrap();
    let driver = workspace.write("driver.c", &format!(r#"
        #define main zeo_test_entry
        #include "generated.c"
        #undef main
        #include <inttypes.h>
        int main(int argc, char **argv) {{
            if (argc != 5) return 2;
            uint64_t hi = strtoull(argv[3], NULL, 10), lo = strtoull(argv[4], NULL, 10);
            if (argv[1][0] == 'w') {{
                zeo_wide x = {{lo, hi}}; float value = {wide}(x, argv[2][0] == '1');
                uint32_t bits; memcpy(&bits, &value, 4); printf("%" PRIu32 "\n", bits);
            }} else {{ double value; memcpy(&value, &lo, 8); printf("%" PRId32 "\n", {narrow}(value)); }}
            return 0;
        }}
    "#));
    for optimized in [false, true] {
        let build = compile_float_driver(&workspace, &driver, optimized);
        assert!(build.status.success(), "{build:?}");
        for (mode, floor, high, low, expected) in [
            ("w", "0", 0x8000008000000000_u64, 1_u64, "2130706433"),
            ("w", "0", u64::MAX, u64::MAX, "2139095040"),
            ("w", "1", u64::MAX, u64::MAX, "2139095039"),
            ("n", "0", 0, 2.5_f64.to_bits(), "2"),
            ("n", "0", 0, 3.5_f64.to_bits(), "4"),
            ("n", "0", 0, (-1.5_f64).to_bits(), "-2"),
            ("n", "0", 0, f64::NAN.to_bits(), "-1"),
            ("n", "0", 0, f64::INFINITY.to_bits(), "-1"),
            ("n", "0", 0, 2147483648_f64.to_bits(), "-1"),
        ] {
            let result = Command::new(workspace.executable())
                .args([mode, floor, &high.to_string(), &low.to_string()])
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                String::from_utf8_lossy(&result.stdout).trim(),
                expected,
                "{mode} {high} {low}"
            );
        }
    }
}

#[test]
fn converts_all_integer_widths_without_losing_sign_or_range() {
    let workspace = Workspace::new();
    let mut source = String::new();
    let mut calls = Vec::new();
    for bits in 1..=128 {
        let unsigned_max = if bits == 128 {
            u128::MAX
        } else {
            (1_u128 << bits) - 1
        };
        let sign = 1_u128 << (bits - 1);
        source.push_str(&format!(
            "fn width_{bits}(a: u128, b: i128) -> bool {{
            const u = std.num.exact(u{bits}, a); const s = std.num.exact(i{bits}, b);
            return std.num.is_ok(u) && std.num.is_ok(s)
                && std.num.assert_exact(u128, std.num.value_or(u, 0)) == a
                && std.num.assert_exact(i128, std.num.value_or(s, 0)) == b
                && !std.num.is_ok(std.num.exact(u{bits}, b))
                && !std.num.is_ok(std.num.exact(i{bits}, {sign}))
                && std.num.truncate(i{bits}, a) == -1;
        }}\n"
        ));
        calls.push(format!(
            "if !width_{bits}({unsigned_max}, -{sign}) {{ return 1; }}\n"
        ));
    }
    source.push_str(&format!(
        "fn main() -> i32 {{ {} return 42; }}",
        calls.join("")
    ));
    let build = workspace.build(&workspace.source(&source));
    assert!(build.status.success(), "{build:?}");
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn preserves_asserted_conversion_failures_and_rejects_invalid_conversion_requests() {
    let workspace = Workspace::new();
    for body in [
        "const n: i128 = 256; const x = std.num.assert_exact(u8, n);",
        "var n: i32 = -1; const x = std.num.assert_exact(u32, n);",
        "const x = std.num.assert_exact(f32, 0.1);",
    ] {
        let source = workspace.source(&format!("fn main() -> i32 {{ {body} return 0; }}"));
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--runtime-checks", "off"])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        assert_eq!(workspace.run().code(), Some(101));
    }
    for (body, expected) in [
        (
            "const x = std.num.exact(bool, 1);",
            "numeric conversion destination",
        ),
        (
            "const x = std.num.truncate(i32, 1.0);",
            "truncate requires integer",
        ),
        ("const x = std.num.round(i32, 1.0);", "explicit mode"),
        (
            "const x = std.num.round(i32, 1.0, std.num.unknown);",
            "unknown rounding mode",
        ),
        (
            "const x = std.num.exact(u8, 1__0);",
            "malformed numeric literal",
        ),
        (
            "const x = std.num.exact(u8, 1e+);",
            "malformed numeric literal",
        ),
        (
            "const x: i64 = 1; const y: i8 = x;",
            "expected i8, found i64",
        ),
    ] {
        let source = workspace.source(&format!("fn main() -> i32 {{ {body} return 0; }}"));
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("invalid.c"))
            .output()
            .unwrap();
        assert!(!result.status.success(), "{body}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{result:?}"
        );
    }
}

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo tests {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn executable(&self) -> PathBuf {
        self.0
            .join(format!("program{}", std::env::consts::EXE_SUFFIX))
    }

    fn build(&self, source: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(self.executable())
            .output()
            .unwrap()
    }

    fn source(&self, text: &str) -> PathBuf {
        let path = self.0.join("input.zeo");
        support::write(&path, text).unwrap();
        path
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        support::write(&path, text).unwrap();
        path
    }

    fn run(&self) -> ExitStatus {
        let mut child = Command::new(self.executable()).spawn().unwrap();
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            if start.elapsed() > Duration::from_secs(10) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("compiled program did not finish within ten seconds");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn builds_directory_modules_with_mutual_references_and_public_imports() {
    let workspace = Workspace::new();
    workspace.write("app/notes.txt", "This is not a Zeo source file.");
    workspace.write("app/main.zeo", "use math as calc; fn main() -> i32 { return first(calc.enabled()); } fn second() -> i32 { return 42; }");
    workspace.write("app/helpers.zeo", "fn first(ok: bool) -> i32 { if ok { return second(); } return hidden(); } private fn hidden() -> i32 { return 1; }");
    workspace.write(
        "app/math/flags.zeo",
        "pub fn enabled() -> bool { return true; }",
    );
    let build = workspace.build(&workspace.0.join("app"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn imported_constant_lengths_invalidate_cached_builds() {
    let workspace = Workspace::new();
    workspace.write(
        "app/main.zeo",
        "use sizes as count; fn main() -> i32 { const values: [i32; count.SIZE] = [21; count.SIZE]; if count.SIZE == 2 { return values[0] + values[1]; } return 43; }",
    );
    let constant = workspace.write("app/sizes/capacity.zeo", "pub const SIZE: usize = 2;");
    let build = workspace.build(&workspace.0.join("app"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    support::write(&constant, "pub const SIZE: usize = 3;").unwrap();
    let build = workspace.build(&workspace.0.join("app"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(43));
    support::write(constant, "private const SIZE: usize = 3;").unwrap();
    let build = workspace.build(&workspace.0.join("app"));
    assert!(!build.status.success());
    assert!(String::from_utf8_lossy(&build.stderr).contains("compile-time constant"));
}

#[test]
fn rejects_module_visibility_violations_and_import_cycles() {
    let cases = [
        (
            "fn main() -> i32 { return secret(); }",
            "private fn secret() -> i32 { return 42; }",
            "",
            "not visible",
        ),
        (
            "use lib; fn main() -> i32 { return lib.secret(); }",
            "",
            "fn secret() -> i32 { return 42; }",
            "not visible",
        ),
        (
            "use lib; fn main() -> i32 { return lib.secret(); }",
            "",
            "private fn secret() -> i32 { return 42; }",
            "not visible",
        ),
        (
            "use lib; fn main() -> i32 { return 0; }",
            "",
            "use other; pub fn secret() -> i32 { return 42; }",
            "module import cycle",
        ),
        (
            "fn main() -> i32 { return 0; }",
            "fn main() -> i32 { return 1; }",
            "",
            "duplicate function",
        ),
        (
            "use lib; use lib; fn main() -> i32 { return 0; }",
            "",
            "pub fn secret() -> i32 { return 42; }",
            "duplicate import alias",
        ),
    ];
    for (main, helper, lib, expected) in cases {
        let workspace = Workspace::new();
        workspace.write("app/main.zeo", main);
        workspace.write("app/helper.zeo", helper);
        workspace.write("app/lib/lib.zeo", lib);
        workspace.write("app/other/other.zeo", "use lib; fn ignored() -> void {}");
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .env("CC", workspace.0.join("missing-compiler"))
            .output()
            .unwrap();
        assert!(!result.status.success());
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(diagnostic.contains(expected), "{diagnostic}");
        assert!(diagnostic.contains(".zeo:1:"), "{diagnostic}");
        if expected == "not visible" || expected == "duplicate function" {
            assert!(diagnostic.contains("declared here"), "{diagnostic}");
            let related = if lib.is_empty() {
                "helper.zeo:1:"
            } else {
                "lib.zeo:1:"
            };
            assert!(diagnostic.contains(related), "{diagnostic}");
        }
    }
}

#[test]
fn emits_stable_separate_c_units_for_directory_modules() {
    let workspace = Workspace::new();
    workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write("app/helper.zeo", "fn answer() -> i32 { return 42; }");
    let emit = |output: &str| {
        let directory = workspace.0.join(output);
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(&directory)
            .env("CC", "")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut files: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        files
    };
    let before = emit("before");
    assert_eq!(before.len(), 2);
    let caller = before
        .iter()
        .find(|path| {
            std::fs::read_to_string(path)
                .unwrap()
                .contains("int main(void)")
        })
        .unwrap();
    let caller_code = std::fs::read_to_string(caller).unwrap();
    // Every generated body line must refer to a real source line. These inputs
    // each contain one line; the synthetic C entry wrapper has separate blame.
    let mut mapped_line = 0;
    let mut mapped_source = String::new();
    for line in caller_code.lines() {
        if let Some(directive) = line.strip_prefix("#line ") {
            let (number, path) = directive.split_once(' ').unwrap();
            mapped_line = number.parse::<usize>().unwrap();
            mapped_source = path.into();
        } else if mapped_line != 0 {
            if line.starts_with("int main(void)") {
                assert!(mapped_source.contains("<zeo-generated>"));
            } else {
                assert_eq!(
                    mapped_line, 1,
                    "generated code blames a nonexistent Zeo line: {line}"
                );
                assert!(mapped_source.contains("main.zeo"));
            }
            mapped_line += 1;
        }
    }
    workspace.write(
        "app/helper.zeo",
        "private fn unrelated() -> void {} fn answer() -> i32 { return 43; }",
    );
    let after = emit("after");
    assert_eq!(
        std::fs::read_to_string(workspace.0.join("after").join(caller.file_name().unwrap()))
            .unwrap(),
        caller_code
    );
    // Independently compile every unit, then link; this cannot pass with an
    // amalgamation or declarations that depend on another unit's include order.
    let compiler = configured_compiler();
    let msvc = matches!(
        Path::new(&compiler)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str(),
        "cl" | "clang-cl"
    );
    let mut objects = Vec::new();
    for path in after {
        let object = path.with_extension("obj");
        let mut command = Command::new(&compiler);
        if msvc {
            command
                .args(["/nologo", "/std:c17", "/TC", "/c"])
                .arg(format!("/Fo{}", object.display()));
        } else {
            command
                .args(["-std=c17", "-pedantic-errors", "-c"])
                .arg("-o")
                .arg(&object);
        }
        let result = command.arg(path).output().unwrap();
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        objects.push(object);
    }
    let mut command = Command::new(compiler);
    if msvc {
        command
            .arg("/nologo")
            .arg(format!("/Fe{}", workspace.executable().display()));
    } else {
        command.arg("-o").arg(workspace.executable());
    }
    let result = command.args(objects).output().unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(workspace.run().code(), Some(43));
}

#[test]
fn reuses_objects_across_restart_and_rejects_stale_artifacts() {
    let workspace = Workspace::new();
    workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write("app/helper.zeo", "fn answer() -> i32 { return 42; }");
    let mut cache = workspace.0.join("cache");
    let build = |cache: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .arg("--cache-dir")
            .arg(cache)
            .arg("--explain")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };
    let cold = build(&cache);
    assert!(cold.contains("object /main.zeo: compiled"), "{cold}");
    assert_eq!(workspace.run().code(), Some(42));
    let observations: Vec<_> = std::fs::read_dir(cache.join("observed"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86400),
                ))
                .unwrap();
            let modified = path.metadata().unwrap().modified().unwrap();
            (path, modified)
        })
        .collect();
    let warm = build(&cache);
    // Every call launches a fresh compiler process; no in-memory cache survives.
    if warm.contains("reuse disabled") {
        return;
    } // Unvalidated toolchains rebuild conservatively.
    assert!(warm.contains("check: reused"), "{warm}");
    assert!(warm.contains("object /main.zeo: reused"), "{warm}");
    if warm.contains("final-image cache unavailable") {
        assert!(warm.contains("link: linked"), "{warm}");
    } else {
        assert!(warm.contains("link: reused"), "{warm}");
    }
    for (path, modified) in observations {
        assert_eq!(
            path.metadata().unwrap().modified().unwrap(),
            modified,
            "unchanged observation was republished: {}",
            path.display()
        );
    }
    workspace.write("app/helper.zeo", "fn answer() -> i32 { return 43; }");
    let edited = build(&cache);
    assert!(edited.contains("object /main.zeo: reused"), "{edited}");
    assert!(edited.contains("object /helper.zeo: compiled"), "{edited}");
    assert_eq!(workspace.run().code(), Some(43));
    for invalid in ["{", "{\"digest\":\"incorrect\",\"program\":\"{}\"}"] {
        for entry in std::fs::read_dir(cache.join("checked")).unwrap() {
            support::write(entry.unwrap().path(), invalid).unwrap();
        }
        let repaired = build(&cache);
        assert!(repaired.contains("check: checked"), "{repaired}");
        assert!(repaired.contains("object /main.zeo: reused"), "{repaired}");
        assert_eq!(workspace.run().code(), Some(43));
    }
    for missing in [true, false] {
        for entry in std::fs::read_dir(cache.join("objects")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "sha256") {
                if missing {
                    std::fs::remove_file(path).unwrap();
                } else {
                    support::write(path, "incorrect").unwrap();
                }
            }
        }
        let repaired = build(&cache);
        assert!(
            repaired.contains("object /main.zeo: compiled"),
            "{repaired}"
        );
        assert_eq!(workspace.run().code(), Some(43));
    }
    for entry in std::fs::read_dir(cache.join("objects")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "obj") {
            support::write(path, "corrupt").unwrap();
        }
    }
    let repaired = build(&cache);
    assert!(
        repaired.contains("object /main.zeo: compiled"),
        "{repaired}"
    );
    assert_eq!(workspace.run().code(), Some(43));
    let moved = workspace.0.join("moved cache");
    std::fs::rename(&cache, &moved).unwrap();
    cache = moved;
    let relocated = build(&cache);
    assert!(
        relocated.contains("link: debug directory changed"),
        "{relocated}"
    );
    assert!(relocated.contains("link: linked"), "{relocated}");
    assert_eq!(workspace.run().code(), Some(43));
    if cfg!(windows) {
        for entry in std::fs::read_dir(cache.join("links")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "pdb") {
                std::fs::remove_file(path).unwrap();
            }
        }
        let repaired = build(&cache);
        assert!(
            repaired.contains("link: PDB missing or failed integrity"),
            "{repaired}"
        );
        assert!(repaired.contains("object /main.zeo: reused"), "{repaired}");
        assert!(repaired.contains("link: linked"), "{repaired}");
    }
    workspace.write("app/helper.zeo", "fn answer() -> bool { return true; }");
    let invalid = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(workspace.0.join("app"))
        .arg("-o")
        .arg(workspace.executable())
        .arg("--cache-dir")
        .arg(&cache)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("expected i32, found bool"));
}

#[test]
fn source_manifest_skips_parsing_and_invalidates_exact_inputs() {
    let workspace = Workspace::new();
    let manifest = workspace.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[targets.lib]\nkind = 'static-library'\nroot-module = ''\n",
    );
    workspace.write(
        "src/main.zeo",
        "fn main() -> i32 { return 42; } export C fn answer() -> i32 { return 42; }",
    );
    let cache = workspace.0.join("cache");
    let mut run = 0;
    let mut emit = |target: &str, options: &[&str]| {
        run += 1;
        let mut command = Command::new(env!("CARGO_BIN_EXE_zeo"));
        command
            .arg("emit-c")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.0.join(format!("c-{run}")))
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--target")
            .arg(target)
            .arg("--timings")
            .arg("--explain")
            .args(options);
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find_map(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .filter(|value| value["kind"] == "zeo.timings.v1")
            })
            .unwrap()
    };
    let count = |timing: &serde_json::Value, name: &str| {
        timing["counts"][name].as_u64().unwrap_or_default()
    };

    let cold = emit("app", &[]);
    assert_eq!(count(&cold, "checker_invocations"), 1);
    assert_eq!(count(&cold, "parsed_source_files"), 1);
    let warm = emit("app", &[]);
    assert_eq!(count(&warm, "source_manifest_hits"), 1);
    assert_eq!(count(&warm, "checker_invocations"), 0);
    assert_eq!(count(&warm, "parser_invocations"), 0);
    assert_eq!(count(&warm, "parsed_source_files"), 0);

    workspace.write("src/added.zeo", "private fn unused() -> i32 { return 1; }");
    let added = emit("app", &[]);
    assert_eq!(count(&added, "source_manifest_misses"), 1);
    assert_eq!(count(&added, "parsed_source_files"), 2);
    std::fs::rename(
        workspace.0.join("src/added.zeo"),
        workspace.0.join("src/renamed.zeo"),
    )
    .unwrap();
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    std::fs::remove_file(workspace.0.join("src/renamed.zeo")).unwrap();
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    workspace.write(
        "src/main.zeo",
        "fn main() -> i32 { return 41; } export C fn answer() -> i32 { return 41; }",
    );
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    workspace.write(
        "src/alpha/value.zeo",
        "pub fn value() -> i32 { return 41; }",
    );
    workspace.write("src/beta/value.zeo", "pub fn value() -> i32 { return 41; }");
    workspace.write(
        "src/main.zeo",
        "use alpha as choice; fn main() -> i32 { return choice.value(); } export C fn answer() -> i32 { return choice.value(); }",
    );
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    workspace.write(
        "src/main.zeo",
        "use beta as choice; fn main() -> i32 { return choice.value(); } export C fn answer() -> i32 { return choice.value(); }",
    );
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);

    // Restore the app/default manifest entry, then exercise fail-closed formats.
    let clean = emit("app", &[]);
    assert_eq!(count(&clean, "source_manifest_hits"), 1);
    let app_manifest = std::fs::read_dir(cache.join("source-manifests"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .next()
        .unwrap();
    for invalid in [
        String::from("{"),
        String::from("{\"schema\":"),
        String::from("{\"schema\":\"unknown\",\"digest\":\"x\",\"payload\":\"{}\"}"),
        String::from("{\"schema\":\"zeo-source-manifest-v1\"}"),
    ] {
        support::write(&app_manifest, invalid).unwrap();
        let rebuilt = emit("app", &[]);
        assert_eq!(count(&rebuilt, "source_manifest_misses"), 1);
        assert_eq!(count(&rebuilt, "checker_invocations"), 1);
    }

    let settings = emit("app", &["--target-pointer-bits", "32"]);
    assert_eq!(count(&settings, "source_manifest_misses"), 1);
    let artifact = emit("lib", &[]);
    assert_eq!(count(&artifact, "source_manifest_misses"), 1);

    for entry in std::fs::read_dir(cache.join("checked")).unwrap() {
        support::write(
            entry.unwrap().path(),
            "{\"schema\":\"zeo-checked-artifact-v1\"}",
        )
        .unwrap();
    }
    let repaired = emit("app", &[]);
    assert_eq!(count(&repaired, "source_manifest_hits"), 1);
    assert_eq!(count(&repaired, "parsed_source_files"), 2);
    assert_eq!(count(&repaired, "checker_invocations"), 1);
}

#[test]
fn source_manifest_invalidates_dependency_retargeting() {
    let workspace = Workspace::new();
    let package = |dependency: &str| {
        format!(
            "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = '{dependency}'\n"
        )
    };
    let manifest = workspace.write("app/package.toml", &package("../dep-a"));
    workspace.write(
        "app/src/main.zeo",
        "use dep as choice; fn main() -> i32 { return choice.value(); }",
    );
    for directory in ["dep-a", "dep-b"] {
        workspace.write(
            &format!("{directory}/package.toml"),
            "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n",
        );
        workspace.write(
            &format!("{directory}/src/value.zeo"),
            "pub fn value() -> i32 { return 42; }",
        );
    }
    let package_cache = workspace.0.join("packages");
    let lock = || {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("lock")
            .arg(&manifest)
            .arg("--package-cache")
            .arg(&package_cache)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    lock();
    let cache = workspace.0.join("cache");
    let mut run = 0;
    let mut emit = || {
        run += 1;
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.0.join(format!("dependency-c-{run}")))
            .arg("--target")
            .arg("app")
            .arg("--package-cache")
            .arg(&package_cache)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .unwrap()
    };
    emit();
    let warm = emit();
    assert_eq!(warm["counts"]["source_manifest_hits"], 1);
    workspace.write("app/package.toml", &package("../dep-b"));
    lock();
    let retargeted = emit();
    assert_eq!(retargeted["counts"]["source_manifest_misses"], 1);
    assert_eq!(retargeted["counts"]["checker_invocations"], 1);
}

#[test]
fn source_manifest_does_not_rebind_relative_paths_after_cwd_change() {
    let workspace = Workspace::new();
    workspace.write("app/main.zeo", "fn main() -> i32 { return 42; }");
    workspace.write("app/app/main.zeo", "fn main() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let prime = workspace
        .0
        .join(format!("prime{}", std::env::consts::EXE_SUFFIX));
    let stale = workspace
        .0
        .join(format!("stale{}", std::env::consts::EXE_SUFFIX));
    let build = |cwd: &Path, source: &Path, output: &Path| {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(cwd)
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(output)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .arg("--explain")
            .output()
            .unwrap()
    };
    let first = build(&workspace.0, Path::new("app/main.zeo"), &prime);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    workspace.write("app/main.zeo", "fn main() -> i32 { return 43; }");
    let restarted = build(&workspace.0.join("app"), Path::new("main.zeo"), &stale);
    assert!(
        restarted.status.success(),
        "{}",
        String::from_utf8_lossy(&restarted.stderr)
    );
    let stderr = String::from_utf8_lossy(&restarted.stderr);
    let timing = stderr
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(timing["counts"]["source_manifest_misses"], 1, "{stderr}");
    assert_eq!(timing["counts"]["parser_invocations"], 1, "{stderr}");
    assert_eq!(timing["counts"]["checker_invocations"], 1, "{stderr}");
    assert_eq!(Command::new(stale).status().unwrap().code(), Some(43));
}

#[test]
fn source_manifest_preserves_relative_diagnostic_paths_after_restart() {
    let workspace = Workspace::new();
    workspace.write(
        "diagnostic.zeo",
        "async fn work() -> i32 { return await work(); } fn main() -> i32 { return 42; }",
    );
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&workspace.0)
            .args(["build", "diagnostic.zeo", "-o", "diagnostic.exe"])
            .arg("--cache-dir")
            .arg("diagnostic-cache")
            .arg("--diagnostic-format=json")
            .output()
            .unwrap()
    };
    let cold = build();
    let restarted = build();
    assert!(!cold.status.success());
    assert!(!restarted.status.success());
    let cold: serde_json::Value = serde_json::from_slice(&cold.stderr).unwrap();
    let restarted: serde_json::Value = serde_json::from_slice(&restarted.stderr).unwrap();
    assert_eq!(cold, restarted);
    assert_eq!(
        restarted["diagnostics"][0]["primary"]["path"],
        "diagnostic.zeo"
    );

    let respelled = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&workspace.0)
        .arg("build")
        .arg(Path::new(".").join("diagnostic.zeo"))
        .args(["-o", "diagnostic.exe"])
        .arg("--cache-dir")
        .arg("diagnostic-cache")
        .arg("--diagnostic-format=json")
        .arg("--explain")
        .output()
        .unwrap();
    let explanation = String::from_utf8_lossy(&respelled.stdout);
    assert!(
        explanation.contains("load: reused checked source manifest"),
        "{explanation}"
    );
    let stderr = String::from_utf8_lossy(&respelled.stderr);
    let respelled = stderr
        .lines()
        .find_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .filter(|value| value.get("diagnostics").is_some())
        })
        .unwrap();
    assert_eq!(
        respelled["diagnostics"][0]["primary"]["path"],
        Path::new(".")
            .join("diagnostic.zeo")
            .to_string_lossy()
            .as_ref()
    );

    let human = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&workspace.0)
            .args(["build", "diagnostic.zeo", "-o", "diagnostic.exe"])
            .arg("--cache-dir")
            .arg("human-cache")
            .output()
            .unwrap()
    };
    let human_cold = human();
    let human_restarted = human();
    assert_eq!(human_cold.stderr, human_restarted.stderr);
    assert!(String::from_utf8_lossy(&human_restarted.stderr).contains("diagnostic.zeo:1:10"));
}

#[test]
fn source_manifest_anchors_directory_membership_across_cwd_changes() {
    let workspace = Workspace::new();
    workspace.write("app/main.zeo", "fn main() -> i32 { return 42; }");
    workspace.write("app/app/main.zeo", "fn main() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let build = |cwd: &Path, source: &Path, name: &str| {
        let output = workspace
            .0
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(cwd)
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(&output)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        (output, result)
    };
    build(&workspace.0, Path::new("app"), "directory-prime");
    workspace.write("app/main.zeo", "fn main() -> i32 { return 43; }");
    let (rebuilt, result) = build(
        &workspace.0.join("app"),
        Path::new("."),
        "directory-rebuilt",
    );
    let timing = String::from_utf8_lossy(&result.stderr)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(timing["counts"]["source_manifest_misses"], 1);
    assert_eq!(timing["counts"]["parser_invocations"], 1);
    assert_eq!(timing["counts"]["checker_invocations"], 1);
    assert_eq!(Command::new(rebuilt).status().unwrap().code(), Some(43));
}

#[test]
fn source_manifest_anchors_package_generated_sources_across_cwd_changes() {
    let workspace = Workspace::new();
    workspace.write(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[build-steps.generate]\ntool = 'zeo:template'\ninputs = ['template.zeo']\noutputs.generated = 'template.zeo'\n",
    );
    workspace.write(
        "app/src/main.zeo",
        "use generated as value; fn main() -> i32 { return value.answer(); }",
    );
    workspace.write("app/template.zeo", "pub fn answer() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let mut run = 0;
    let mut build = |cwd: &Path, source: &Path| {
        run += 1;
        let output = workspace
            .0
            .join(format!("generated-{run}{}", std::env::consts::EXE_SUFFIX));
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(cwd)
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(&output)
            .arg("--target")
            .arg("app")
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        (output, result)
    };
    build(&workspace.0, Path::new("app/package.toml"));
    let (_, warm) = build(&workspace.0.join("app"), Path::new("package.toml"));
    let warm_timing = String::from_utf8_lossy(&warm.stderr)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(warm_timing["counts"]["source_manifest_hits"], 1);
    assert!(warm_timing["counts"]["parser_invocations"].is_null());
    assert!(warm_timing["counts"]["checker_invocations"].is_null());
    workspace.write("app/template.zeo", "pub fn answer() -> i32 { return 43; }");
    let (rebuilt, changed) = build(&workspace.0.join("app"), Path::new("package.toml"));
    let changed_timing = String::from_utf8_lossy(&changed.stderr)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(changed_timing["counts"]["source_manifest_misses"], 1);
    assert_eq!(changed_timing["counts"]["checker_invocations"], 1);
    assert_eq!(Command::new(rebuilt).status().unwrap().code(), Some(43));
}

#[test]
fn rechecks_semantics_but_reuses_native_artifacts_across_compiler_revisions() {
    let workspace = Workspace::new();
    workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write("app/helper.zeo", "fn answer() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let compiler = Path::new(env!("CARGO_BIN_EXE_zeo"));
    let distinct_compiler = workspace
        .0
        .join(format!("zeo-distinct{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(compiler, &distinct_compiler).unwrap();
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&distinct_compiler)
        .unwrap()
        .write_all(b"\nzeo-codegen-neutral-identity-marker\n")
        .unwrap();

    let build = |compiler: &Path| {
        let output = Command::new(compiler)
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--profile")
            .arg("iteration")
            .arg("--runtime-checks")
            .arg("on")
            .arg("--explain")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };

    let cold = build(compiler);
    assert!(cold.contains("check: checked"), "{cold}");
    assert!(cold.contains("object /main.zeo: compiled"), "{cold}");
    assert_eq!(workspace.run().code(), Some(42));
    let revised = build(&distinct_compiler);
    assert!(revised.contains("check: compiler changed"), "{revised}");
    assert!(revised.contains("check: checked"), "{revised}");
    if revised.contains("reuse disabled") {
        return;
    }
    assert!(revised.contains("object /main.zeo: reused"), "{revised}");
    assert!(revised.contains("object /helper.zeo: reused"), "{revised}");
    if revised.contains("final-image cache unavailable") {
        assert!(revised.contains("link: linked"), "{revised}");
    } else {
        assert!(revised.contains("link: reused"), "{revised}");
    }
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
#[cfg(windows)]
fn invalidates_objects_when_an_observed_c_header_changes() {
    if Path::new(&configured_compiler())
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase()
        != "cl"
    {
        return;
    }
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { return 42; }");
    let stdint = std::env::split_paths(&std::env::var_os("INCLUDE").unwrap_or_default())
        .map(|path| path.join("stdint.h"))
        .find(|path| path.is_file())
        .expect("MSVC stdint.h");
    let original = format!(
        "#include \"{}\"\n",
        stdint.to_string_lossy().replace('\\', "/")
    );
    let header_text = format!(
        "{original}#undef UINT64_C\n#define UINT64_C(x) ((x##ULL) == 42 ? 42 : (x##ULL))\n"
    );
    let header = workspace.write("include/stdint.h", &header_text);
    let modified = header.metadata().unwrap().modified().unwrap();
    let include = std::env::join_paths(std::iter::once(workspace.0.join("include")).chain(
        std::env::split_paths(&std::env::var_os("INCLUDE").unwrap_or_default()),
    ))
    .unwrap();
    let build = || {
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--explain")
            .env("INCLUDE", &include)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stderr).unwrap()
    };
    build();
    assert_eq!(workspace.run().code(), Some(42));
    // A same-size header edit with its timestamp restored must invalidate objects.
    support::write(&header, header_text.replace("? 42 :", "? 41 :")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&header)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let changed = build();
    assert!(changed.contains("check: reused"), "{changed}");
    assert!(changed.contains("object /input.zeo: compiled"), "{changed}");
    assert_eq!(workspace.run().code(), Some(41));
}

#[test]
#[cfg(windows)]
fn rejects_ambient_msvc_compile_and_link_options() {
    if Path::new(&configured_compiler())
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase()
        != "cl"
    {
        return;
    }
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { return 42; }");
    for variable in ["CL", "_CL_", "LINK", "_LINK_"] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .env(variable, "/NOLOGO")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{variable} was accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(&format!("unset {variable}")), "{stderr}");
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn builds_and_runs_a_minimal_program() {
    let workspace = Workspace::new();
    let build = workspace.build(Path::new("tests/fixtures/minimal.zeo"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = workspace.run();
    assert_eq!(run.code(), Some(42));
}

#[cfg(windows)]
#[test]
fn discovers_and_reuses_msvc_from_an_ordinary_shell() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { return 42; }");
    let system = std::env::var_os("SystemRoot").expect("SystemRoot");
    let system = PathBuf::from(system);
    let path = std::env::join_paths([
        system.join("System32"),
        system.join("System32/WindowsPowerShell/v1.0"),
    ])
    .unwrap();
    let cache = workspace.0.join("toolchain-cache");
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .env("PATH", &path)
            .env("ZEO_TOOLCHAIN_CACHE_DIR", &cache)
            .env_remove("CC")
            .env_remove("INCLUDE")
            .env_remove("LIB")
            .output()
            .unwrap()
    };
    let first = build();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
    let cache_file = cache.join("msvc-x64.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cache_file).unwrap()).unwrap();
    assert!(build().status.success(), "warm cached build failed");
    saved["compiler"] = "C:\\missing\\cl.exe".into();
    std::fs::write(&cache_file, serde_json::to_vec(&saved).unwrap()).unwrap();
    let recovered = build();
    assert!(
        recovered.status.success(),
        "{}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cache_file).unwrap()).unwrap();
    assert_ne!(saved["compiler"], "C:\\missing\\cl.exe");

    let override_build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(workspace.0.join("override.exe"))
        .env("PATH", &path)
        .env("ZEO_TOOLCHAIN_CACHE_DIR", &cache)
        .env("CC", "missing-zeo-compiler")
        .output()
        .unwrap();
    assert!(!override_build.status.success());
    assert!(
        String::from_utf8_lossy(&override_build.stderr).contains("missing-zeo-compiler"),
        "{}",
        String::from_utf8_lossy(&override_build.stderr)
    );
}

#[test]
fn runs_typed_calls_bindings_and_control_flow() {
    let workspace = Workspace::new();
    let build = workspace.build(Path::new("tests/fixtures/control_flow.zeo"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = workspace.run();
    assert_eq!(run.code(), Some(42));
}

#[test]
fn rejects_typed_and_malformed_counterparts_with_source_locations() {
    for (fixture, expected) in [
        (
            "tests/fixtures/incorrect_type.zeo",
            ":2:12: error: expected i32, found bool",
        ),
        ("tests/fixtures/malformed.zeo", ":3:1: error: expected ';'"),
    ] {
        let workspace = Workspace::new();
        let build = workspace.build(Path::new(fixture));
        assert!(!build.status.success());
        let diagnostic = String::from_utf8_lossy(&build.stderr);
        assert!(
            diagnostic.contains(&format!("{fixture}{expected}")),
            "{diagnostic}"
        );
        assert!(!workspace.executable().exists());
    }
}

#[test]
fn rejects_invalid_programs_before_invoking_the_c_toolchain() {
    let cases = [
        ("fn main() -> bool { return true; }", "entry point must be"),
        ("fn other() -> i32 { return 0; }", "missing entry point"),
        (
            "fn main() -> i32 { if true { return 0; } }",
            "without returning i32",
        ),
        ("fn main() -> i32 { return missing; }", "unknown binding"),
        ("fn main() -> i32 { return missing(); }", "unknown function"),
        (
            "fn main() -> i32 { if 1 { return 0; } return 1; }",
            "expected bool, found i32",
        ),
        (
            "fn main() -> i32 { const x = true; x = false; return 0; }",
            "cannot assign to a const",
        ),
        (
            "fn main() -> i32 { var x = true; x = 1; return 0; }",
            "expected bool, found i32",
        ),
        (
            "fn main() -> i32 { const x = true; const x = false; return 0; }",
            "duplicate binding",
        ),
        (
            "fn main() -> i32 { { const x = 1; } return x; }",
            "unknown binding",
        ),
        (
            "fn main() -> i32 { const x = x; return 0; }",
            "unknown binding",
        ),
        (
            "fn main() -> i32 { break; return 0; }",
            "loop control outside a loop",
        ),
        (
            "fn main() -> i32 { continue; return 0; }",
            "loop control outside a loop",
        ),
        (
            "fn main() -> i32 { return main(true); }",
            "expected 0 arguments, found 1",
        ),
        (
            "fn f(x: bool) -> i32 { return 0; } fn main() -> i32 { return f(1); }",
            "expected bool, found i32",
        ),
        (
            "fn f(x: bool) -> void { x = false; } fn main() -> i32 { return 0; }",
            "cannot assign to a const",
        ),
        (
            "fn main() -> i32 { const main = true; return main(); }",
            "expected a function name",
        ),
        (
            "fn main() -> i32 { return 0; } fn main() -> i32 { return 1; }",
            "duplicate function",
        ),
        (
            "fn f(x: bool, x: bool) -> void {} fn main() -> i32 { return 0; }",
            "duplicate binding",
        ),
        (
            "fn main() -> i32 { return 2147483648; }",
            "outside i32 range",
        ),
        (
            "fn main() -> i32 { return -2147483649; }",
            "outside i32 range",
        ),
        (
            "fn main() -> i32 { return 0x_FF; }",
            "malformed integer literal",
        ),
        (
            "fn main() -> i32 { return 1__0; }",
            "malformed integer literal",
        ),
        (
            "fn main() -> i32 { const x = true == false == true; return 0; }",
            "comparisons cannot chain",
        ),
        (
            "fn main() -> i32 { const x = () == (); return 0; }",
            "cannot compare void",
        ),
        (
            "fn main() -> i32 { var x = true; if x = false { return 0; } return 1; }",
            "expected bool, found void",
        ),
        ("fn main() -> i32 { return; }", "expected i32, found void"),
        ("fn main() -> i32 { return 0; /*", "unterminated comment"),
        ("fn main() -> i32 { return 0;", "expected '}'"),
        (
            "fn main() -> i32 { const return = 0; return 0; }",
            "expected identifier",
        ),
        (
            "fn main() -> i32 { var x: i32; return x; }",
            "uninitialized",
        ),
        (
            "fn main() -> i32 { const x: u129 = 1; return 0; }",
            "unsupported type",
        ),
        (
            "fn main() -> i32 { return true + 2; }",
            "integer operands required",
        ),
    ];
    for (source, expected) in cases {
        let workspace = Workspace::new();
        let source = workspace.source(source);
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .env("CC", workspace.0.join("missing-compiler"))
            .env("PATH", "")
            .output()
            .unwrap();
        assert!(!build.status.success());
        let diagnostic = String::from_utf8_lossy(&build.stderr);
        assert!(diagnostic.contains(expected), "{source:?}: {diagnostic}");
        assert!(diagnostic.contains(":1:"), "{diagnostic}");
        assert!(!workspace.executable().exists());
    }
}

#[test]
fn preserves_scopes_literals_and_recursive_calls() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "\u{feff}\n/* café */\nfn main() -> i32 {\n\
        const value = 1;\n\
        { const value = 0x2a; if value != 0b10_1010 { return 2; } }\n\
        if value != 1 || -2147483648 >= 2147483647 { return 3; }\n\
        if 0o52 <= 41 || 43 < 42 || 41 > 42 { return 4; }\n\
        var pending = true; while pending && again(false) { pending = false; }\n\
        finish(); return 42; }\n\
        fn again(stop: bool) -> bool { if stop { return true; } return again(true); }\n\
        fn finish() -> void { () ; return (); }",
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn build_failure_preserves_existing_output() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { return 0; }");
    support::write(workspace.executable(), "existing output").unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", workspace.0.join("missing-compiler"))
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(!build.status.success());
    let diagnostic = String::from_utf8_lossy(&build.stderr);
    assert!(diagnostic.contains("cannot run C compiler"), "{diagnostic}");
    assert!(diagnostic.contains("CC"), "{diagnostic}");
    assert_eq!(
        std::fs::read_to_string(workspace.executable()).unwrap(),
        "existing output"
    );
}

#[test]
fn refuses_to_overwrite_the_source_file() {
    for command in ["build", "emit-c"] {
        let workspace = Workspace::new();
        let text = "fn main() -> i32 { return 0; }";
        let source = workspace.source(text);
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg(command)
            .arg(&source)
            .arg("-o")
            .arg(&source)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("output must differ"));
        assert_eq!(std::fs::read_to_string(&source).unwrap(), text);
    }
}

#[test]
fn emitted_c_can_be_compiled_independently_as_c17() {
    let workspace = Workspace::new();
    let c_file = workspace.0.join("program.c");
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["emit-c", "tests/fixtures/control_flow.zeo", "-o"])
        .arg(&c_file)
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let compiler = configured_compiler();
    let mut command = Command::new(&compiler);
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args(["/nologo", "/std:c17", "/TC", "/O2"])
            .arg(format!("/Fo{}", workspace.0.join("program.obj").display()))
            .arg(format!("/Fe{}", workspace.executable().display()));
    } else {
        command
            .args(["-std=c17", "-pedantic-errors", "-O2"])
            .arg("-o")
            .arg(workspace.executable());
    }
    let build = command.arg(c_file).output().unwrap();
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn builds_with_an_explicit_c_compiler_path() {
    let workspace = Workspace::new();
    let compiler = PathBuf::from(configured_compiler());
    let compiler = if compiler.is_file() {
        compiler.canonicalize().unwrap()
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|directory| directory.join(&compiler))
            .flat_map(|path| {
                [
                    path.clone(),
                    path.with_extension(std::env::consts::EXE_EXTENSION),
                ]
            })
            .find(|path| path.is_file())
            .expect("configured C compiler must be installed")
    };
    let source = workspace.source("fn main() -> i32 { return 42; }");
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", compiler)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn rejects_empty_cc_without_affecting_emit_c() {
    let workspace = Workspace::new();
    let source = workspace.source("fn main() -> i32 { return 0; }");
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", "")
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("CC must name a C compiler executable")
    );
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(workspace.0.join("program.c"))
        .env("CC", "")
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
}

#[test]
fn reports_both_compiler_output_streams_and_preserves_existing_output() {
    let workspace = Workspace::new();
    // This external-tool stub models a compiler rejecting a build after writing
    // diagnostics. No parser, typechecker, or code generator is mocked.
    let compiler = workspace.0.join(if cfg!(windows) {
        "failing-cc.cmd"
    } else {
        "failing-cc"
    });
    support::write(&compiler, if cfg!(windows) {
        "@echo off\r\necho compiler stdout diagnostic\r\necho compiler stderr diagnostic 1>&2\r\nexit /b 17\r\n"
    } else {
        "#!/bin/sh\necho compiler stdout diagnostic\necho compiler stderr diagnostic >&2\nexit 17\n"
    }).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&compiler, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let source = workspace.source("fn main() -> i32 { return 0; }");
    support::write(workspace.executable(), "existing output").unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", &compiler)
        .output()
        .unwrap();
    assert!(!build.status.success());
    let diagnostic = String::from_utf8_lossy(&build.stderr);
    for expected in [
        "C compiler",
        "failed",
        "17",
        "compiler stdout diagnostic",
        "compiler stderr diagnostic",
    ] {
        assert!(diagnostic.contains(expected), "{diagnostic}");
    }
    assert_eq!(
        std::fs::read_to_string(workspace.executable()).unwrap(),
        "existing output"
    );
    assert!(!std::fs::read_dir(&workspace.0).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".zeo-publish-")
    }));
}

#[test]
fn rejects_unsound_deferred_blocks_and_conflicting_assignment_rhs() {
    let prefix = "resource struct Handle { id: i32 }\nfn acquire() -> Handle { return new Handle { id: 1 }; }\nfn release(h: Handle) -> void { unsafe { std.ownership.assume_released(move h); } }\nfn consume(h: Handle) -> i32 { release(move h); return 1; }\nstruct Boxed { field: i32, handle: Handle }\nfn consume_boxed(b: Boxed) -> i32 { release(move b.handle); return 1; }\nfn mutate_arr(arr: &mut [i32; 2]) -> i32 { (*arr)[0] = 9; return 1; }\nstruct Pair { a: i32, b: i32 }\nfn mutate_pair(p: &mut Pair) -> i32 { (*p).a = 9; return 1; }\n";
    for (body, expected) in [
        (
            "fn ok_only() -> Result<i32, i32> { var n: i32; errdefer { const x = n; } return Result.Ok(0); } fn main() -> i32 { return 0; }",
            "uninitialized",
        ),
        (
            "fn ok_only() -> Result<i32, i32> { const h = acquire(); errdefer { release(move h); release(move h); } release(move h); return Result.Ok(0); } fn main() -> i32 { return 0; }",
            "moved value",
        ),
        (
            "fn ok_only() -> Result<i32, i32> { var x = 1; errdefer { const p = &x; x = 2; const y = *p; } return Result.Ok(0); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn ok_only() -> Result<i32, i32> { var x = 1; const p = &x; { errdefer { x = 2; } } return Result.Ok(*p); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn dead() -> i32 { return 0; var n: i32; defer { const x = n; } } fn main() -> i32 { return 0; }",
            "uninitialized",
        ),
        (
            "fn bad() -> void { defer { var n: i32; const x = n; } } fn main() -> i32 { return 0; }",
            "uninitialized",
        ),
        (
            "fn bad() -> void { defer { const h = acquire(); release(move h); release(move h); } } fn main() -> i32 { return 0; }",
            "moved value",
        ),
        (
            "fn bad() -> void { defer { var x = 1; const p = &x; x = 2; const y = *p; } } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn bad() -> Result<i32, i32> { errdefer { var n: i32; const x = n; } return Result.Ok(0); } fn main() -> i32 { return 0; }",
            "uninitialized",
        ),
        (
            "fn bad() -> void { var x = acquire(); x.id = consume(move x); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = new Boxed { field: 0, handle: acquire() }; x.field = consume_boxed(move x); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn bad(idx: usize) -> void { var arr = [1, 2]; arr[idx] = mutate_arr(&mut arr); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var pair = new Pair { a: 1, b: 2 }; const p = &mut pair; (*p).a = mutate_pair(&mut *p); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{prefix}{body}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
fn validates_sound_deferred_locals_errdefer_ok_moves_and_assignment_order() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
resource struct Handle { id: i32 }
fn release(h: Handle) -> void { unsafe { std.ownership.assume_released(move h); } }
fn make_ok(id: i32) -> Result<Handle, i32> {
    const h = new Handle { id: id };
    errdefer { release(move h); }
    return Result.Ok(move h);
}
struct Pair { a: i32, b: i32 }
fn bump(value: &mut i32) -> i32 { *value = *value + 5; return *value; }
fn next_index(idx: &mut usize) -> i32 { *idx = 1; return 30; }
fn ok_val() -> Result<i32, i32> { return Result.Ok(2); }
fn assign_try() -> Result<i32, i32> {
    var x = 0;
    errdefer { x = 99; }
    x = try ok_val();
    return Result.Ok(x);
}
fn main() -> i32 {
    var total = 0;
    {
        defer {
            var local: i32;
            local = 4;
            const p = &local;
            total = total + *p;
            const h = new Handle { id: 1 };
            release(move h);
        }
    }
    match make_ok(1) {
        Result.Ok(h) => { total = total + h.id; release(move h); }
        Result.Err(_) => { return 100; }
    }
    var pair = new Pair { a: 0, b: 0 };
    pair.a = bump(&mut pair.b);
    var arr = [0, 0];
    var idx: usize = 0;
    arr[idx] = next_index(&mut idx);
    match assign_try() {
        Result.Ok(v) => { total = total + v; }
        Result.Err(_) => { return 101; }
    }
    return total + pair.a + arr[1];
}
"#,
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn releases_composite_resource_structs_and_non_literal_errdefer_returns() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
resource struct Inner { id: i32 }
fn release_inner(inner: Inner) -> i32 {
    const id = inner.id;
    unsafe { std.ownership.assume_released(move inner); }
    return id;
}
resource struct Wrapper {
    first: Inner,
    second: Inner,
    tag: i32,
}
fn close_wrapper(w: Wrapper) -> i32 {
    return release_inner(move w.first) + release_inner(move w.second) + w.tag;
}
resource struct Outer {
    wrapper: Wrapper,
    extra: Inner,
}
fn close_outer(o: Outer) -> i32 {
    return release_inner(move o.wrapper.first)
        + release_inner(move o.wrapper.second)
        + release_inner(move o.extra)
        + o.wrapper.tag;
}
fn helper(fail: bool) -> Result<i32, i32> {
    if fail { return Result.Err(7); }
    return Result.Ok(10);
}
fn forward(fail: bool, err_count: &mut i32) -> Result<i32, i32> {
    errdefer { *err_count = *err_count + 1; }
    return helper(fail);
}
fn checked_ok(fail: bool) -> Result<i32, i32> {
    const h = new Inner { id: 5 };
    errdefer { _ = release_inner(move h); }
    const v = try helper(fail);
    return Result.Ok(v + release_inner(move h));
}
fn main() -> i32 {
    var err_count = 0;
    var ok_val = 0;
    match forward(false, &mut err_count) {
        Result.Ok(v) => { ok_val = v; }
        Result.Err(_) => { return 100; }
    }
    if err_count != 0 { return 101; }
    match forward(true, &mut err_count) {
        Result.Ok(_) => { return 102; }
        Result.Err(code) => { ok_val = ok_val + code; }
    }
    if err_count != 1 { return 103; }
    match checked_ok(true) {
        Result.Err(_) => {}
        Result.Ok(_) => { return 104; }
    }
    var checked = 0;
    match checked_ok(false) {
        Result.Ok(v) => { checked = v; }
        Result.Err(_) => { return 105; }
    }
    const w = new Wrapper {
        first: new Inner { id: 3 },
        second: new Inner { id: 4 },
        tag: 2,
    };
    const o = new Outer {
        wrapper: new Wrapper {
            first: new Inner { id: 5 },
            second: new Inner { id: 6 },
            tag: 7,
        },
        extra: new Inner { id: 8 },
    };
    return close_wrapper(move w) + close_outer(move o) + ok_val + checked - 25;
}
"#,
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
}

#[test]
fn rejects_incomplete_composite_resource_release_and_split_errdefer_return() {
    let prefix = "resource struct Inner { id: i32 }\nfn release_inner(inner: Inner) -> void { unsafe { std.ownership.assume_released(move inner); } }\nresource struct Pair { a: Inner, b: Inner }\nfn helper() -> Result<i32, i32> { return Result.Ok(1); }\n";
    for (body, expected) in [
        (
            "fn bad(p: Pair) -> void { release_inner(move p.a); } fn main() -> i32 { return 0; }",
            "unreleased resource owner",
        ),
        (
            "fn bad(p: Pair) -> void { release_inner(move p.a); unsafe { std.ownership.assume_released(move p); } } fn main() -> i32 { return 0; }",
            "moved value",
        ),
        (
            "fn bad() -> Result<i32, i32> { const h = new Inner { id: 1 }; errdefer release_inner(move h); return helper(); } fn main() -> i32 { return 0; }",
            "unbranched Result",
        ),
        (
            "fn bad() -> Result<i32, i32> { const h = new Inner { id: 1 }; errdefer release_inner(move h); release_inner(move h); return helper(); } fn main() -> i32 { return 0; }",
            "unbranched Result",
        ),
    ] {
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{prefix}{body}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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

    let workspace = Workspace::new();
    workspace.write(
        "app/lib/wrapper.zeo",
        "pub resource struct Inner { pub id: i32 }\npub resource struct Wrapper { pub inner: Inner }\npub fn release_inner(i: Inner) -> void { unsafe { std.ownership.assume_released(move i); } }\npub fn make() -> Wrapper { return new Wrapper { inner: new Inner { id: 1 } }; }\n",
    );
    let source = workspace.write(
        "app/main.zeo",
        "use lib;\nfn main() -> i32 { const w = lib.make(); lib.release_inner(move w.inner); return 0; }\n",
    );
    let build = workspace.build(&source);
    let diagnostic = String::from_utf8_lossy(&build.stderr);
    assert!(
        !build.status.success()
            && diagnostic.contains("designated resource must be transferred whole"),
        "{diagnostic}"
    );
}

#[test]
fn preserves_exact_ieee_bits_in_static_float_initializers() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
struct StaticFloats {
    neg_zero32: f32,
    neg_zero64: f64,
    subnormal32: f32,
    subnormal64: f64,
    exact64: f64,
}
static FLOATS: StaticFloats = new StaticFloats {
    neg_zero32: -0.0,
    neg_zero64: -0.0,
    subnormal32: std.num.from_bits(f32, 0x0000_0001),
    subnormal64: std.num.from_bits(f64, 0x0000_0000_0000_0001),
    exact64: std.num.from_bits(f64, 0x3ff0_0000_0000_0001),
};
fn main() -> i32 {
    if std.num.to_bits(FLOATS.neg_zero32) != 0x8000_0000 { return 1; }
    if std.num.to_bits(FLOATS.neg_zero64) != 0x8000_0000_0000_0000 { return 2; }
    if std.num.to_bits(FLOATS.subnormal32) != 0x0000_0001 { return 3; }
    if std.num.to_bits(FLOATS.subnormal64) != 0x0000_0000_0000_0001 { return 4; }
    if std.num.to_bits(FLOATS.exact64) != 0x3ff0_0000_0000_0001 { return 5; }
    return 0;
}
"#,
    );
    let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(workspace.0.join("out.c"))
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let c_code = std::fs::read_to_string(workspace.0.join("out.c")).unwrap();
    assert!(
        c_code.contains("-0x0p+0f") && c_code.contains("-0x0p+0"),
        "expected bit-preserving hex floats in C:\n{c_code}"
    );
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(0));
}

#[test]
fn rebinds_local_references_and_views_across_control_flow() {
    let workspace = Workspace::new();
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
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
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
        let workspace = Workspace::new();
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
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
    let build = workspace.build(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run().code(), Some(42));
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
        let workspace = Workspace::new();
        let source = workspace.source(&format!("use std; {body} fn main() -> i32 {{ return 0; }}"));
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
