use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn runs_result_cleanup_on_every_structured_exit() {
    let workspace = Workspace::new("zeo-programs");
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
            let build = common::zeo_bin()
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
            assert_eq!(workspace.run_exe().code(), Some(42), "{profile} / {checks}");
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
fn panic_terminates_without_running_deferred_cleanup() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn main() -> i32 {
    defer { std.num.assert_exact(i8, 1000); }
    var zero = 0;
    return 1 / zero;
}
"#,
    );
    let build = workspace.build_program(&source);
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
    let workspace = Workspace::new("zeo-programs");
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
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_unhandled_result_bindings() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn failure() -> Result<i32, i32> { return Result.Err(7); } fn main() -> i32 { const ignored = failure(); return 0; }");
    let emit = common::zeo_bin()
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
            !emit.status.success() && diagnostic.contains("unhandled Result"),
            "{body}: {diagnostic}"
        );
    }
    let workspace = Workspace::new("zeo-programs");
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
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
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
fn validates_sound_deferred_locals_errdefer_ok_moves_and_assignment_order() {
    let workspace = Workspace::new("zeo-programs");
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
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn releases_composite_resource_structs_and_non_literal_errdefer_returns() {
    let workspace = Workspace::new("zeo-programs");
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
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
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

    let workspace = Workspace::new("zeo-programs");
    workspace.write_file(
        "app/lib/wrapper.zeo",
        "pub resource struct Inner { pub id: i32 }\npub resource struct Wrapper { pub inner: Inner }\npub fn release_inner(i: Inner) -> void { unsafe { std.ownership.assume_released(move i); } }\npub fn make() -> Wrapper { return new Wrapper { inner: new Inner { id: 1 } }; }\n",
    );
    let source = workspace.write_file(
        "app/main.zeo",
        "use lib;\nfn main() -> i32 { const w = lib.make(); lib.release_inner(move w.inner); return 0; }\n",
    );
    let build = workspace.build_program(&source);
    let diagnostic = String::from_utf8_lossy(&build.stderr);
    assert!(
        !build.status.success()
            && diagnostic.contains("designated resource must be transferred whole"),
        "{diagnostic}"
    );
}
