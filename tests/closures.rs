mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo closures {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn command(&self, source: &str, build: bool) -> Output {
        let path = self.0.join("input.zeo");
        support::write(&path, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg(if build { "build" } else { "emit-c" })
            .arg(path)
            .arg("-o")
            .arg(self.0.join(if build {
                if cfg!(windows) {
                    "program.exe"
                } else {
                    "program"
                }
            } else {
                "output.c"
            }))
            .output()
            .unwrap()
    }
    fn run(&self, source: &str) {
        let output = self.command(source, true);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(
                self.0
                    .join(format!("program{}", std::env::consts::EXE_SUFFIX))
            )
            .status()
            .unwrap()
            .code(),
            Some(42)
        );
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn executes_explicit_shared_exclusive_and_owned_captures() {
    let work = Workspace::new();
    let source = include_str!("../examples/closures.zeo");
    work.run(source);
    let output = work.command(source, false);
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
    let prefix = "fn read(x: &i32) -> i32 { return *x; } fn write(x: &mut i32) -> i32 { *x = 42; return *x; } resource struct File { id: i32 } fn close(f: File) -> i32 {const id = f.id; unsafe {std.ownership.assume_released(move f);} return id;}";
    let cases = [
        (
            "fn main() -> i32 {var x=42; const c=closure [&x] read; x=1; return std.closure.call(c);}",
            "borrow",
        ),
        (
            "fn main() -> i32 {var x=42; const c=closure [&mut x] write; const other=c; return std.closure.call(move other);}",
            "move",
        ),
        (
            "fn main() -> i32 {const f=new File{id:42}; const c=closure [move f] close; return 42;}",
            "resource",
        ),
        (
            "fn main() -> i32 {const f=new File{id:42}; const c=closure [move f] close; return std.closure.call(c);}",
            "move",
        ),
        (
            "fn bad<'a>(input: &'a i32) -> Closure<'a, read, 1> {const local=42; return closure [&local] read;} fn main()->i32{return 42;}",
            "returned borrow",
        ),
        (
            "fn main() -> i32 {const x=42; const c=closure [x] read; return std.closure.call(c);}",
            "explicit",
        ),
        (
            "fn main() -> i32 {const c=closure [] read; return std.closure.call(c);}",
            "argument count",
        ),
        (
            "fn main() -> i32 {const f=new File{id:42}; const c=closure [move f] close; std.closure.call(move c); return std.closure.call(move c);}",
            "moved",
        ),
    ];
    for (body, expected) in cases {
        let output = Workspace::new().command(&format!("{prefix} {body}"), false);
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
    let source = "fn add(x: &i32, y: i32) -> i32 { return *x + y; } fn change(x: &mut i32) -> i32 {*x=0; return 2;} fn main() -> i32 {var x=40; const c=closure [&x] add; return std.closure.call(c, change(&mut x));}";
    let output = Workspace::new().command(source, false);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("access conflicts with a live borrow")
    );
}

#[test]
fn closes_owned_captures_on_success_and_error_exits() {
    Workspace::new().run(r#"
        resource struct Token { id: i32 }
        fn release(value: Token) -> void { unsafe {std.ownership.assume_released(move value);} }
        fn attempt(fail: bool) -> Result<i32, i32> {
            const token = new Token { id: 42 };
            const cleanup = closure [move token] release;
            defer std.closure.call(move cleanup);
            if fail { return Result.Err(42); }
            return Result.Ok(42);
        }
        fn main() -> i32 {
            match attempt(true) {Result.Ok(value)=>{return 1;} Result.Err(error)=>{if error!=42{return 2;}}}
            match attempt(false) {Result.Ok(value)=>{return value;} Result.Err(error)=>{return 3;}}
        }
    "#);
}

#[test]
fn resolves_closure_types_across_modules_and_rejects_recursive_signatures() {
    let work = Workspace::new();
    std::fs::create_dir(work.0.join("api")).unwrap();
    support::write(work.0.join("api/api.zeo"), "pub fn add(x:&i32,y:i32)->i32{return *x+y;} private fn hidden(x:&i32,y:i32)->i32{return *x+y;} pub fn private_body<'a>(x:&'a i32)->Closure<'a,hidden,1>{return closure [move x] hidden;} pub fn make<'a>(x:&'a i32)->Closure<'a,add,1>{return closure [move x] add;}").unwrap();
    work.run("use api; fn main()->i32{const x=40; const c:Closure<api.add,1> =api.make(&x); if std.closure.call(c,2)!=42{return 1;} const opaque=api.private_body(&x); return std.closure.call(opaque,2);}");
    let output = work.command(
        "fn recurse(c:Closure<recurse,1>)->i32{return 42;} fn main()->i32{return 42;}",
        false,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("recursive closure signatures"));
}
