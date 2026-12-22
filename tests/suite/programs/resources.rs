use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn executes_resource_transfer_with_runtime_c_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
resource struct Handle { id: i32 }
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { intrinsic.ownership.assume_released(move handle); }
    return id;
}
fn work(fail: bool) -> Result<Handle, i32> {
    var released = 0;
    defer {
        if fail { if released != 42 { intrinsic.num.assert_exact(i8, 1000); } }
        else { if released != 0 { intrinsic.num.assert_exact(i8, 1000); } }
    }
    const handle = Handle { id: 42 };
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
",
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
            let compile = super::compile_float_driver(&workspace, &driver, optimized);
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
        r"
resource struct Handle { id: i32 }
struct Pair { first: Handle, second: Handle }
fn acquire(id: i32) -> Handle { return Handle { id: id }; }
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { intrinsic.ownership.assume_released(move handle); }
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
        const pair = Pair { first: acquire(1), second: transfer(acquire(2)) };
        defer { order = order * 10 + release(move pair.first); }
        defer { order = order * 10 + release(move pair.second); }
        if pair.first.id != 1 || pair.second.id != 2 { return 1; }
    }
    const intentionally_leaked = acquire(3);
    intrinsic.ownership.leak(move intentionally_leaked);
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
",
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
    let source = workspace.source(r"
resource struct Handle { id: i32 }
struct Pair { first: Handle, second: Handle }
struct Retry { code: i32, handle: Handle }
fn acquire(id: i32, fail: bool) -> Result<Handle, i32> {
    if fail { return Result.Err(id); }
    return Result.Ok(Handle { id: id });
}
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { intrinsic.ownership.assume_released(move handle); }
    return id;
}
fn prepare(fail_second: bool) -> Result<Pair, i32> {
    var order = 0;
    defer {
        if fail_second { if order != 1 { intrinsic.num.assert_exact(i8, 1000); } }
        else { if order != 0 { intrinsic.num.assert_exact(i8, 1000); } }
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
    if fail { return Result.Err(Retry { code: 7, handle: move handle }); }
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
");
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
    let prefix = "resource struct Handle { id: i32 } struct Pair { a: Handle, b: Handle } fn acquire() -> Handle { return Handle { id: 1 }; } fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } } fn fail() -> Result<void,i32> { return Result.Err(7); } ";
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
            "fn main() -> i32 { const pair = Pair { a: acquire(), b: acquire() }; release(move pair.a); release(move pair.b); return pair.a.id; }",
            "moved value",
        ),
        (
            "fn main() -> i32 { const h = acquire(); const borrowed = &h; release(move h); return (*borrowed).id; }",
            "live borrow",
        ),
        (
            "fn main() -> i32 { const h = acquire(); intrinsic.ownership.assume_released(move h); return 0; }",
            "requires an unsafe block",
        ),
        (
            "fn main() -> i32 { const h = acquire(); const copies = [move h; 2]; intrinsic.ownership.leak(move copies); return 0; }",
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
fn loose_intrinsics_respect_bindings_and_resource_flow() {
    let workspace = Workspace::new("loose-intrinsics");
    let source = workspace.0.join("main.zeo");
    let check = |program: &str, valid: bool| {
        std::fs::write(&source, program).unwrap();
        let output = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(i32::from(!valid)),
            "{program}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let release = r"
use intrinsic;
resource struct R { x: i32 }
fn close(v: R) -> void { unsafe { intrinsic.ownership.assume_released(move v); } }
fn main() -> i32 { close(R { x: 1 }); return 42; }
";
    check(release, true);
    check(&release.replace("use intrinsic;", ""), false);
    check(
        &release.replace("unsafe", "const intrinsic = 5; unsafe"),
        false,
    );
    check(&release.replace("unsafe", ""), false);
    check(
        &release.replace("move v);", "move v); intrinsic.ownership.leak(move v);"),
        false,
    );
    for (import, name) in [
        ("intrinsic as i", "i.ownership"),
        ("intrinsic.ownership", "ownership"),
        ("intrinsic.ownership as own", "own"),
    ] {
        let code = release
            .replace("intrinsic.ownership.", &format!("{name}."))
            .replace("use intrinsic;", &format!("use {import};"));
        check(&code, true);
        check(&code.replace("unsafe", ""), false);
    }
    let fixed = r#"
use intrinsic;
fn main() -> i32 {
    var storage: [u8; 64] = [0; 64];
    var alloc = intrinsic.mem.fixed(&mut storage);
    intrinsic.ownership.leak(move alloc);
    return if intrinsic.text.len("hi") == 2 { 42 } else { 1 };
}
"#;
    check(fixed, true);
    let aliases = fixed
        .replace("intrinsic.mem.", "storage_api.")
        .replace("intrinsic.text.", "strings.")
        .replace(
            "use intrinsic;",
            "use intrinsic; use intrinsic.mem as storage_api; use intrinsic.text as strings;",
        );
    check(&aliases, true);
    let image = workspace
        .0
        .join(format!("example{}", std::env::consts::EXE_SUFFIX));
    let build = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&image)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(Command::new(image).status().unwrap().code(), Some(42));
    check(&fixed.replace("&mut storage", "42"), false);
    check(&fixed.replace("\"hi\"", "42"), false);
}
