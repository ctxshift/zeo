use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "zeo-test-runner-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        let init = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&directory)
            .arg("init")
            .output()
            .unwrap();
        assert!(
            init.status.success(),
            "{}",
            String::from_utf8_lossy(&init.stderr)
        );
        let manifest = directory.join("package.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, text.replace("[dependencies]\nstd = { registry = \"zeo\", package = \"zeo-std\", version = \"0.1.0\" }\n\n", "")).unwrap();
        Self(directory)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }

    fn add_test(&self, name: &str, source: &str) {
        let manifest = self.0.join("package.toml");
        let mut text = std::fs::read_to_string(&manifest).unwrap();
        text.push_str(&format!(
            "\n[targets.test_{name}]\nkind = 'executable'\nroot-module = 'tests.{name}'\n"
        ));
        std::fs::write(manifest, text).unwrap();
        let directory = self.0.join("src/tests").join(name);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("main.zeo"), source).unwrap();
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn discovers_named_tests_and_reports_source_failures() {
    let trial = Trial::new();
    trial.add_test("bad", "fn main() -> i32 { return 7; }\n");
    let result = trial.run(&["test", "--profile", "iteration"]);
    assert!(!result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("PASS test_smoke"), "{output}");
    assert!(output.contains("FAIL test_bad"), "{output}");
    assert!(output.contains("main.zeo:1:4; exit 7"), "{output}");
    assert!(output.contains("1 passed; 1 failed"), "{output}");
    let selected = trial.run(&["test", "--target", "test_smoke"]);
    assert!(selected.status.success());
    let output = String::from_utf8(selected.stdout).unwrap();
    assert!(output.contains("1 passed; 0 failed"), "{output}");
    assert!(!output.contains("test_bad"), "{output}");
}

#[test]
fn failed_compilation_never_launches_a_stale_test() {
    let trial = Trial::new();
    trial.add_test("edit", "fn main() -> i32 { return 0; }\n");
    assert!(
        trial
            .run(&["test", "--target", "test_edit"])
            .status
            .success()
    );
    std::fs::write(
        trial.0.join("src/tests/edit/main.zeo"),
        "fn main() -> i32 { return false; }\n",
    )
    .unwrap();
    let result = trial.run(&["test", "--target", "test_edit"]);
    assert!(!result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("FAIL test_edit"), "{output}");
    assert!(output.contains("build failed"), "{output}");
    assert!(!output.contains("PASS test_edit"), "{output}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("expected i32, found bool"));
}
