#![allow(
    dead_code,
    reason = "shared helpers are selectively used across integration test targets"
)]

pub mod fmt_package;
pub mod wasi;

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Canonical order shared by the top-level help and the offline guide.
pub const CLI_COMMAND_NAMES: [&str; 20] = [
    "init",
    "check",
    "map",
    "show",
    "lint",
    "fmt",
    "test",
    "run",
    "serve",
    "guide",
    "explain",
    "env",
    "setup",
    "doctor",
    "component",
    "build",
    "emit-c",
    "verify",
    "lock",
    "fetch",
];

pub fn command_summary_rows(text: &str) -> impl Iterator<Item = &str> {
    text.split_once("Commands:\n")
        .expect("command summary heading")
        .1
        .lines()
        .take_while(|line| line.starts_with("  "))
}

pub fn next_temp_dir(prefix: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

pub fn zeo_path() -> OsString {
    std::env::var_os("ZEO_TEST_COMPILER").unwrap_or_else(|| env!("CARGO_BIN_EXE_zeo").into())
}

pub fn self_hosted_cache() -> bool {
    std::env::var("ZEO_TEST_IMPLEMENTATION").as_deref() == Ok("self-hosted")
}

pub fn zeo_bin() -> Command {
    Command::new(zeo_path())
}

pub fn zeo_lsp_bin() -> Command {
    Command::new(
        std::env::var_os("ZEO_TEST_LSP").unwrap_or_else(|| env!("CARGO_BIN_EXE_zeo-lsp").into()),
    )
}

pub fn write_source(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    // Preserve fixture line numbers while importing the namespace used by migrated snippets.
    let path = path.as_ref();
    let bytes = contents.as_ref();
    if path.extension().is_some_and(|extension| extension == "zeo")
        && let Ok(source) = std::str::from_utf8(bytes)
        && source.contains("intrinsic.")
        && !source.contains("use intrinsic;")
    {
        let mut qualified = bytes.to_vec();
        qualified.extend_from_slice(b"\nuse intrinsic;\n");
        return std::fs::write(path, qualified);
    }
    std::fs::write(path, bytes)
}

pub fn c_compiler() -> OsString {
    std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into())
}

pub fn is_msvc_driver(compiler: &OsStr) -> bool {
    matches!(
        Path::new(compiler)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("cl" | "clang-cl")
    )
}

pub struct Workspace(pub PathBuf);

impl Workspace {
    pub fn new(prefix: &str) -> Self {
        Self(next_temp_dir(prefix))
    }

    pub fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.0.join(relative)
    }

    pub fn source(&self, text: &str) -> PathBuf {
        let path = self.0.join("input.zeo");
        write_source(&path, text).unwrap();
        path
    }

    pub fn write_file(&self, relative: impl AsRef<Path>, contents: &str) -> PathBuf {
        let path = self.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        write_source(&path, contents).unwrap();
        path
    }

    pub fn executable(&self) -> PathBuf {
        self.0
            .join(format!("program{}", std::env::consts::EXE_SUFFIX))
    }

    pub fn build_program_cached(&self, source: &Path) -> Output {
        zeo_bin()
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(self.executable())
            .output()
            .unwrap()
    }

    pub fn build_program(&self, source: &Path) -> Output {
        let mut command = zeo_bin();
        command
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(self.executable());
        if source.extension().is_none_or(|ext| ext != "toml") {
            command.arg("--no-cache");
        }
        command.output().unwrap()
    }

    pub fn run_exe(&self) -> ExitStatus {
        let mut child = Command::new(self.executable()).spawn().unwrap();
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            if start.elapsed() > Duration::from_secs(10) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("compiled program did not finish within ten seconds");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn zeo(&self, args: &[&str]) -> Output {
        zeo_bin().current_dir(&self.0).args(args).output().unwrap()
    }

    pub fn program_command(&self, source: &str, build: bool) -> Output {
        let path = self.source(source);
        let mut command = zeo_bin();
        command
            .arg(if build { "build" } else { "emit-c" })
            .arg(path)
            .arg("-o")
            .arg(if build {
                self.executable()
            } else {
                self.0.join("output.c")
            });
        if build {
            command.arg("--no-cache");
        }
        command.output().unwrap()
    }

    pub fn run_program(&self, source: &str) {
        let output = self.program_command(source, true);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(self.executable()).status().unwrap().code(),
            Some(42)
        );
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn init_minimal_app(prefix: &str) -> Workspace {
    let workspace = Workspace::new(prefix);
    let init = workspace.zeo(&["init"]);
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let manifest = workspace.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let dependencies = text.find("[dependencies]\n").unwrap();
    let targets = text.find("[targets.app]").unwrap();
    std::fs::write(
        &manifest,
        format!("{}{}", &text[..dependencies], &text[targets..]),
    )
    .unwrap();
    workspace
}
