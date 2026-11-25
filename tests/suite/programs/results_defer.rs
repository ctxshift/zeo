use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn map_err_ignores_empty_exclusive_arrays_on_native_and_direct_wasm() {
    let ws = Workspace::new("zeo-map-err-empty-exclusive-array");
    let source = r"
struct View<'a> {
    shared: Slice<'a>,
    exclusive: [SliceMut<'a>; LENGTH],
}
fn mixed<'a>(buffer: &'a mut Buffer, ok: bool) -> Result<View<'a>, SliceMut<'a>> {
    if ok { return Result.Ok(View { SUCCESS }); }
    return Result.Err(intrinsic.mem.slice_mut(move buffer));
}
fn consume_mut(error: SliceMut) -> i32 {
    return intrinsic.num.assert_exact(i32, error[0]);
}
export C fn exercise() -> i32 {
    var bytes: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut bytes);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 42);
    defer intrinsic.mem.release(move buffer);
    const mapped = mixed(&mut buffer, true).map_err(consume_mut);
    const other = intrinsic.mem.slice(&buffer);
    const observed = intrinsic.num.assert_exact(i32, other[0]);
    match move mapped {
        Result.Ok(view) => { if view.shared[0] == 42 { return observed; } }
        Result.Err(error) => {}
    }
    return 1;
}
";
    let nonempty = source.replace("LENGTH", "1").replace(
        "SUCCESS",
        r#"shared: b"*", exclusive: [intrinsic.mem.slice_mut(move buffer)]"#,
    );
    let native_source = |program| format!("{program}\nfn main() -> i32 {{ return exercise(); }}");
    let output = common::zeo_bin()
        .arg("check")
        .arg(ws.source(&native_source(&nonempty)))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("access conflicts with a live borrow"),
        "{stderr}"
    );
    assert!(
        stderr.contains("const other = intrinsic.mem.slice(&buffer);"),
        "{stderr}"
    );

    let empty = source.replace("LENGTH", "0").replace(
        "SUCCESS",
        "shared: intrinsic.mem.slice(&*buffer), exclusive: []",
    );
    let native = ws.source(&native_source(&empty));
    let output = ws.build_program(&native);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));

    let wasm = ws.join("program.wasm");
    let output = common::zeo_bin()
        .arg("build")
        .arg(ws.source(&empty))
        .arg("-o")
        .arg(&wasm)
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
            "--backend",
            "direct-wasm",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &std::fs::read(wasm).unwrap()[..]).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let exercise = instance
        .get_typed_func::<(), i32>(&store, "exercise")
        .unwrap();
    assert_eq!(exercise.call(&mut store, ()).unwrap(), 42);
}

#[test]
fn map_err_releases_consumed_exclusivity_when_the_error_owner_has_no_borrow() {
    let ws = Workspace::new("zeo-map-err-ticket");
    let source = r"
resource struct Ticket { value: i32 }
fn release(ticket: Ticket) -> void {
    unsafe { intrinsic.ownership.assume_released(move ticket); }
}
fn mixed<'a>(buffer: &'a mut Buffer, ok: bool) -> Result<Slice<'a>, SliceMut<'a>> {
    if ok { return Result.Ok(intrinsic.mem.slice(&*buffer)); }
    return Result.Err(intrinsic.mem.slice_mut(move buffer));
}
fn make_ticket(error: SliceMut) -> Ticket {
    return Ticket { value: intrinsic.num.assert_exact(i32, error[0]) };
}
fn exercise(ok: bool) -> i32 {
    var bytes: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut bytes);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 42);
    defer intrinsic.mem.release(move buffer);
    const mapped = mixed(&mut buffer, ok).map_err(make_ticket);
    const other = ACCESS;
    const observed = intrinsic.num.assert_exact(i32, other[0]);
    match move mapped {
        Result.Ok(view) => { if view[0] == 42 { return observed; } }
        Result.Err(ticket) => {
            defer release(move ticket);
            if ticket.value == 42 { return observed; }
        }
    }
    return 1;
}
fn main() -> i32 {
    if exercise(true) != 42 { return 1; }
    return exercise(false);
}
";
    let mutable_access = "intrinsic.mem.slice_mut(&mut buffer)";
    let path = ws.source(&source.replace("ACCESS", mutable_access));
    let output = common::zeo_bin().arg("check").arg(path).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("access conflicts with a live borrow"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("const other = {mutable_access};")),
        "{stderr}"
    );

    let path = ws.source(&source.replace("ACCESS", "intrinsic.mem.slice(&buffer)"));
    let output = ws.build_program(&path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));
}

#[test]
fn borrowed_resource_owners_retain_exclusivity_through_calls_and_map_err() {
    let ws = Workspace::new("zeo-map-err-borrowed-owner");
    let source = r"
resource struct Frame<'a> { lease: Slice<'a> }
fn frame<'a>(buffer: &'a mut Buffer) -> Frame<'a> {
    return Frame { lease: intrinsic.mem.slice(&*buffer) };
}
fn fallible<'a>(buffer: &'a mut Buffer) -> Result<Frame<'a>, i32> {
    return Result.Ok(frame(move buffer));
}
fn pass(error: i32) -> i32 { return error; }
fn release(value: Frame) -> void {
    unsafe { intrinsic.ownership.assume_released(move value); }
}
fn main() -> i32 {
    var bytes: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut bytes);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 42);
    defer intrinsic.mem.release(move buffer);
    const owner = CREATE;
    const other = intrinsic.mem.slice(&buffer);
    FINISH
    return intrinsic.num.assert_exact(i32, other[0]);
}
";
    for (create, finish) in [
        ("frame(&mut buffer)", "release(move owner);"),
        (
            "fallible(&mut buffer).map_err(pass)",
            "match move owner { Result.Ok(value) => { release(move value); } Result.Err(error) => {} }",
        ),
    ] {
        let path = ws.source(&source.replace("CREATE", create).replace("FINISH", finish));
        let output = common::zeo_bin().arg("check").arg(path).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{create}");
        assert!(
            stderr.contains("access conflicts with a live borrow"),
            "{stderr}"
        );
        assert!(
            stderr.contains("const other = intrinsic.mem.slice(&buffer);"),
            "{stderr}"
        );
    }
}

#[test]
fn map_err_keeps_only_the_borrow_permissions_of_the_mapped_result() {
    let ws = Workspace::new("zeo-map-err-slice-loans");
    let source = r"
fn mixed<'a>(buffer: &'a mut Buffer, ok: bool) -> Result<Slice<'a>, SliceMut<'a>> {
    if ok { return Result.Ok(intrinsic.mem.slice(&*buffer)); }
    return Result.Err(intrinsic.mem.slice_mut(move buffer));
}
fn exclusive<'a>(buffer: &'a mut Buffer) -> Result<SliceMut<'a>, i32> {
    return Result.Ok(intrinsic.mem.slice_mut(move buffer));
}
fn consume_mut(error: SliceMut) -> i32 { return intrinsic.num.assert_exact(i32, error[0]); }
fn map_i32(error: i32) -> i32 { return error; }
fn main() -> i32 {
    var bytes: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut bytes);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 42);
    defer intrinsic.mem.release(move buffer);
    const mapped = MAPPED;
    const other = OTHER;
    const observed = intrinsic.num.assert_exact(i32, other[0]);
    match move mapped {
        Result.Ok(view) => {
            if view[0] == 42 { return observed; }
        }
        Result.Err(error) => {}
    }
    return 1;
}
";
    let shared = "mixed(&mut buffer, true).map_err(consume_mut)";
    let read = "intrinsic.mem.slice(&buffer)";
    for (mapped, other) in [
        (shared, "intrinsic.mem.slice_mut(&mut buffer)"),
        ("exclusive(&mut buffer).map_err(map_i32)", read),
    ] {
        let path = ws.source(&source.replace("MAPPED", mapped).replace("OTHER", other));
        let output = common::zeo_bin().arg("check").arg(path).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{mapped}; {other}");
        assert!(
            stderr.contains("access conflicts with a live borrow"),
            "{stderr}"
        );
        assert!(
            stderr.contains(&format!("const other = {other};")),
            "{stderr}"
        );
    }
    let path = ws.source(&source.replace("MAPPED", shared).replace("OTHER", read));
    let output = ws.build_program(&path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));
}

#[test]
fn map_err_uses_the_replacement_error_lifetime() {
    let ws = Workspace::new("zeo-map-err-lifetime");
    let source = r#"
fn wrapped<'a>(view: Text<'a>) -> Result<i32, Text<'a>> { return Result.Err(view); }
fn to_static<'a>(error: Text<'a>) -> Text<'static> { return "replacement"; }
fn pass_through<'a>(error: Text<'a>) -> Text<'a> { return error; }
fn mapped() -> Result<i32, Text<'static>> {
    const bytes: [u8; 1] = [65];
    match intrinsic.text.validate(&bytes) {
        Result.Ok(view) => { return wrapped(view).map_err(MAPPER); }
        Result.Err(error) => { return Result.Err("invalid"); }
    }
}
fn main() -> i32 {
    match mapped() {
        Result.Err(text) => { if intrinsic.text.equals(text, "replacement") { return 42; } }
        Result.Ok(value) => {}
    }
    return 1;
}
"#;
    let path = ws.source(&source.replace("MAPPER", "pass_through"));
    let output = common::zeo_bin().arg("check").arg(path).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("returned borrow is not justified"),
        "{stderr}"
    );
    let path = ws.source(&source.replace("MAPPER", "to_static"));
    let output = ws.build_program(&path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));
}

#[test]
fn map_err_resolves_imported_mapper_and_transfers_owners() {
    let ws = Workspace::new("zeo-map-err");
    ws.write_file(
        "app/helper/helper.zeo",
        "pub fn map_err(code: i32) -> u8 { return intrinsic.num.assert_exact(u8, code + 2); }",
    );
    ws.write_file(
        "app/main.zeo",
        r#"
use helper;
resource struct Ticket { number: i32 }
fn release(ticket: Ticket) -> void {
    unsafe { intrinsic.ownership.assume_released(move ticket); }
}
fn ticket(ok: bool) -> Result<Ticket, i32> {
    if ok { return Result.Ok(Ticket { number: 42 }); }
    return Result.Err(40);
}
fn work(ok: bool) -> Result<i32, u8> {
    const pending = ticket(ok);
    const owner = try (move pending).map_err(helper.map_err);
    defer release(move owner);
    return Result.Ok(owner.number);
}
fn borrow_error<'a>(input: Text<'a>) -> Result<i32, Text<'a>> {
    return Result.Err(input);
}
fn keep_error<'a>(error: Text<'a>) -> Slice<'a> { return intrinsic.text.bytes(error); }
struct Custom { zero: i32 }
impl Custom {
    fn map_err(self: &Self, x: i32) -> i32 { return self.zero + x; }
}
fn main() -> i32 {
    match borrow_error("error").map_err(keep_error) {
        Result.Err(error) => { if error[0] != b'e' { return 4; } }
        _ => { return 5; }
    }
    match work(false) {
        Result.Err(code) => { if code != 42 { return 1; } }
        _ => { return 2; }
    }
    match work(true) {
        Result.Ok(code) => {
            const custom = Custom { zero: 0 };
            return custom.map_err(code);
        }
        _ => { return 3; }
    }
}
"#,
    );
    let output = ws.build_program(&ws.join("app"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));
}

#[test]
fn map_err_rejects_invalid_mappers_and_unhandled_results() {
    let ws = Workspace::new("zeo-map-err-invalid");
    for (body, message) in [
        ("operation().map_err(convert);", "Result must be handled"),
        ("_ = operation().map_err();", "expects one mapper"),
        (
            "_ = operation().map_err(no_args);",
            "one argument of type i32",
        ),
        (
            "_ = operation().map_err(wrong_type);",
            "one argument of type i32",
        ),
        (
            "const result: Result<i32, u32> = operation().map_err(wrong_return); _ = result;",
            "expected Result",
        ),
        ("_ = operation().map_err(background);", "synchronous mapper"),
        (
            "_ = operation().map_err(foreign);",
            "requires an unsafe block",
        ),
        (
            "const convert = 1; _ = operation().map_err(convert);",
            "visible function name",
        ),
        (
            "const number = 0; _ = number.map_err(convert);",
            "no visible method 'map_err'",
        ),
        (
            "_ = intrinsic.comptime.eval(at_compile_time());",
            "comptime",
        ),
    ] {
        let path = ws.source(&format!(r"
fn operation() -> Result<i32, i32> {{ return Result.Err(1); }}
fn convert(error: i32) -> u32 {{ return 1; }}
fn no_args() -> u32 {{ return 1; }}
fn wrong_type(error: u32) -> u32 {{ return 1; }}
fn wrong_return(error: i32) -> i32 {{ return 1; }}
async fn background(error: i32) -> u32 {{ return 1; }}
extern C fn foreign(error: i32) -> u32;
fn at_compile_time() -> i32 {{
    match operation().map_err(convert) {{ Result.Ok(value) => return value, Result.Err(code) => return 0, }}
}}
fn check_test() -> Result<i32, u32> {{ {body} return Result.Ok(0); }}
fn main() -> i32 {{ return 0; }}
"));
        let output = common::zeo_bin().arg("check").arg(path).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{body}");
        assert!(stderr.contains(message), "{body}: {stderr}");
    }
}

#[test]
fn runs_result_cleanup_on_every_structured_exit() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(r"
fn fail() -> Result<void, i32> { return Result.Err(7); }
fn work(propagate: bool) -> Result<i32, i32> {
    var order = 0;
    defer { if order != 321 { intrinsic.num.assert_exact(i8, 1000); } }
    errdefer { order = order * 10 + 1; }
    defer { order = order * 10 + 2; }
    {
        errdefer { order = order * 10 + 3; }
        if propagate { try fail(); }
        return Result.Err(7);
    }
}
fn success() -> Result<void, i32> {
    errdefer { intrinsic.num.assert_exact(i8, 1000); }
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
    return Result.Err(Both { operation: operation, cleanup: cleanup });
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
");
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
        r"
fn main() -> i32 {
    defer { intrinsic.num.assert_exact(i8, 1000); }
    var zero = 0;
    return 1 / zero;
}
",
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
        r"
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
        r"{prefix}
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
"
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
    let prefix = "resource struct Handle { id: i32 }\nfn acquire() -> Handle { return Handle { id: 1 }; }\nfn release(h: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move h); } }\nfn consume(h: Handle) -> i32 { release(move h); return 1; }\nstruct Boxed { field: i32, handle: Handle }\nfn consume_boxed(b: Boxed) -> i32 { release(move b.handle); return 1; }\nfn mutate_arr(arr: &mut [i32; 2]) -> i32 { (*arr)[0] = 9; return 1; }\nstruct Pair { a: i32, b: i32 }\nfn mutate_pair(p: &mut Pair) -> i32 { (*p).a = 9; return 1; }\n";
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
            "fn bad() -> void { var x = Boxed { field: 0, handle: acquire() }; x.field = consume_boxed(move x); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn bad(idx: usize) -> void { var arr = [1, 2]; arr[idx] = mutate_arr(&mut arr); } fn main() -> i32 { return 0; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var pair = Pair { a: 1, b: 2 }; const p = &mut pair; (*p).a = mutate_pair(&mut *p); } fn main() -> i32 { return 0; }",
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
        r"
resource struct Handle { id: i32 }
fn release(h: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move h); } }
fn make_ok(id: i32) -> Result<Handle, i32> {
    const h = Handle { id: id };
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
            const h = Handle { id: 1 };
            release(move h);
        }
    }
    match make_ok(1) {
        Result.Ok(h) => { total = total + h.id; release(move h); }
        Result.Err(_) => { return 100; }
    }
    var pair = Pair { a: 0, b: 0 };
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
fn releases_composite_resource_structs_and_non_literal_errdefer_returns() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
resource struct Inner { id: i32 }
fn release_inner(inner: Inner) -> i32 {
    const id = inner.id;
    unsafe { intrinsic.ownership.assume_released(move inner); }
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
    const h = Inner { id: 5 };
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
    const w = Wrapper {
        first: Inner { id: 3 },
        second: Inner { id: 4 },
        tag: 2,
    };
    const o = Outer {
        wrapper: Wrapper {
            first: Inner { id: 5 },
            second: Inner { id: 6 },
            tag: 7,
        },
        extra: Inner { id: 8 },
    };
    return close_wrapper(move w) + close_outer(move o) + ok_val + checked - 25;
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
fn rejects_incomplete_composite_resource_release_and_split_errdefer_return() {
    let prefix = "resource struct Inner { id: i32 }\nfn release_inner(inner: Inner) -> void { unsafe { intrinsic.ownership.assume_released(move inner); } }\nresource struct Pair { a: Inner, b: Inner }\nfn helper() -> Result<i32, i32> { return Result.Ok(1); }\n";
    for (body, expected) in [
        (
            "fn bad(p: Pair) -> void { release_inner(move p.a); } fn main() -> i32 { return 0; }",
            "unreleased resource owner",
        ),
        (
            "fn bad(p: Pair) -> void { release_inner(move p.a); unsafe { intrinsic.ownership.assume_released(move p); } } fn main() -> i32 { return 0; }",
            "moved value",
        ),
        (
            "fn bad() -> Result<i32, i32> { const h = Inner { id: 1 }; errdefer release_inner(move h); return helper(); } fn main() -> i32 { return 0; }",
            "unbranched Result",
        ),
        (
            "fn bad() -> Result<i32, i32> { const h = Inner { id: 1 }; errdefer release_inner(move h); release_inner(move h); return helper(); } fn main() -> i32 { return 0; }",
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
        "pub resource struct Inner { pub id: i32 }\npub resource struct Wrapper { pub inner: Inner }\npub fn release_inner(i: Inner) -> void { unsafe { intrinsic.ownership.assume_released(move i); } }\npub fn make() -> Wrapper { return Wrapper { inner: Inner { id: 1 } }; }\n",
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
