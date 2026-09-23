use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Package(PathBuf);

impl Package {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "zeo-source-tools-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(
            directory.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'checks'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.checks]\nkind = 'executable'\nroot-module = 'checks'\n",
        )
        .unwrap();
        for target in ["app", "checks"] {
            std::fs::create_dir_all(directory.join("src").join(target)).unwrap();
            std::fs::write(
                directory.join("src").join(target).join("main.zeo"),
                "fn main() -> i32 { return 0; }\n",
            )
            .unwrap();
        }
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

impl Drop for Package {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn check_validates_all_targets_without_native_artifacts() {
    let package = Package::new();
    let checks = package.0.join("src/checks/main.zeo");
    std::fs::write(&checks, "fn main() -> i32 { return false; }\n").unwrap();
    let selected = package.run(&["check", "package.toml", "--target", "app"]);
    assert!(
        selected.status.success(),
        "{}",
        String::from_utf8_lossy(&selected.stderr)
    );
    let all = package.run(&["check", "package.toml", "--diagnostic-format=json"]);
    assert!(!all.status.success());
    let diagnostics: serde_json::Value = serde_json::from_slice(&all.stderr).unwrap();
    assert_eq!(diagnostics["diagnostics"][0]["code"], "E0301");
    assert!(!package.0.join("build").exists());
    assert!(!package.0.join(".zeo-cache").exists());
}

#[test]
fn lint_reports_source_warnings_and_can_fail_ci() {
    let package = Package::new();
    std::fs::write(
        package.0.join("src/app/main.zeo"),
        "fn main() -> i32 {\n\treturn 0;  \n}\n",
    )
    .unwrap();
    let normal = package.run(&["lint", "package.toml", "--target", "app"]);
    assert!(normal.status.success());
    let text = String::from_utf8_lossy(&normal.stderr);
    assert!(text.contains("W0001"), "{text}");
    assert!(text.contains("W0002"), "{text}");
    let denied = package.run(&[
        "lint",
        "package.toml",
        "--target",
        "app",
        "--deny-warnings",
        "--diagnostic-format=json",
    ]);
    assert!(!denied.status.success());
    let diagnostics: serde_json::Value = serde_json::from_slice(&denied.stderr).unwrap();
    assert_eq!(diagnostics["diagnostics"][0]["severity"], "warning");
    assert_eq!(diagnostics["diagnostics"][1]["severity"], "warning");
    assert!(!package.0.join("build").exists());
}
