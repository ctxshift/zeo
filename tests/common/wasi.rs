#![allow(
    dead_code,
    reason = "shared WASI helpers are selectively used across integration test targets"
)]

use std::{ffi::OsString, path::PathBuf};

pub fn composer() -> Option<OsString> {
    let composer = std::env::var_os("ZEO_WAC");
    if composer.is_none() && std::env::var_os("ZEO_TEST_REPORT_SKIPS").is_some() {
        eprintln!("zeo test skipped coverage: WAC");
    }
    composer
}

pub struct Trial(pub PathBuf);

impl Trial {
    pub fn new() -> Self {
        let directory = super::next_temp_dir("zeo-wasi-component-test");
        std::fs::create_dir_all(directory.join("src/app")).unwrap();
        std::fs::write(
            directory.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'wasi-command-test'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\nworld = 'wasi:cli/command@0.3.0'\n",
        )
        .unwrap();
        std::fs::write(
            directory.join("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }\n",
        )
        .unwrap();
        Self(directory)
    }

    pub fn source(&self, source: &str) {
        std::fs::write(self.0.join("src/app/main.zeo"), source).unwrap();
    }

    pub fn build(&self, profile: &str) -> PathBuf {
        let artifact = self.0.join(format!("build/{profile}.wasm"));
        let built = super::zeo_bin()
            .current_dir(&self.0)
            .args(["build", "--profile", profile, "-o"])
            .arg(&artifact)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        artifact
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct InstalledTools {
    pub sdk: String,
    pub runtime: String,
    pub validator: String,
    pub bindgen: String,
}

pub fn installed_tools() -> Option<InstalledTools> {
    let doctor = super::zeo_bin().args(["doctor", "wasm"]).output().unwrap();
    if !doctor.status.success() {
        assert!(
            std::env::var_os("ZEO_REQUIRE_WASM_TESTS").is_none(),
            "{}",
            String::from_utf8_lossy(&doctor.stderr)
        );
        eprintln!("skipping installed WASI toolchain test; run `zeo setup wasm` to enable it");
        return None;
    }
    let receipt = selection_receipt().unwrap();
    Some(InstalledTools {
        sdk: receipt["sdk"]["path"].as_str().unwrap().to_owned(),
        runtime: receipt["runtime"]["path"].as_str().unwrap().to_owned(),
        validator: receipt["validator"]["path"].as_str().unwrap().to_owned(),
        bindgen: receipt["bindgen"]["path"].as_str().unwrap().to_owned(),
    })
}

pub fn selection_receipt() -> Option<serde_json::Value> {
    let receipt_path = if let Some(directory) = std::env::var_os("ZEO_WASM_TOOLCHAIN_DIR") {
        PathBuf::from(directory).join("selection.json")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Zeo/toolchains/wasm32-wasip3/selection.json")
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map_or_else(
                || PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache"),
                PathBuf::from,
            )
            .join("zeo/toolchains/wasm32-wasip3/selection.json")
    };
    let bytes = match std::fs::read(receipt_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("cannot read Wasm toolchain receipt: {error}"),
    };
    Some(serde_json::from_slice(&bytes).unwrap())
}
