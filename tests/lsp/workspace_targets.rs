use crate::common::{self, Workspace};
use crate::{Client, LspWorkspaceExt};
use serde_json::json;

#[test]
fn multi_target_manifest_selects_open_document_target() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = \"editor-trial\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n[targets.test_app]\nkind = \"executable\"\nroot-module = \"tests.app\"\n",
    );
    project.write("src/app/main.zeo", "fn main() -> i32 { return 0; }");
    project.write("src/tests/app/main.zeo", "test \"bad type\" { if 1 {} }");
    let uri = project.uri("src/app/main.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":"fn main() -> i32 { return 0; }"}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let test_uri = project.uri("src/tests/app/main.zeo");
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":test_uri,"version":1,"text":"test \"bad type\" { if 1 {} }"}}),
    );
    let diagnostics = client.diagnostics(&test_uri, 1);
    assert!(
        diagnostics.to_string().contains("expected bool, found"),
        "{diagnostics}"
    );
    client.shutdown();
}

#[test]
fn multi_target_manifest_selects_target_importing_shared_document() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'editor-trial'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.first]\nkind = 'executable'\nroot-module = 'tests.first'\nintegration-test = true\n[targets.second]\nkind = 'executable'\nroot-module = 'tests.second'\nintegration-test = true\n",
    );
    project.write("src/tests/first/first.zeo", "test \"first\" {  }");
    project.write(
        "src/tests/second/second.zeo",
        "use shared; test \"second\" { if !(shared.value() == 42) { return Result.Err(1); } }",
    );
    let source = "pub fn value() -> i32 { return true; }";
    project.write("src/shared/shared.zeo", source);
    let uri = project.uri("src/shared/shared.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    assert!(
        diagnostics.to_string().contains("expected i32, found bool"),
        "{diagnostics}"
    );
    assert!(!diagnostics.to_string().contains("select a manifest target"));
    client.shutdown();
}

#[test]
fn multi_target_manifest_analyzes_unreferenced_unit_module() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'editor-trial'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.first]\nkind = 'executable'\nroot-module = 'tests.first'\nintegration-test = true\n[targets.second]\nkind = 'executable'\nroot-module = 'tests.second'\nintegration-test = true\n",
    );
    project.write("src/tests/first/first.zeo", "test \"first\" {  }");
    project.write("src/tests/second/second.zeo", "test \"second\" {  }");
    let source = "fn value() -> i32 { return true; }";
    project.write("src/standalone/standalone.zeo", source);
    let uri = project.uri("src/standalone/standalone.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    assert!(
        diagnostics.to_string().contains("expected i32, found bool"),
        "{diagnostics}"
    );
    assert!(!diagnostics.to_string().contains("select a manifest target"));
    client.shutdown();
}

#[test]
fn multi_target_manifest_analyzes_unit_sidecar_without_entry_errors() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'editor-trial'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.integration]\nkind = 'executable'\nroot-module = 'tests.integration'\nintegration-test = true\n[targets.other]\nkind = 'executable'\nroot-module = 'tests.other'\nintegration-test = true\n",
    );
    project.write(
        "src/tests/integration/integration.zeo",
        "test \"integration\" {  }",
    );
    project.write("src/tests/other/other.zeo", "test \"other\" {  }");
    project.write(
        "src/standalone/standalone.zeo",
        "fn value() -> i32 { return 42; }",
    );
    let sidecar = "test \"private helper\" { if !(value() == 42) { return Result.Err(1); } }";
    project.write("src/standalone/standalone_test.zeo", sidecar);
    let uri = project.uri("src/standalone/standalone_test.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":sidecar}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    client.shutdown();
}

#[test]
fn unsaved_imports_restore_disk_on_close_without_spurious_entry_errors() {
    let project = Workspace::new("zeo lsp ü");
    let main = project.uri("main.zeo");
    let helper = project.uri("helper/value.zeo");
    project.write("helper/value.zeo", "pub fn value() -> i32 { return true; }");
    let mut client = Client::new();
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":main,"version":1,"text":"use helper; fn main() -> i32 { return helper.value(); }"}}));
    loop {
        let message = client.receive();
        if message["params"]["uri"] == helper {
            assert!(
                !message["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            break;
        }
    }
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":helper,"version":1,"text":"pub fn value() -> i32 { return 42; }"}}));
    assert_eq!(client.diagnostics(&helper, 1), json!([]));
    client.notify(
        "textDocument/didClose",
        json!({"textDocument":{"uri":helper}}),
    );
    loop {
        let message = client.receive();
        if message["params"]["uri"] == helper && message["params"].get("version").is_none() {
            assert!(
                !message["params"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            break;
        }
    }
    std::fs::remove_file(project.0.join("helper/value.zeo")).unwrap();
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":helper,"type":3}]}),
    );
    let mut cleared = false;
    let mut missing = false;
    while !cleared || !missing {
        let message = client.receive();
        if message["params"]["uri"] == helper {
            assert_eq!(message["params"]["diagnostics"], json!([]));
            cleared = true;
        }
        if message["params"]["uri"] == main
            && !message["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty()
        {
            missing = true;
        }
    }
    client.shutdown();
    assert!(!project.0.join(".zeo-cache").exists());
}

#[test]
fn unsaved_diagnostics_use_utf16_and_clear_after_fix() {
    let mut client = Client::new();
    let uri = "untitled:unicode.zeo";
    client.notify("textDocument/didOpen", json!({"textDocument":{"uri":uri,"languageId":"zeo","version":1,"text":"// 🦀\r\nfn main() -> i32 { /* 🦀 */ return true; }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    assert_eq!(diagnostics.as_array().unwrap().len(), 1);
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({"line":1,"character":35})
    );
    client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { return 42; }"}]}));
    assert_eq!(client.diagnostics(uri, 2), json!([]));
    client.shutdown();
}

#[test]
fn workspace_targets_are_isolated_and_removal_clears_diagnostics() {
    let small = Workspace::new("zeo lsp ü");
    let large = Workspace::new("zeo lsp ü");
    let small_root = small.uri("");
    let large_root = large.uri("");
    let mut client = Client::initialize(
        json!({"capabilities":{},"workspaceFolders":[{"uri":small_root},{"uri":large_root}],"initializationOptions":{"projects":{small_root.clone():{"pointerBits":16},large_root.clone():{"pointerBits":64}}}}),
    );
    let source = "fn main() -> i32 { const value: usize = 70000; return 42; }";
    let small_uri = small.uri("main.zeo");
    let large_uri = large.uri("main.zeo");
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":small_uri,"version":1,"text":source}}),
    );
    assert!(
        !client
            .diagnostics(&small_uri, 1)
            .as_array()
            .unwrap()
            .is_empty()
    );
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":large_uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&large_uri, 1), json!([]));
    client.notify(
        "workspace/didChangeWorkspaceFolders",
        json!({"event":{"removed":[{"uri":small_root}],"added":[]}}),
    );
    loop {
        let message = client.receive();
        if message["params"]["uri"] == small_uri && message["params"].get("version").is_none() {
            assert_eq!(message["params"]["diagnostics"], json!([]));
            break;
        }
    }
    client.shutdown();
}

#[test]
fn an_imported_workspace_still_uses_its_own_target_settings() {
    let app = Workspace::new("zeo lsp ü");
    let dependency = Workspace::new("zeo lsp ü");
    dependency.write("package.toml","manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n");
    let source = "pub fn value() -> i32 { const big: usize = 70000; return 42; } fn main() -> i32 { return value(); }";
    dependency.write("src/main.zeo", source);
    app.write("package.toml",&format!("manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = {}\n",serde_json::to_string(&dependency.0).unwrap()));
    let main = "use dep; fn main() -> i32 { return dep.value(); }";
    app.write("main.zeo", main);
    for project in [&app, &dependency] {
        let output = common::zeo_bin()
            .arg("lock")
            .arg(project.0.join("package.toml"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let app_root = app.uri("");
    let dep_root = dependency.uri("");
    let app_uri = app.uri("main.zeo");
    let dep_uri = dependency.uri("src/main.zeo");
    let mut client = Client::initialize(
        json!({"capabilities":{},"workspaceFolders":[{"uri":app_root},{"uri":dep_root}],"initializationOptions":{"projects":{app_root.clone():{"pointerBits":64},dep_root.clone():{"pointerBits":16}}}}),
    );
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":app_uri,"version":1,"text":main}}),
    );
    assert_eq!(client.diagnostics(&app_uri, 1), json!([]));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":dep_uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&dep_uri, 1);
    assert!(
        diagnostics.to_string().contains("outside usize range"),
        "{diagnostics}"
    );
    client.shutdown();
}

#[test]
fn newest_dependency_version_wins_and_outdated_changes_are_ignored() {
    let project = Workspace::new("zeo lsp ü");
    let main = project.uri("main.zeo");
    let helper = project.uri("helper/value.zeo");
    let mut client = Client::new();
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":main,"version":1,"text":"use helper; fn main() -> i32 { return helper.value(); }"}}));
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":helper,"version":1,"text":"pub fn value() -> i32 { return true; }"}}));
    assert!(
        !client
            .diagnostics(&helper, 1)
            .as_array()
            .unwrap()
            .is_empty()
    );
    for version in 2..40 {
        client.notify("textDocument/didChange",json!({"textDocument":{"uri":helper,"version":version},"contentChanges":[{"text":"pub fn value() -> i32 { return false; }"}]}));
    }
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":helper,"version":40},"contentChanges":[{"text":"pub fn value() -> i32 { return 42; }"}]}));
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":helper,"version":39},"contentChanges":[{"text":"pub fn value() -> i32 { return false; }"}]}));
    assert_eq!(client.diagnostics(&helper, 40), json!([]));
    client.notify("workspace/didChangeWatchedFiles", json!({"changes":[]}));
    assert_eq!(client.diagnostics(&helper, 40), json!([]));
    client.shutdown();
}

#[test]
fn watched_inputs_reload_and_project_errors_do_not_write_files() {
    let project = Workspace::new("zeo lsp ü");
    project.write("choice.txt", "true");
    let uri = project.uri("main.zeo");
    let root = project.uri("");
    let mut client = Client::initialize(
        json!({"capabilities":{},"rootUri":root,"initializationOptions":{"comptimeInputs":{"choice":"choice.txt"}}}),
    );
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"use intrinsic; fn main() -> i32 { return intrinsic.comptime.input.choice(); }"}}));
    assert!(!client.diagnostics(&uri, 1).as_array().unwrap().is_empty());
    project.write("choice.txt", "42");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":project.uri("choice.txt"),"type":2}]}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    project.write("package.toml","manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\nmissing = { path = 'missing' }\n");
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes":[{"uri":project.uri("package.toml"),"type":1}]}),
    );
    let missing = client.diagnostics(&uri, 1);
    assert!(missing.to_string().contains("lockfile"), "{missing}");
    client.shutdown();
    assert!(!project.0.join("package.lock").exists());
    assert!(!project.0.join(".zeo-packages").exists());
    assert!(!project.0.join(".zeo-cache").exists());
}

#[test]
fn ownership_related_locations_and_close_clearing_use_editor_uri() {
    let mut client = Client::new();
    let uri = "untitled:ownership.zeo";
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"use intrinsic; resource struct Thing { value: i32 }\r\nfn main() -> i32 { const value = Thing { value: 1 }; intrinsic.ownership.leak(move value); return value.value; }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    let related: Vec<_> = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["relatedInformation"].as_array().unwrap())
        .collect();
    assert!(!related.is_empty(), "{diagnostics}");
    assert!(related.iter().all(|label| label["location"]["uri"] == uri));
    client.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}));
    loop {
        let message = client.receive();
        if message["params"]["uri"] == uri {
            assert_eq!(message["params"]["diagnostics"], json!([]));
            break;
        }
    }
    client.shutdown();
}

#[test]
fn comptime_is_bounded_and_server_recovers_from_an_invalid_program() {
    let mut client = Client::initialize(
        json!({"capabilities":{},"initializationOptions":{"comptimeSteps":100}}),
    );
    let uri = "untitled:loop.zeo";
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"use intrinsic; fn loop_forever() -> i32 { while true {} return 0; } fn main() -> i32 { return intrinsic.comptime.eval(loop_forever()); }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    assert!(diagnostics.to_string().contains("limit"), "{diagnostics}");
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { return 0; }"}]}));
    assert_eq!(client.diagnostics(uri, 2), json!([]));
    client.shutdown();
}

#[test]
fn shared_module_prefers_host_target_and_respects_explicit_freestanding_wasm() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'typhon'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.typhon]\nkind = 'static-library'\nroot-module = 'typhon'\n[targets.wasm32]\nkind = 'shared-library'\nplatform = 'wasm32-freestanding'\nroot-module = 'typhon'\n[targets.wasm64]\nkind = 'shared-library'\nplatform = 'wasm64-freestanding'\nroot-module = 'typhon'\n",
    );
    let mod_source = "use intrinsic;\nexport C fn answer() -> i32 {\n    comptime if (intrinsic.comptime.is_wasm()) {\n        return 32;\n    }\n    return 64;\n}\n";
    let test_source = "use intrinsic;\ntest \"host sidecar fs check\" {\n    const sz = intrinsic.fs.stat_size(\"missing\");\n    match sz { _ => {} }\n}\n";
    project.write("src/typhon/mod.zeo", mod_source);
    project.write("src/typhon/mod_test.zeo", test_source);
    let mod_uri = project.uri("src/typhon/mod.zeo");
    let test_uri = project.uri("src/typhon/mod_test.zeo");
    let root = project.uri("");

    let mut host_client = Client::initialize(json!({"capabilities":{},"rootUri":root}));
    host_client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":mod_uri,"version":1,"text":mod_source}}),
    );
    assert_eq!(host_client.diagnostics(&mod_uri, 1), json!([]));
    host_client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":test_uri,"version":1,"text":test_source}}),
    );
    assert_eq!(host_client.diagnostics(&test_uri, 1), json!([]));
    host_client.shutdown();

    let mut wasm_client = Client::initialize(
        json!({"capabilities":{},"rootUri":root,"initializationOptions":{"target":"wasm32"}}),
    );
    wasm_client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":mod_uri,"version":1,"text":mod_source}}),
    );
    assert_eq!(wasm_client.diagnostics(&mod_uri, 1), json!([]));
    wasm_client.shutdown();
}
