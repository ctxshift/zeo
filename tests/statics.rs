mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo static {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn command(&self, source: &str, build: bool) -> Output {
        support::write(self.0.join("input.zeo"), source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg(if build { "build" } else { "emit-c" })
            .arg(self.0.join("input.zeo"))
            .arg("-o")
            .arg(self.0.join(if build { "app.exe" } else { "out.c" }))
            .arg("--cache-dir")
            .arg(self.0.join("cache"))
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
            Command::new(self.0.join("app.exe"))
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
fn initializes_static_tables_and_atomics_with_explicit_application_owners() {
    let workspace = Workspace::new();
    let source = include_str!("../examples/static-state.zeo");
    workspace.run(source);
    let output = workspace.command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(workspace.0.join("out.c")).unwrap();
    assert!(!c.contains("constructor"));
    assert!(!c.contains("atexit("));
}

#[test]
fn module_constants_inline_into_values_and_array_lengths() {
    let workspace = Workspace::new();
    let source = "const CAPACITY: usize = 3; const DOUBLE: usize = CAPACITY * 2; \
        const LETTER: u8 = b'A'; const ENABLED: bool = true && !false; const MIN: i8 = -128; \
        fn main() -> i32 { var values: [u8; DOUBLE] = [0; DOUBLE]; \
        values[5] = LETTER; if ENABLED && values[5] == b'A' && DOUBLE == 6 && MIN == -128 { return 42; } return 1; }";
    workspace.run(source);
    let output = workspace.command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(workspace.0.join("out.c")).unwrap();
    assert!(!c.contains("CAPACITY"), "{c}");
    assert!(!c.contains("DOUBLE"), "{c}");
}

#[test]
fn module_constants_reject_cycles_runtime_values_and_bad_lengths() {
    for (source, expected) in [
        (
            "const A: usize = B; const B: usize = A; fn main() -> i32 { return 0; }",
            "cycle",
        ),
        (
            "fn runtime() -> usize { return 3; } const A: usize = runtime(); fn main() -> i32 { return 0; }",
            "nonconstant",
        ),
        (
            "const A: u8 = 256; fn main() -> i32 { return 0; }",
            "outside u8 range",
        ),
        (
            "const A: bool = true; fn main() -> i32 { const x: [u8; A] = [0; A]; return 0; }",
            "integer compile-time constant required",
        ),
        (
            "const A: usize = 1; const A: usize = 2; fn main() -> i32 { return 0; }",
            "duplicate compile-time constant",
        ),
    ] {
        let output = Workspace::new().command(source, false);
        assert!(!output.status.success(), "accepted {source}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{source}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn local_compile_time_values_drive_array_types_and_repetitions() {
    Workspace::new().run(
        "const CAPACITY: usize = 8; fn main() -> i32 { \
        const HALF: usize = CAPACITY / 2 - 1; const CAPACITY: usize = HALF * 2; \
        var values: [u8; CAPACITY] = [0; CAPACITY]; values[5] = b'*'; \
        if values[5] == b'*' { return 42; } return 1; }",
    );
}

#[test]
fn local_lengths_reject_runtime_mutable_and_out_of_scope_values() {
    for (source, expected) in [
        (
            "fn capacity() -> usize { return 2; } fn main() -> i32 { const N: usize = capacity(); const values: [u8; N] = [0; N]; return 0; }",
            "compile-time integer constant",
        ),
        (
            "fn main() -> i32 { var N: usize = 2; const values: [u8; N] = [0; N]; return 0; }",
            "compile-time integer constant",
        ),
        (
            "fn main() -> i32 { { const N: usize = 2; } const values: [u8; N] = [0; N]; return 0; }",
            "compile-time constant",
        ),
    ] {
        let output = Workspace::new().command(source, false);
        assert!(!output.status.success(), "accepted {source}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{source}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn raw_mutable_static_access_still_checks_aliasing() {
    Workspace::new().run("static mut VALUE: i32 = 20; fn main() -> i32 { unsafe { VALUE = VALUE + 22; return VALUE; } }");
    let cases = [
        (
            "extern C fn read() -> i32; fn fetch() -> i32 { unsafe { return read(); } } static VALUE: i32 = fetch(); fn main() -> i32 { return VALUE; }",
            "comptime",
        ),
        (
            "static VALUE: [[i32; 100000]; 100000] = [[1; 100000]; 100000]; fn main() -> i32 { return 42; }",
            "comptime memory limit",
        ),
        (
            "static mut VALUE: i32 = 42; fn main() -> i32 { return VALUE; }",
            "mutable-static access requires unsafe",
        ),
        (
            "static VALUE: i32 = 42; fn main() -> i32 { unsafe { VALUE = 1; } return VALUE; }",
            "cannot assign to a const",
        ),
        (
            "static VALUE: AtomicI32 = std.atomic.i32(42); fn main() -> i32 { const copy = move VALUE; return std.atomic.load(&copy); }",
            "cannot move a non-copy value out of static",
        ),
        (
            "static VALUE: CellI32 = std.cell.i32(42); fn main() -> i32 { return std.cell.get(&VALUE); }",
            "concurrent shared access",
        ),
        (
            "static mut VALUE: i32 = 42; fn main() -> i32 { unsafe { const borrow = &mut VALUE; const read = VALUE; return *borrow + read; } }",
            "conflicts with a live borrow",
        ),
        (
            "static VALUE: i32 = 1 / 0; fn main() -> i32 { return VALUE; }",
            "comptime division by zero",
        ),
        (
            "resource struct Owner { value: i32 } static VALUE: Owner = new Owner { value: 42 }; fn main() -> i32 { return 42; }",
            "static storage cannot own resources",
        ),
        (
            "extern C fn read() -> i32; static VALUE: i32 = read(); fn main() -> i32 { return VALUE; }",
            "unsafe",
        ),
    ];
    let workspace = Workspace::new();
    for (source, message) in cases {
        let output = workspace.command(source, false);
        assert!(!output.status.success(), "accepted: {source}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{source}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn shares_one_static_across_modules_and_invalidates_initializer_changes() {
    let workspace = Workspace::new();
    std::fs::create_dir(workspace.0.join("state")).unwrap();
    let state = workspace.0.join("state/data.zeo");
    support::write(&state, "pub static VALUE: AtomicI32 = std.atomic.i32(20); pub fn read() -> i32 { return std.atomic.load(&VALUE); }").unwrap();
    workspace.run("use state; fn main() -> i32 { _ = std.atomic.wrapping_fetch_add(&state.VALUE, 22); return state.read(); }");
    support::write(&state, "pub static VALUE: AtomicI32 = std.atomic.i32(21); pub fn read() -> i32 { return std.atomic.load(&VALUE); }").unwrap();
    workspace.run("use state; fn main() -> i32 { _ = std.atomic.wrapping_fetch_add(&state.VALUE, 21); return state.read(); }");
}

#[test]
fn initializes_structured_and_wide_data_without_runtime_calls() {
    Workspace::new().run("struct Data { count: i128, fraction: f32 } static VALUE: Data = new Data { count: -42, fraction: 0.5 }; static COPIES: [i32; 3] = [14; 3]; fn main() -> i32 { if VALUE.count != -42 || VALUE.fraction != 0.5 { return 1; } return COPIES[0] + COPIES[1] + COPIES[2]; }");
}

#[test]
fn lends_static_origins_through_named_lifetimes_and_async_workers() {
    let workspace = Workspace::new();
    workspace.run("static VALUE: i32 = 42; fn choose<'a>(input: &'a i32) -> &'a i32 { const result: &'a i32 = &VALUE; return result; } fn main() -> i32 { const value = 1; return *choose(&value); }");
    workspace.run(r#"
        static VALUE: i32 = 20;
        static TOTAL: AtomicI32 = std.atomic.i32(22);
        portable async fn job(value: &i32) -> i32 { await std.task.suspend(); return *value + std.atomic.load(&TOTAL); }
        async fn launch() -> i32 {
            var executor = std.cpu.storage(job);
            match std.cpu.start(&mut executor, job(&VALUE)) {
                Result.Ok(worker) => { const result = await std.cpu.join(move worker); std.cpu.shutdown(&mut executor); return result; }
                Result.Err(future) => { return await move future; }
            }
        }
        fn main() -> i32 { var storage = std.task.storage(launch); const running = std.task.start(&mut storage, launch()); return std.task.run(move running); }
    "#);
}
