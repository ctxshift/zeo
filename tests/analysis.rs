mod common;
use common::Workspace;
use std::sync::atomic::Ordering;
use zeo::analysis::{Overlays, Session, Settings};

#[test]
fn generated_wit_import_is_navigable_without_writing_to_the_project() {
    let workspace = Workspace::new("zeo-analysis");
    let manifest = workspace.0.join("package.toml");
    let source_path = workspace.0.join("src/app/main.zeo");
    std::fs::create_dir_all(source_path.parent().unwrap()).unwrap();
    std::fs::create_dir_all(workspace.0.join("wit")).unwrap();
    common::write_source(&manifest, "manifest-version = 1\n[package]\nname = 'wit-nav'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\nworld = 'demo:api/hello@0.1.0'\n").unwrap();
    common::write_source(workspace.0.join("wit/api.wit"), "package demo:api@0.1.0; world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }").unwrap();
    let source = "use wit; pub fn run(value: i32) -> i32 { return wit.add(value, 1); }";
    common::write_source(&source_path, source).unwrap();
    let result = Session::default()
        .capture(&manifest, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    let symbol = result
        .symbol_at(&source_path, source.find("add(value").unwrap())
        .unwrap();
    assert_eq!(symbol.name, "add");
    assert!(symbol.location.path.ends_with("generated.zeo"));
    assert!(result.document(&symbol.location.path).is_some());
    let generated = symbol.location.path.clone();
    assert!(generated.is_file());
    assert!(!generated.starts_with(&workspace.0));
    assert!(generated.components().any(|component| {
        component
            .as_os_str()
            .to_string_lossy()
            .starts_with("zeo-analysis-wit-")
    }));
    assert!(!workspace.join("build").exists());
    assert!(!workspace.join(".zeo-cache").exists());
    drop(result);
    assert!(!generated.exists());
}

#[test]
fn generated_wit_record_and_interface_function_are_navigable() {
    let workspace = Workspace::new("zeo-analysis");
    let manifest = workspace.0.join("package.toml");
    let source_path = workspace.0.join("src/app/main.zeo");
    std::fs::create_dir_all(source_path.parent().unwrap()).unwrap();
    std::fs::create_dir_all(workspace.0.join("wit")).unwrap();
    common::write_source(&manifest, "manifest-version = 1\n[package]\nname = 'wit-record-nav'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\nworld = 'demo:shapes/app@0.1.0'\n").unwrap();
    common::write_source(workspace.0.join("wit/api.wit"), "package demo:shapes@0.1.0; interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; } world app { import math; export run: func(value: s32) -> s32; }").unwrap();
    let source = "use wit; pub fn run(value: i32) -> i32 { const input = wit.MathPair { x: value, y: 1 }; const answer = wit.math_add(input); return answer.x + answer.y; }";
    common::write_source(&source_path, source).unwrap();
    let result = Session::default()
        .capture(&manifest, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    for (use_site, name) in [("MathPair {", "MathPair"), ("math_add(input)", "math_add")] {
        let symbol = result
            .symbol_at(&source_path, source.find(use_site).unwrap())
            .unwrap();
        assert_eq!(symbol.name, name);
        assert!(symbol.location.path.ends_with("generated.zeo"));
    }
}

#[cfg(any(unix, windows))]
#[test]
fn captured_document_lookup_survives_directory_alias_removal() {
    let workspace = Workspace::new("zeo-analysis");
    let directory = workspace.0.join("source");
    std::fs::create_dir(&directory).unwrap();
    let text = "fn main() -> i32 { return 42; }";
    common::write_source(directory.join("main.zeo"), text).unwrap();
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
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    common::write_source(&path, "fn main() -> i32 { return 42; }").unwrap();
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
fn analyzes_named_test_bodies_without_a_main_function() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    common::write_source(&path, "test \"broken\" { if 1 {} }\n").unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.diagnostics.render().contains("expected bool"));
    assert!(result.declarations.iter().any(|item| item.name == "broken"));
    common::write_source(&path, "test \"good\" {  }\n").unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
}

#[test]
fn analyzes_named_tests_in_imported_modules() {
    let workspace = Workspace::new("zeo-analysis");
    let root = workspace.0.join("main.zeo");
    let helper = workspace.0.join("helper/value.zeo");
    std::fs::create_dir(helper.parent().unwrap()).unwrap();
    common::write_source(
        &root,
        "use helper as h; fn main() -> i32 { return h.answer(); }",
    )
    .unwrap();
    common::write_source(
        &helper,
        "pub fn answer() -> i32 { return 42; }\ntest \"broken\" { if 42 {} }",
    )
    .unwrap();
    let result = Session::default()
        .capture(&root, &Overlays::default())
        .analyze();
    assert!(result.diagnostics.render().contains("expected bool"));
    common::write_source(
        &helper,
        "pub fn answer() -> i32 { return 42; }\ntest \"good\" {  }",
    )
    .unwrap();
    let result = Session::default()
        .capture(&root, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
}

#[test]
fn cancelled_snapshot_stops_analysis_without_affecting_another_session() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    common::write_source(&path, "fn main() -> i32 { return 42; }").unwrap();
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
fn semantic_symbols_follow_imports_and_shadowed_local_bindings() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    let helper = workspace.0.join("helper/lib.zeo");
    std::fs::create_dir(helper.parent().unwrap()).unwrap();
    let library = "pub fn answer() -> i32 { return 42; }";
    common::write_source(&helper, library).unwrap();
    let source = "use helper as h; fn main() -> i32 { const value = h.answer(); { const value = 1; const inner = value; } return value; }";
    common::write_source(&path, source).unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    let answer = result
        .symbol_at(&path, source.find("answer()").unwrap())
        .unwrap();
    assert_eq!(answer.name, "answer");
    assert_eq!(answer.location.path, helper);
    assert_eq!(answer.location.byte_start, library.find("answer").unwrap());
    let inner = result
        .symbol_at(&path, source.find("= value;").unwrap() + 2)
        .unwrap();
    let outer = result
        .symbol_at(&path, source.rfind("value;").unwrap())
        .unwrap();
    assert_eq!(inner.location.byte_start, source.find("value = 1").unwrap());
    assert_eq!(outer.location.byte_start, source.find("value = h").unwrap());
    assert_eq!(inner.detail, "value: i32");
}

#[test]
fn semantic_record_and_field_references_use_the_resolved_owner() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    let source = "struct First { value: i32 } struct Second { value: i32 } fn main() -> i32 { const item = Second { value: 42 }; return item.value; }";
    common::write_source(&path, source).unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    let ty = result
        .symbol_at(&path, source.find("= Second").unwrap() + 2)
        .unwrap();
    assert_eq!(ty.location.byte_start, source.find("Second").unwrap());
    let field = result
        .symbol_at(&path, source.rfind("value;").unwrap())
        .unwrap();
    assert_eq!(
        field.location.byte_start,
        source.find("Second { value").unwrap() + 9
    );
    assert_eq!(field.detail, "i32");
}

#[test]
fn semantic_generics_associated_items_and_generated_records_keep_source_origins() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    let source = include_str!("../examples/generics_comptime.zeo");
    common::write_source(&path, source).unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    for (usage, skip, definition) in [
        ("add::<i32>", 0, "fn add<"),
        ("total(value)", 0, "comptime fn total("),
        ("= Packet", 2, "comptime struct Packet"),
        ("Self.BONUS", 5, "const BONUS"),
        ("-> Self.Output", 8, "type Output"),
        (
            "Self.normalize(Self.read",
            5,
            "fn normalize(value: Self.Output)",
        ),
    ] {
        let symbols = result.symbols_at(&path, source.find(usage).unwrap() + skip);
        let symbol = symbols
            .iter()
            .find(|symbol| {
                source.find(definition).is_some_and(|start| {
                    symbol.location.byte_start >= start
                        && symbol.location.byte_start < start + definition.len()
                })
            })
            .unwrap_or_else(|| panic!("no symbol at {usage}: {symbols:?}"));
        let expected = source.find(definition).unwrap() + definition.rfind(&symbol.name).unwrap();
        assert_eq!(symbol.location.byte_start, expected, "{usage}: {symbol:?}");
        assert_eq!(symbol.location.path, path);
    }
    for symbol in result.symbols() {
        assert!(result.document(&symbol.location.path).is_some());
    }
}

#[test]
fn generated_fields_navigate_to_the_builder_in_the_correct_file() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    let source = "struct Original { x: i32 } schema Fields = reflect.fields(Original); comptime struct Made = reflect.record(Fields); fn main() -> i32 { const value = Made { x: 42 }; return value.x; }";
    common::write_source(&path, source).unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    let symbol = result
        .symbol_at(&path, source.rfind("x;").unwrap())
        .unwrap();
    assert_eq!(symbol.location.byte_start, source.find("Made =").unwrap());
}

#[test]
fn semantic_trivia_compound_fields_and_cross_file_generation() {
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    let helper = workspace.0.join("helper/lib.zeo");
    std::fs::create_dir(helper.parent().unwrap()).unwrap();
    let library = "pub fn value() -> i32 { return 42; } struct Original { x: i32 } pub schema Fields = reflect.fields(Original);";
    common::write_source(&helper, library).unwrap();
    let source = "use helper as h; struct Array { values: [i32; 2] } comptime struct Made = reflect.record(h.Fields); fn main() -> i32 { const a = Array { values: [1, 2] }; const item = Made { x: h /* π */ . value() }; return item /* π */ . x + a . values[0]; }";
    common::write_source(&path, source).unwrap();
    let result = Session::default()
        .capture(&path, &Overlays::default())
        .analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
    let value = result
        .symbol_at(&path, source.find("value()").unwrap())
        .unwrap();
    assert_eq!(value.location.path, helper);
    let alias = result
        .symbol_at(&path, source.find("h /*").unwrap())
        .unwrap();
    assert_eq!(alias.location.byte_start, source.find("h;").unwrap());
    let field = result
        .symbol_at(&path, source.rfind("x +").unwrap())
        .unwrap();
    assert_eq!(field.location.path, path);
    assert_eq!(field.location.byte_start, source.find("Made =").unwrap());
    let array = result
        .symbol_at(&path, source.rfind("values[").unwrap())
        .unwrap();
    assert_eq!(array.detail, "[i32; 2]");
}

#[test]
fn saved_diagnostics_match_cli_and_unsaved_sibling_modules_use_frozen_text() {
    let workspace = Workspace::new("zeo-analysis");
    let main = workspace.0.join("main.zeo");
    let sibling = workspace.0.join("helper/value.zeo");
    std::fs::create_dir(sibling.parent().unwrap()).unwrap();
    common::write_source(
        &main,
        "use helper; fn main() -> i32 { return helper.value(); }",
    )
    .unwrap();
    common::write_source(&sibling, "pub fn value() -> i32 { return true; }").unwrap();
    let session = Session::default();
    let saved = session.capture(&main, &Overlays::default()).analyze();
    let cli = common::zeo_bin()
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
    common::write_source(&sibling, "pub fn value() -> bool { return true; }").unwrap();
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
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    common::write_source(&path, "fn choose() -> i32 { if intrinsic.comptime.pointer_bits() != intrinsic.comptime.input.expected() { while true {} } return 42; } fn main() -> i32 { return intrinsic.comptime.eval(choose()); }").unwrap();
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
    common::write_source(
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
    let workspace = Workspace::new("zeo-analysis");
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
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("main.zeo");
    common::write_source(&path, "struct Item { value: i32 } fn valid(value: &Item) -> i32 { return value.value; } fn main() -> i32 { return true; }").unwrap();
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
fn integration_target_editor_reports_private_imports() {
    let workspace = Workspace::new("zeo-analysis");
    let manifest = workspace.0.join("package.toml");
    let app = workspace.0.join("src/app");
    let tests = workspace.0.join("src/tests/api");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&tests).unwrap();
    common::write_source(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'editor'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.verify_api]\nkind = 'executable'\nroot-module = 'tests.api'\nintegration-test = true\n",
    )
    .unwrap();
    common::write_source(app.join("main.zeo"), "pub fn open() -> i32 { return 42; }\nprivate fn hidden() -> i32 { return 7; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let test_file = tests.join("main.zeo");
    common::write_source(
        &test_file,
        "use app;\ntest \"API\" { if !(app.hidden() == 7) { return Result.Err(1); } }\n",
    )
    .unwrap();
    let session = Session {
        target: Some("verify_api".into()),
        ..Session::default()
    };
    let result = session.capture(&manifest, &Overlays::default()).analyze();
    assert!(
        result.diagnostics.render().contains("not visible"),
        "{}",
        result.diagnostics.render()
    );
    assert!(result.document(&test_file).is_some());
    common::write_source(
        &test_file,
        "use app;\ntest \"API\" { if !(app.open() == 42) { return Result.Err(1); } }\n",
    )
    .unwrap();
    let result = session.capture(&manifest, &Overlays::default()).analyze();
    assert!(result.is_complete(), "{}", result.diagnostics.render());
}

#[test]
fn manifest_editor_checks_paired_test_files() {
    let workspace = Workspace::new("zeo-analysis");
    let manifest = workspace.0.join("package.toml");
    let app_dir = workspace.0.join("src/app");
    std::fs::create_dir_all(&app_dir).unwrap();
    common::write_source(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'editor'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(app_dir.join("main.zeo"), "fn main() -> i32 { return 0; }").unwrap();
    let sidecar = app_dir.join("main_test.zeo");
    common::write_source(&sidecar, "test \"invalid expectation\" { if 42 {} }").unwrap();
    let session = Session {
        target: Some("app".into()),
        ..Session::default()
    };
    let result = session.capture(&manifest, &Overlays::default()).analyze();
    assert!(
        result.diagnostics.render().contains("expected bool, found"),
        "{}",
        result.diagnostics.render()
    );
    assert!(result.document(&sidecar).is_some());
}

#[test]
fn manifest_targets_are_explicit_and_analysis_does_not_run_build_steps() {
    let workspace = Workspace::new("zeo-analysis");
    let manifest = workspace.0.join("package.toml");
    std::fs::create_dir_all(workspace.0.join("src/app")).unwrap();
    std::fs::create_dir_all(workspace.0.join("src/lib")).unwrap();
    common::write_source(
        workspace.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return true; }",
    )
    .unwrap();
    common::write_source(
        workspace.0.join("src/lib/api.zeo"),
        "export C fn answer() -> i32 { return 42; }",
    )
    .unwrap();
    let text = "manifest-version = 1\n[package]\nname = 'editor'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.lib]\nkind = 'static-library'\nroot-module = 'lib'\n";
    common::write_source(&manifest, text).unwrap();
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
    common::write_source(&manifest, format!("{text}[build-steps.generate]\ntool = 'must-not-execute'\ncache = false\noutputs.generated = 'output.zeo'\n")).unwrap();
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
    let workspace = Workspace::new("zeo-analysis");
    let dependency = workspace.0.join("dependency");
    std::fs::create_dir_all(&dependency).unwrap();
    let manifest = workspace.0.join("package.toml");
    common::write_source(&manifest, "manifest-version = 1\n[package]\nname = 'root'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = 'dependency'\n").unwrap();
    common::write_source(dependency.join("package.toml"), "manifest-version = 1\n[package]\nname = 'dependency'\nversion = '0.1.0'\nsource-root = '.'\n").unwrap();
    common::write_source(
        workspace.0.join("main.zeo"),
        "use dep; fn main() -> i32 { return dep.value(); }",
    )
    .unwrap();
    let value = dependency.join("value.zeo");
    common::write_source(&value, "pub fn value() -> i32 { return 42; }").unwrap();
    let session = Session::default();
    let missing = session.capture(&manifest, &Overlays::default()).analyze();
    assert!(missing.diagnostics.render().contains("missing lockfile"));
    assert!(!workspace.0.join("package.lock").exists());
    let lock = common::zeo_bin()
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
    let workspace = Workspace::new("zeo-analysis");
    let path = workspace.0.join("unicode.zeo");
    for text in [
        "// \u{1f4a1}\r\nfn first() -> i32 { return 1; }\r\nfn main(\r\n",
        "fn available() -> i32 { return 1; } /* unterminated",
        "resource struct Thing { value: i32 } fn main() -> i32 { const value = Thing { value: 1 }; return 0; }",
        "fn bad() -> i32 { return false; } fn also_bad() -> bool { return 42; } fn main() -> i32 { return 0; }",
    ] {
        common::write_source(&path, text).unwrap();
        let result = Session::default()
            .capture(&path, &Overlays::default())
            .analyze();
        let cli = common::zeo_bin()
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

#[test]
fn target_membership_follows_overlaid_zeo_imports_without_loading_foreign_headers() {
    let workspace = Workspace::new("zeo-analysis-membership");
    let manifest = workspace.join("package.toml");
    let source = workspace.join("src/app/main.zeo");
    let nested = workspace.join("src/shared/nested/main.zeo");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::create_dir_all(nested.parent().unwrap()).unwrap();
    common::write_source(&manifest, "manifest-version = 1\n[package]\nname = 'source-membership'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n").unwrap();
    common::write_source(&source, "fn main() -> i32 { return 0; }").unwrap();
    common::write_source(&nested, "pub fn nested() -> i32 { return 42; }").unwrap();
    let mut overlays = Overlays::default();
    overlays
        .set(
            &source,
            1,
            concat!(
                "cpp import cpp_api from \"missing.hpp\" { answer; }\n",
                "c import c_api from \"missing.h\" { answer; }\n",
                "use shared.nested;\n",
                "fn main() -> i32 { return nested.nested(); }\n",
            ),
        )
        .unwrap();
    let session = Session::default();
    assert!(session.target_contains_document(&manifest, &overlays, &nested));
    let analysis = session.capture(&manifest, &overlays).analyze();
    let diagnostics = analysis.diagnostics.render();
    assert!(diagnostics.contains("missing.hpp"), "{diagnostics}");
    assert!(diagnostics.contains("missing.h"), "{diagnostics}");
    assert!(!workspace.join(".zeo-cache").exists());
}
