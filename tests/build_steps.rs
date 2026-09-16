use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new(step: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo host steps {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).unwrap();
        let workspace = Self(path);
        workspace.write(
            "src/main.zeo",
            "use generated; fn main() -> i32 { return generated.answer(); }",
        );
        workspace.write("package.toml", &format!("manifest-version = 1\n[package]\nname = 'steps'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[build-steps.generate]\n{step}"));
        workspace
    }
    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }
    fn build(&self, value: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(self.0.join("package.toml"))
            .arg("-o")
            .arg(self.0.join("app.exe"))
            .arg("--cache-dir")
            .arg(self.0.join("cache"))
            .arg("--explain")
            .env("VALUE", value)
            .output()
            .unwrap()
    }
    fn success(&self, value: &str, exit: i32) -> String {
        let output = self.build(value);
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{text}");
        assert_eq!(
            Command::new(self.0.join("app.exe"))
                .status()
                .unwrap()
                .code(),
            Some(exit)
        );
        text
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TEMPLATE: &str = "tool = 'zeo:template'\ninputs = ['main.tpl', 'value.h']\nenvironment = ['VALUE']\noutputs = { generated = 'main.tpl' }\n";

#[test]
fn caches_declared_inputs_and_revalidates_included_headers() {
    let workspace = Workspace::new(TEMPLATE);
    workspace.write(
        "main.tpl",
        "pub fn answer() -> i32 { return {{include:value.h}} + {{env:VALUE}}; }",
    );
    workspace.write("value.h", "40");
    assert!(
        workspace
            .success("2", 42)
            .contains("build step generate: ran")
    );
    let reused = workspace.success("2", 42);
    assert!(reused.contains("build step generate: reused"), "{reused}");
    assert!(reused.contains("check: reused"), "{reused}");
    let root = workspace.0.join("cache/host-steps");
    for generation in std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().is_dir())
    {
        for module in std::fs::read_dir(generation.path()).unwrap().flatten() {
            if module.path().is_dir() {
                std::fs::write(module.path().join("extra.zeo"), "this is not valid Zeo").unwrap();
            }
        }
    }
    assert!(workspace.success("2", 42).contains("check: reused"));
    workspace.write("value.h", "39");
    assert!(
        workspace
            .success("2", 41)
            .contains("build step generate: ran")
    );
    assert!(
        workspace
            .success("3", 42)
            .contains("build step generate: ran")
    );
    std::fs::remove_file(workspace.0.join("value.h")).unwrap();
    let missing = workspace.build("3");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("build input 'value.h'"));
}

#[test]
fn rejects_untracked_reads_and_unsupported_controlled_tools() {
    let workspace = Workspace::new(TEMPLATE);
    workspace.write("value.h", "42");
    for (template, message) in [
        ("{{include:secret.txt}}", "untracked build read"),
        ("{{env:SECRET}}", "untracked environment read"),
        ("{{include:main.tpl}}", "include cycle"),
    ] {
        workspace.write("main.tpl", template);
        let output = workspace.build("2");
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let workspace = Workspace::new("tool = 'external-tool'\noutputs = { generated = 'out.zeo' }\n");
    let output = workspace.build("2");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("controlled execution of external tools is unsupported")
    );
}

#[test]
fn host_tool() {
    let Some(output) = std::env::var_os("ZEO_OUTPUT_DIR") else {
        return;
    };
    let package = PathBuf::from(std::env::var_os("ZEO_PACKAGE_DIR").unwrap());
    let count = std::fs::read_to_string(package.join("runs"))
        .unwrap_or_default()
        .parse::<u32>()
        .unwrap_or(0)
        + 1;
    std::fs::write(package.join("runs"), count.to_string()).unwrap();
    std::fs::write(
        PathBuf::from(&output).join("first.zeo"),
        "pub fn answer() -> i32 { return 42; }",
    )
    .unwrap();
    if !package.join("fail").exists() {
        std::fs::write(
            PathBuf::from(output).join("second.zeo"),
            "pub fn value() -> i32 { return 1; }",
        )
        .unwrap();
    }
}

#[test]
fn reruns_uncontrolled_tools_and_publishes_complete_output_sets() {
    let tool = std::env::current_exe().unwrap();
    let workspace = Workspace::new(&format!(
        "tool = '{}'\ncache = false\nargs = ['--exact', 'host_tool']\noutputs = {{ generated = 'first.zeo', additional = 'second.zeo' }}\n",
        tool.display()
    ));
    workspace.success("2", 42);
    let reused = workspace.success("2", 42);
    assert!(reused.contains("cache = false"));
    assert!(reused.contains("check: reused"), "{reused}");
    assert_eq!(
        std::fs::read_to_string(workspace.0.join("runs")).unwrap(),
        "2"
    );
    workspace.write("fail", "");
    let failed = workspace.build("2");
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("missing generated output 'second.zeo'")
    );
    assert_eq!(
        Command::new(workspace.0.join("app.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    std::fs::remove_file(workspace.0.join("fail")).unwrap();
    assert!(workspace.success("2", 42).contains("check: reused"));
}
