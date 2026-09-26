use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use zeo::analysis::{Overlays, Session};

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
fn check_and_lint_accept_options_before_the_default_manifest() {
    let package = Package::new();
    let locked = package.run(&["lock", "package.toml"]);
    assert!(
        locked.status.success(),
        "{}",
        String::from_utf8_lossy(&locked.stderr)
    );
    for command in ["check", "lint"] {
        let implicit = package.run(&[command, "--locked", "--target", "app"]);
        assert!(
            implicit.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&implicit.stderr)
        );
        let explicit = package.run(&[command, "--locked", "--target", "app", "package.toml"]);
        assert!(
            explicit.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&explicit.stderr)
        );
    }
    let unknown = package.run(&["check", "--unknown"]);
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown or incomplete option"));
}

#[test]
fn missing_imports_point_to_the_source_in_local_and_dependency_modules() {
    let package = Package::new();
    let app = package.0.join("src/app/main.zeo");
    std::fs::write(&app, "use absent;\nfn main() -> i32 { return 0; }\n").unwrap();
    let check = package.run(&["check", "--target", "app", "--diagnostic-format=json"]);
    assert!(!check.status.success());
    let report: serde_json::Value = serde_json::from_slice(&check.stderr).unwrap();
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E0204");
    assert_eq!(diagnostic["message"], "module 'absent' not found");
    assert_eq!(diagnostic["primary"]["line"], 1);
    assert!(
        diagnostic["primary"]["path"]
            .as_str()
            .unwrap()
            .ends_with("main.zeo")
    );

    std::fs::create_dir_all(package.0.join("fake-std/src")).unwrap();
    std::fs::write(
        package.0.join("fake-std/package.toml"),
        "manifest-version = 1\n[package]\nname = 'zeo-std'\nversion = '0.1.0'\nsource-root = 'src'\n",
    )
    .unwrap();
    let manifest = package.0.join("package.toml");
    let mut contents = std::fs::read_to_string(&manifest).unwrap();
    contents.push_str("[dependencies]\nstd = { path = 'fake-std' }\n");
    std::fs::write(&manifest, contents).unwrap();
    std::fs::write(
        &app,
        "use std.decimal as decimal;\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let lock = package.run(&["lock", "package.toml"]);
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let check = package.run(&[
        "check",
        "--locked",
        "--target",
        "app",
        "--diagnostic-format=json",
    ]);
    assert!(!check.status.success());
    let report: serde_json::Value = serde_json::from_slice(&check.stderr).unwrap();
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E0204");
    assert_eq!(diagnostic["message"], "module 'std.decimal' not found");
    assert_eq!(diagnostic["primary"]["line"], 1);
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

#[test]
fn wit_preparation_agrees_across_emit_check_and_analysis() {
    let package = Package::new();
    let manifest = package.0.join("package.toml");
    std::fs::write(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'wit-preparation'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.a_zeo]\nkind = 'component'\nroot-module = 'app'\nworld = 'demo:api/hello@0.1.0'\n[targets.b_native]\nkind = 'component'\nroot-module = 'native'\nworld = 'demo:api/hello@0.1.0'\nwit-bindings = 'native'\n[targets.c_command]\nkind = 'component'\nroot-module = 'checks'\nworld = 'wasi:cli/command@0.3.0'\n",
    )
    .unwrap();
    std::fs::create_dir_all(package.0.join("wit")).unwrap();
    let wit = package.0.join("wit/api.wit");
    std::fs::write(&wit, "package demo:api@0.1.0; world hello { import add: func(value: s32) -> s32; export run: func(value: s32) -> s32; }").unwrap();
    let zeo = package.0.join("src/app/main.zeo");
    std::fs::write(
        &zeo,
        "use wit; pub fn run(value: i32) -> i32 { return wit.add(value); }",
    )
    .unwrap();
    std::fs::create_dir_all(package.0.join("src/native")).unwrap();
    std::fs::write(
        package.0.join("src/native/main.zeo"),
        "pub fn run(value: i32) -> i32 { return value; }",
    )
    .unwrap();

    let check = package.run(&["check", "package.toml"]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    for target in ["a_zeo", "b_native", "c_command"] {
        let output = format!("{target}-c");
        let emit = package.run(&["emit-c", "package.toml", "-o", &output, "--target", target]);
        assert!(
            emit.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let result = Session {
            target: Some(target.into()),
            ..Session::default()
        }
        .capture(&manifest, &Overlays::default())
        .analyze();
        assert!(
            result.is_complete(),
            "{target}: {}",
            result.diagnostics.render()
        );
    }

    let command = package.0.join("src/checks/main.zeo");
    std::fs::write(&command, "use wit; fn main() -> i32 { return 0; }").unwrap();
    let check = package.run(&["check", "package.toml"]);
    assert!(
        !check.status.success(),
        "generated WIT module leaked into command target"
    );
    assert!(String::from_utf8_lossy(&check.stderr).contains("wit"));
    std::fs::write(&command, "fn main() -> i32 { return 0; }").unwrap();

    std::fs::write(&wit, "package demo:api@0.1.0; world hello { import sum: func(value: s32) -> s32; export run: func(value: s32) -> s32; }").unwrap();
    let check = package.run(&["check", "package.toml", "--target", "a_zeo"]);
    assert!(
        !check.status.success(),
        "WIT edit must invalidate generated Zeo checks"
    );
    assert!(String::from_utf8_lossy(&check.stderr).contains("add"));
    let emit = package.run(&[
        "emit-c",
        "package.toml",
        "-o",
        "a_zeo-after-c",
        "--target",
        "a_zeo",
    ]);
    assert!(
        !emit.status.success(),
        "WIT edit must invalidate cached C emission"
    );
    assert!(String::from_utf8_lossy(&emit.stderr).contains("add"));
    let result = Session {
        target: Some("a_zeo".into()),
        ..Session::default()
    }
    .capture(&manifest, &Overlays::default())
    .analyze();
    assert!(result.diagnostics.render().contains("add"));
    std::fs::write(
        &zeo,
        "use wit; pub fn run(value: i32) -> i32 { return wit.sum(value); }",
    )
    .unwrap();
    let check = package.run(&["check", "package.toml"]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}
