use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo-init-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn initializes_buildable_standalone_project() {
    let trial = Trial::new();
    let package = trial.0.join("Fresh Project");
    let init = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&trial.0)
        .args(["init", "Fresh Project"])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(
        std::fs::read_to_string(package.join("package.toml"))
            .unwrap()
            .contains("name = \"fresh-project\"")
    );
    assert!(
        std::fs::read_to_string(package.join("src/app/main.zeo"))
            .unwrap()
            .contains("use app.math as math;")
    );
    assert!(
        std::fs::read_to_string(package.join(".gitignore"))
            .unwrap()
            .contains("/build/")
    );

    let executable = package.join(if cfg!(windows) {
        "build/app.exe"
    } else {
        "build/app"
    });
    let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&package)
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
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(0));
}

#[test]
fn does_not_overwrite_an_existing_project() {
    let trial = Trial::new();
    let package = trial.0.join("existing");
    std::fs::create_dir(&package).unwrap();
    let manifest = package.join("package.toml");
    std::fs::write(&manifest, "keep this file").unwrap();
    let init = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("init")
        .arg(&package)
        .output()
        .unwrap();
    assert!(!init.status.success());
    assert!(String::from_utf8_lossy(&init.stderr).contains("not empty"));
    assert_eq!(std::fs::read_to_string(manifest).unwrap(), "keep this file");
}
