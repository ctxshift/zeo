use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "zeo-fmt-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    fn zeo(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn formats_a_package_without_changing_program_behavior() {
    let trial = Trial::new();
    assert!(trial.zeo(&["init"]).status.success());
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replace("[dependencies]\nstd = { registry = \"zeo\", package = \"zeo-std\", version = \"0.1.0\" }\n\n", "")).unwrap();
    let main = trial.0.join("src/app/main.zeo");
    let math = trial.0.join("src/app/math/answer.zeo");
    let source = "// Keep this comment  \nuse app.math as math;\n\nfn main() -> i32 {\n\tif math.answer() == 42 {  \n\t\treturn 0;\n\t}\n\treturn 1;\n}\n";
    std::fs::write(&main, source).unwrap();
    std::fs::write(&math, "pub fn answer() -> i32 {\n\treturn 42;  \n}\n").unwrap();

    let check = trial.zeo(&["fmt", "--check"]);
    assert!(!check.status.success());
    assert_eq!(std::fs::read_to_string(&main).unwrap(), source);
    assert!(String::from_utf8_lossy(&check.stdout).contains("main.zeo"));
    assert!(String::from_utf8_lossy(&check.stdout).contains("answer.zeo"));

    assert!(trial.zeo(&["fmt"]).status.success());
    let formatted = std::fs::read_to_string(&main).unwrap();
    assert!(formatted.contains("// Keep this comment\n"));
    assert!(formatted.contains("    if math.answer() == 42 {\n"));
    assert!(!formatted.contains('\t'));
    assert!(trial.zeo(&["fmt", "--check"]).status.success());
    assert!(trial.zeo(&["fmt"]).status.success());
    assert_eq!(std::fs::read_to_string(&main).unwrap(), formatted);

    let executable = trial.0.join(if cfg!(windows) {
        "build/app.exe"
    } else {
        "build/app"
    });
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .arg("build")
        .arg("package.toml")
        .arg("-o")
        .arg(&executable)
        .args(["--target", "app", "--profile", "iteration"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));
}

#[test]
fn preserves_crlf_and_comments_in_a_direct_file() {
    let trial = Trial::new();
    let source = trial.0.join("one.zeo");
    std::fs::write(
        &source,
        "/* keep block */\r\nfn main() -> i32 {\r\n\treturn 0;  \r\n}\r\n",
    )
    .unwrap();
    let format = trial.zeo(&["fmt", "one.zeo"]);
    assert!(
        format.status.success(),
        "{}",
        String::from_utf8_lossy(&format.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "/* keep block */\r\nfn main() -> i32 {\r\n    return 0;\r\n}\r\n"
    );
}

#[test]
fn formats_named_test_declarations() {
    let trial = Trial::new();
    let source = trial.0.join("named.zeo");
    std::fs::write(
        &source,
        "use testing;\ntest \"one\" {\n\ttry testing.expect(true);  \n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "named.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(source).unwrap(),
        "use testing;\ntest \"one\" {\n    try testing.expect(true);\n}\n"
    );
}

#[test]
fn preserves_byte_character_literals() {
    let trial = Trial::new();
    let source = trial.0.join("bytes.zeo");
    std::fs::write(
        &source,
        "fn main() -> i32 {\n\tconst slash: u8 = b'/';  \n\treturn 0;\n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "bytes.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(source).unwrap(),
        "fn main() -> i32 {\n    const slash: u8 = b'/';\n    return 0;\n}\n"
    );
}
