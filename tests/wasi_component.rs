use std::path::PathBuf;
use std::process::Command;

struct Trial(PathBuf);

impl Trial {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("zeo-wasi-component-test-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("src/app")).unwrap();
        std::fs::write(
            directory.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'wasi-command-test'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\nworld = 'wasi:cli/command@0.3.0'\n",
        ).unwrap();
        std::fs::write(
            directory.join("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }\n",
        )
        .unwrap();
        Self(directory)
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn builds_and_runs_a_preview_three_command_component() {
    let doctor = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["doctor", "wasm"])
        .output()
        .unwrap();
    if !doctor.status.success() {
        assert!(
            std::env::var_os("ZEO_REQUIRE_WASM_TESTS").is_none(),
            "{}",
            String::from_utf8_lossy(&doctor.stderr)
        );
        eprintln!("skipping installed WASI toolchain test; run `zeo setup wasm` to enable it");
        return;
    }
    let trial = Trial::new();
    for _ in 0..2 {
        let built = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .current_dir(&trial.0)
            .arg("build")
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
    }
    let artifact = trial.0.join("build/app.wasm");
    let binary = std::fs::read(&artifact).unwrap();
    assert!(binary.starts_with(b"\0asm\x0d\0\x01\0"));

    let receipt_path = if let Some(directory) = std::env::var_os("ZEO_WASM_TOOLCHAIN_DIR") {
        PathBuf::from(directory).join("selection.json")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Zeo/toolchains/wasm32-wasip3/selection.json")
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache"))
            .join("zeo/toolchains/wasm32-wasip3/selection.json")
    };
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
    let runtime = receipt["runtime"]["path"].as_str().unwrap();
    let validator = receipt["validator"]["path"].as_str().unwrap();
    let run = Command::new(runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let wit = Command::new(validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(wit.status.success());
    assert!(
        String::from_utf8(wit.stdout)
            .unwrap()
            .contains("export wasi:cli/run@0.3.0;")
    );
}
