use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "chalk tests {} {}",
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
        Command::new(env!("CARGO_BIN_EXE_chalk"))
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(self.executable())
            .output()
            .unwrap()
    }

    fn source(&self, text: &str) -> PathBuf {
        let path = self.0.join("input.lang");
        std::fs::write(&path, text).unwrap();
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

impl Drop for Workspace {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn builds_and_runs_a_minimal_program() {
    let workspace = Workspace::new();
    let build = workspace.build(Path::new("tests/fixtures/minimal.lang"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = workspace.run();
    assert_eq!(run.code(), Some(42));
}

#[test]
fn runs_typed_calls_bindings_and_control_flow() {
    let workspace = Workspace::new();
    let build = workspace.build(Path::new("tests/fixtures/control_flow.lang"));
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
            "tests/fixtures/incorrect_type.lang",
            ":2:5: error: expected i32, found bool",
        ),
        ("tests/fixtures/malformed.lang", ":3:1: error: expected ';'"),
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
        ("fn main() -> i32 { var x: i32; return x; }", "expected '='"),
        (
            "fn main() -> i32 { const x: u8 = 1; return 0; }",
            "unsupported type",
        ),
        ("fn main() -> i32 { return 1 + 2; }", "unexpected character"),
    ];
    for (source, expected) in cases {
        let workspace = Workspace::new();
        let source = workspace.source(source);
        let build = Command::new(env!("CARGO_BIN_EXE_chalk"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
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
    std::fs::write(workspace.executable(), "existing output").unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_chalk"))
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(String::from_utf8_lossy(&build.stderr).contains("cannot run pinned C toolchain"));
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
        let result = Command::new(env!("CARGO_BIN_EXE_chalk"))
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
    let emit = Command::new(env!("CARGO_BIN_EXE_chalk"))
        .args(["emit-c", "tests/fixtures/control_flow.lang", "-o"])
        .arg(&c_file)
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let build = Command::new("zig")
        .args(["cc", "-std=c17", "-pedantic-errors", "-O2"])
        .arg(c_file)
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
