use crate::common;
use common::Workspace;
#[test]
fn executes_explicit_shared_exclusive_and_owned_captures() {
    let work = Workspace::new("zeo-closures");
    let source = include_str!("../../examples/closures.zeo");
    work.run_program(source);
    let output = work.program_command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(work.0.join("output.c")).unwrap();
    assert!(!c.contains("malloc("));
    assert!(!c.contains("zeo_fixed_allocate("));
    assert!(!c.contains("(*zeo_closure"));
}
#[test]
fn rejects_capture_escapes_copies_conflicts_and_missing_cleanup() {
    let prefix = "fn read(x: &i32) -> i32 { return *x; } fn write(x: &mut i32) -> i32 { *x = 42; return *x; } resource struct File { id: i32 } fn close(f: File) -> i32 {const id = f.id; unsafe {intrinsic.ownership.assume_released(move f);} return id;}";
    let cases = [
        (
            "fn main() -> i32 {var x=42; const c=closure [&x] read; x=1; return intrinsic.closure.call(c);}",
            "borrow",
        ),
        (
            "fn main() -> i32 {var x=42; const c=closure [&mut x] write; const other=c; return intrinsic.closure.call(move other);}",
            "move",
        ),
        (
            "fn main() -> i32 {const f=File{id:42}; const c=closure [move f] close; return 42;}",
            "resource",
        ),
        (
            "fn main() -> i32 {const f=File{id:42}; const c=closure [move f] close; return intrinsic.closure.call(c);}",
            "move",
        ),
        (
            "fn bad<'a>(input: &'a i32) -> Closure<'a, read, 1> {const local=42; return closure [&local] read;} fn main()->i32{return 42;}",
            "returned borrow",
        ),
        (
            "fn main() -> i32 {const x=42; const c=closure [x] read; return intrinsic.closure.call(c);}",
            "explicit",
        ),
        (
            "fn main() -> i32 {const c=closure [] read; return intrinsic.closure.call(c);}",
            "argument count",
        ),
        (
            "fn main() -> i32 {const f=File{id:42}; const c=closure [move f] close; intrinsic.closure.call(move c); return intrinsic.closure.call(move c);}",
            "moved",
        ),
    ];
    for (body, expected) in cases {
        let output =
            Workspace::new("zeo-closures").program_command(&format!("{prefix} {body}"), false);
        let error = String::from_utf8_lossy(&output.stderr);
        let diagnostics = error
            .lines()
            .filter(|line| line.contains(": error:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !output.status.success() && diagnostics.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn retains_capture_borrows_while_evaluating_call_arguments() {
    let source = "fn add(x: &i32, y: i32) -> i32 { return *x + y; } fn change(x: &mut i32) -> i32 {*x=0; return 2;} fn main() -> i32 {var x=40; const c=closure [&x] add; return intrinsic.closure.call(c, change(&mut x));}";
    let output = Workspace::new("zeo-closures").program_command(source, false);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("access conflicts with a live borrow")
    );
}

#[test]
fn closes_owned_captures_on_success_and_error_exits() {
    Workspace::new("zeo-closures").run_program(r"
        resource struct Token { id: i32 }
        fn release(value: Token) -> void { unsafe {intrinsic.ownership.assume_released(move value);} }
        fn attempt(fail: bool) -> Result<i32, i32> {
            const token = Token { id: 42 };
            const cleanup = closure [move token] release;
            defer intrinsic.closure.call(move cleanup);
            if fail { return Result.Err(42); }
            return Result.Ok(42);
        }
        fn main() -> i32 {
            match attempt(true) {Result.Ok(value)=>{return 1;} Result.Err(error)=>{if error!=42{return 2;}}}
            match attempt(false) {Result.Ok(value)=>{return value;} Result.Err(error)=>{return 3;}}
        }
    ");
}

#[test]
fn resolves_closure_types_across_modules_and_rejects_recursive_signatures() {
    let work = Workspace::new("zeo-closures");
    std::fs::create_dir(work.0.join("api")).unwrap();
    common::write_source(work.0.join("api/api.zeo"), "pub fn add(x:&i32,y:i32)->i32{return *x+y;} private fn hidden(x:&i32,y:i32)->i32{return *x+y;} pub fn private_body<'a>(x:&'a i32)->Closure<'a,hidden,1>{return closure [move x] hidden;} pub fn make<'a>(x:&'a i32)->Closure<'a,add,1>{return closure [move x] add;}").unwrap();
    work.run_program("use api; fn main()->i32{const x=40; const c:Closure<api.add,1> =api.make(&x); if intrinsic.closure.call(c,2)!=42{return 1;} const opaque=api.private_body(&x); return intrinsic.closure.call(opaque,2);}");
    let output = work.program_command(
        "fn recurse(c:Closure<recurse,1>)->i32{return 42;} fn main()->i32{return 42;}",
        false,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("recursive closure signatures"));
}
