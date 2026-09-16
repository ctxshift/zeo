use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use zeo::analysis::{Overlays, Session, Settings};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo analysis {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn captured_document_lookup_survives_directory_alias_removal() {
    let workspace = Workspace::new();
    let directory = workspace.0.join("source");
    std::fs::create_dir(&directory).unwrap();
    let text = "fn main() -> i32 { return 42; }";
    std::fs::write(directory.join("main.zeo"), text).unwrap();
    let alias = workspace.0.join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&directory, &alias).unwrap();
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&alias)
            .arg(&directory)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    let path = alias.join("main.zeo");
    let snapshot = Session::default().capture(&path, &Overlays::default());
    #[cfg(unix)]
    std::fs::remove_file(&alias).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(&alias).unwrap();
    let result = snapshot.analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    assert_eq!(result.document(&path).unwrap().text, text);
    assert_eq!(
        result.document(&result.declarations[0].path).unwrap().text,
        text
    );
}

#[test]
fn analyzes_a_saved_file_without_native_tools_or_build_artifacts() {
    let workspace = Workspace::new();
    let path = workspace.0.join("main.zeo");
    std::fs::write(&path, "fn main() -> i32 { return 42; }").unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(
        result.diagnostics.diagnostics.is_empty(),
        "{}",
        result.diagnostics.render()
    );
    assert!(result.is_complete());
    assert_eq!(result.declarations[0].name, "main");
    assert_eq!(std::fs::read_dir(&workspace.0).unwrap().count(), 1);
}

#[test]
fn cancelled_snapshot_stops_analysis_without_affecting_another_session() {
    let workspace = Workspace::new();
    let path = workspace.0.join("main.zeo");
    std::fs::write(&path, "fn main() -> i32 { return 42; }").unwrap();
    let session = Session::default();
    let snapshot = session.capture(&path, &Overlays::default());
    session.settings.cancellation.store(true, Ordering::Relaxed);
    let result = snapshot.analyze();
    assert!(!result.is_complete());
    assert!(result.diagnostics.render().contains("cancelled"));
    assert!(
        Session::default()
            .capture(&path, &Overlays::default())
            .analyze()
            .is_complete()
    );
}

#[test]
fn saved_diagnostics_match_cli_and_unsaved_sibling_modules_use_frozen_text() {
    let workspace = Workspace::new();
    let main = workspace.0.join("main.zeo");
    let sibling = workspace.0.join("helper/value.zeo");
    std::fs::create_dir(sibling.parent().unwrap()).unwrap();
    std::fs::write(
        &main,
        "use helper; fn main() -> i32 { return helper.value(); }",
    )
    .unwrap();
    std::fs::write(&sibling, "pub fn value() -> i32 { return true; }").unwrap();
    let session = Session::default();
    let saved = session.capture(&main, &Overlays::default()).analyze();
    let cli = std::process::Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(["emit-c"])
        .arg(&main)
        .arg("-o")
        .arg(workspace.0.join("unused.c"))
        .arg("--diagnostic-format=json")
        .output()
        .unwrap();
    assert!(!cli.status.success());
    assert_eq!(
        serde_json::to_value(&saved.diagnostics).unwrap(),
        serde_json::from_slice::<serde_json::Value>(&cli.stderr).unwrap()
    );

    let mut overlays = Overlays::default();
    overlays
        .set(&sibling, 7, "pub fn value() -> i32 { return 42; }")
        .unwrap();
    let snapshot = session.capture(&main, &overlays);
    overlays
        .set(&sibling, 8, "pub fn value() -> i32 { return false; }")
        .unwrap();
    std::fs::write(&sibling, "pub fn value() -> bool { return true; }").unwrap();
    let analyzed = snapshot.analyze();
    assert!(analyzed.is_complete(), "{}", analyzed.diagnostics.render());
    let document = analyzed.document(&sibling).unwrap();
    assert_eq!(document.version, Some(7));
    assert_eq!(document.text, "pub fn value() -> i32 { return 42; }");
    assert!(!session.capture(&main, &overlays).analyze().is_complete());
    assert!(!workspace.0.join("unused.c").exists());
}

#[test]
fn sessions_isolate_target_width_inputs_and_comptime_limits() {
    let workspace = Workspace::new();
    let path = workspace.0.join("main.zeo");
    std::fs::write(&path, "fn choose() -> i32 { if comptime.pointer_bits() != comptime.input.expected() { while true {} } return 42; } fn main() -> i32 { return comptime.eval(choose()); }").unwrap();
    let session = |bits, expected| Session {
        settings: Settings {
            pointer_bits: bits,
            steps: 100,
            inputs: [("expected".into(), expected)].into(),
            ..Settings::default()
        },
        ..Session::default()
    };
    let small = session(16, "16".into());
    let large = session(64, "64".into());
    let invalid = session(32, "16".into());
    std::thread::scope(|scope| {
        for session in [&small, &large, &invalid, &large, &small] {
            let path = &path;
            scope.spawn(move || {
                let result = session.capture(path, &Overlays::default()).analyze();
                assert_eq!(
                    result.is_complete(),
                    session.settings.pointer_bits != 32,
                    "{}",
                    result.diagnostics.render()
                );
                if session.settings.pointer_bits == 32 {
                    assert!(result.diagnostics.render().contains("limit"));
                }
            });
        }
    });
    std::fs::write(
        &path,
        "fn main() -> i32 { const big: usize = 70000; return 42; }",
    )
    .unwrap();
    assert!(
        !small
            .capture(&path, &Overlays::default())
            .analyze()
            .is_complete()
    );
    assert!(
        large
            .capture(&path, &Overlays::default())
            .analyze()
            .is_complete()
    );
}

#[test]
fn preserves_declarations_and_unsaved_membership_when_a_file_is_incomplete() {
    let workspace = Workspace::new();
    let path = workspace.0.join("main.zeo");
    let extra = workspace.0.join("extra.zeo");
    let mut overlays = Overlays::default();
    overlays
        .set(
            &path,
            1,
            "struct Item { value: i32 } fn available() -> i32 { return 42; } fn unfinished(",
        )
        .unwrap();
    overlays
        .set(&extra, 2, "fn another() -> i32 { return true; }")
        .unwrap();
    let result = Session::default()
        .capture(&workspace.0, &overlays)
        .analyze();
    assert!(!result.is_complete());
    for name in ["Item", "available", "another"] {
        assert!(
            result.declarations.iter().any(|d| d.name == name),
            "missing {name}"
        );
    }
    assert!(result.declarations.iter().all(|d| !d.checked));
    assert_eq!(result.document(&path).unwrap().version, Some(1));
    assert_eq!(std::fs::read_dir(&workspace.0).unwrap().count(), 0);
    overlays.remove(&extra).unwrap();
    let result = Session::default()
        .capture(&workspace.0, &overlays)
        .analyze();
    assert!(!result.declarations.iter().any(|d| d.name == "another"));
}

#[test]
fn retains_resolved_signatures_when_a_function_body_has_errors() {
    let workspace = Workspace::new();
    let path = workspace.0.join("main.zeo");
    std::fs::write(&path, "struct Item { value: i32 } fn valid(value: &Item) -> i32 { return value.value; } fn main() -> i32 { return true; }").unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(!result.is_complete());
    let declaration = result
        .declarations
        .iter()
        .find(|d| d.name == "valid")
        .unwrap();
    assert!(!declaration.checked);
    assert_eq!(declaration.signature.as_ref().unwrap().result, "i32");
    assert_eq!(declaration.signature.as_ref().unwrap().parameters.len(), 1);
}

#[test]
fn manifest_targets_are_explicit_and_analysis_does_not_run_build_steps() {
    let workspace = Workspace::new();
    let manifest = workspace.0.join("package.toml");
    std::fs::create_dir_all(workspace.0.join("src/app")).unwrap();
    std::fs::create_dir_all(workspace.0.join("src/lib")).unwrap();
    std::fs::write(
        workspace.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return true; }",
    )
    .unwrap();
    std::fs::write(
        workspace.0.join("src/lib/api.zeo"),
        "export C fn answer() -> i32 { return 42; }",
    )
    .unwrap();
    let text = "manifest-version = 1\n[package]\nname = 'editor'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.lib]\nkind = 'static-library'\nroot-module = 'lib'\n";
    std::fs::write(&manifest, text).unwrap();
    let library = Session {
        target: Some("lib".into()),
        ..Session::default()
    };
    let app = Session {
        target: Some("app".into()),
        ..Session::default()
    };
    let result = library.capture(&manifest, &Overlays::default()).analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    let api = workspace.0.join("src/lib/api.zeo");
    let unsaved = workspace.0.join("src/lib/new.zeo");
    let mut overlays = Overlays::default();
    overlays
        .set(&api, 9, "export C fn answer() -> i32 { return helper(); }")
        .unwrap();
    overlays
        .set(&unsaved, 10, "fn helper() -> i32 { return 42; }")
        .unwrap();
    let result = library.capture(&manifest, &overlays).analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    assert_eq!(result.document(&api).unwrap().version, Some(9));
    assert!(result.declarations.iter().any(|d| d.name == "helper"));
    assert!(
        !app.capture(&manifest, &Overlays::default())
            .analyze()
            .is_complete()
    );
    assert!(
        !Session::default()
            .capture(&manifest, &Overlays::default())
            .analyze()
            .is_complete()
    );
    std::fs::write(&manifest, format!("{text}[build-steps.generate]\ntool = 'must-not-execute'\ncache = false\noutputs.generated = 'output.zeo'\n")).unwrap();
    let result = library.capture(&manifest, &Overlays::default()).analyze();
    assert!(
        result.diagnostics.render().contains("build steps"),
        "{}",
        result.diagnostics.render()
    );
    for artifact in [".zeo-cache", ".zeo-packages", "package.lock", "output.zeo"] {
        assert!(!workspace.0.join(artifact).exists());
    }
}

#[test]
fn resolves_locked_dependencies_read_only_and_reports_missing_sources() {
    let workspace = Workspace::new();
    let dependency = workspace.0.join("dependency");
    std::fs::create_dir_all(&dependency).unwrap();
    let manifest = workspace.0.join("package.toml");
    std::fs::write(&manifest, "manifest-version = 1\n[package]\nname = 'root'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = 'dependency'\n").unwrap();
    std::fs::write(dependency.join("package.toml"), "manifest-version = 1\n[package]\nname = 'dependency'\nversion = '0.1.0'\nsource-root = '.'\n").unwrap();
    std::fs::write(
        workspace.0.join("main.zeo"),
        "use dep; fn main() -> i32 { return dep.value(); }",
    )
    .unwrap();
    let value = dependency.join("value.zeo");
    std::fs::write(&value, "pub fn value() -> i32 { return 42; }").unwrap();
    let session = Session::default();
    let missing = session.capture(&manifest, &Overlays::default()).analyze();
    assert!(missing.diagnostics.render().contains("missing lockfile"));
    assert!(!workspace.0.join("package.lock").exists());
    let lock = std::process::Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let original_lock = std::fs::read(workspace.0.join("package.lock")).unwrap();
    let mut overlays = Overlays::default();
    overlays
        .set(&value, 5, "pub fn value() -> i32 { return false; }")
        .unwrap();
    let bad = session.capture(&manifest, &overlays).analyze();
    assert!(!bad.is_complete());
    assert_eq!(bad.document(&value).unwrap().version, Some(5));
    overlays.remove(&value).unwrap();
    assert!(
        session
            .capture(&manifest, &overlays)
            .analyze()
            .is_complete()
    );
    std::fs::remove_file(&value).unwrap();
    assert!(
        !session
            .capture(&manifest, &overlays)
            .analyze()
            .is_complete()
    );
    assert_eq!(
        original_lock,
        std::fs::read(workspace.0.join("package.lock")).unwrap()
    );
    assert!(!workspace.0.join(".zeo-cache").exists());
    assert!(!workspace.0.join(".zeo-packages").exists());
}

#[test]
fn syntax_and_ownership_diagnostics_keep_cli_ranges_and_related_locations() {
    let workspace = Workspace::new();
    let path = workspace.0.join("unicode.zeo");
    for text in [
        "// \u{1f4a1}\r\nfn first() -> i32 { return 1; }\r\nfn main(\r\n",
        "fn available() -> i32 { return 1; } /* unterminated",
        "resource struct Thing { value: i32 } fn main() -> i32 { const value = new Thing { value: 1 }; return 0; }",
        "fn bad() -> i32 { return false; } fn also_bad() -> bool { return 42; } fn main() -> i32 { return 0; }",
    ] {
        std::fs::write(&path, text).unwrap();
        let result = Session::default()
            .capture(&path, &Overlays::default())
            .analyze();
        let cli = std::process::Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(&path)
            .arg("-o")
            .arg(workspace.0.join("unused.c"))
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        assert!(!cli.status.success());
        assert_eq!(
            serde_json::to_value(&result.diagnostics).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&cli.stderr).unwrap()
        );
        assert!(!result.is_complete());
    }
}
