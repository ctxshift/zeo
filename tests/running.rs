use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "zeo-run-test-{}-{}",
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
        Self(directory)
    }

    fn run(&self, args: &[&str]) -> Output {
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
fn runs_a_standalone_package_with_profiles_and_persistent_cache() {
    let trial = Trial::new();
    let iteration = trial.run(&["run", "--profile", "iteration"]);
    assert!(
        iteration.status.success(),
        "{}",
        String::from_utf8_lossy(&iteration.stderr)
    );
    assert!(
        trial
            .0
            .join(if cfg!(windows) {
                "build/app.exe"
            } else {
                "build/app"
            })
            .exists()
    );
    assert!(trial.0.join("build/.zeo-cache").exists());
    let shipping = trial.run(&["run", "--profile", "shipping", "--", "arg with spaces"]);
    assert!(
        shipping.status.success(),
        "{}",
        String::from_utf8_lossy(&shipping.stderr)
    );
}

#[test]
fn propagates_program_status_and_never_runs_stale_output() {
    let trial = Trial::new();
    let source = trial.0.join("src/app/main.zeo");
    std::fs::write(&source, "fn main() -> i32 { return 42; }\n").unwrap();
    let result = trial.run(&["run"]);
    assert_eq!(result.status.code(), Some(42));
    std::fs::write(&source, "fn main() -> i32 { return false; }\n").unwrap();
    let result = trial.run(&["run"]);
    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("expected i32, found bool"), "{error}");
    assert!(error.contains("program was not run"), "{error}");
}
