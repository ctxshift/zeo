use crate::common::{self, Workspace};
use crate::{Client, LspWorkspaceExt};
use serde_json::json;

#[test]
fn formatting_field_paths_resolve_without_a_speculative_cycle() {
    let project = common::fmt_package::cycle_fixture();
    let main = "app/src/main.zeo";
    let uri = project.uri(main);
    let back = common::fmt_package::CYCLE_ENTRY_FMT;
    let forward = common::fmt_package::CYCLE_ENTRY_READER;
    project.write(main, back);
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("app/")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":back}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":forward}]}),
    );
    assert_eq!(client.diagnostics(&uri, 2), json!([]));
    client.shutdown();
}

#[test]
fn formatting_value_roots_and_explicit_aliases_navigate_to_their_declarations() {
    use common::fmt_package::{CONSTANT_AND_TYPE, FIELD_RECEIVERS, STATIC_FIELDS};
    let project = common::fmt_package::fixture();
    project.write("app/src/model.zeo", STATIC_FIELDS);
    let module = "core/src/fmt/fmt.zeo";
    project.write(module, "pub const format_i64: i32 = 42; fn (");
    project.write("app/src/methods.zeo", FIELD_RECEIVERS);
    let main = "app/src/main.zeo";
    let uri = project.uri(main);
    let source = "use core; fn main() -> i32 { const field = &core.fmt.format_i64; return *field + core.fmt.format_i64.copied() + core.fmt.format_i64.borrowed(); }";
    project.write(main, source);
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("app/")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let definition = |client: &mut Client, text: &str, name: &str, file: &str| {
        let offset = text.rfind(name).unwrap() + 1;
        let result = client.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":uri},"position":{"line":0,"character":offset}}),
        );
        assert_eq!(result["result"]["uri"], project.uri(file), "{result}");
    };
    for method in ["copied", "borrowed"] {
        definition(&mut client, source, method, "app/src/methods.zeo");
    }
    definition(&mut client, source, "core.fmt", "app/src/model.zeo");
    let borrowed = source.find("&core.fmt").unwrap() + 1;
    let receiver = source.rfind("core.fmt").unwrap();
    for start in [borrowed, receiver] {
        for (prefix, label) in [("core.", "fmt"), ("core.fmt.", "format_i64")] {
            let completion = client.request(
                "textDocument/completion",
                json!({"textDocument":{"uri":uri},"position":{"line":0,"character":start + prefix.len()}}),
            );
            let items = completion["result"]["items"].as_array().unwrap();
            assert!(
                items
                    .iter()
                    .any(|item| item["label"] == label && item["kind"] == 5),
                "{completion}"
            );
            assert!(
                !items.iter().any(|item| item["label"] == "mem"),
                "{completion}"
            );
        }
    }
    project.write(module, CONSTANT_AND_TYPE);
    let alias = "use core; use core.fmt as formatting; fn main() -> i32 { return core.fmt.format_i64 + formatting.format_i64; }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":alias}]}),
    );
    assert_eq!(client.diagnostics(&uri, 2), json!([]));
    definition(
        &mut client,
        alias,
        "core.fmt.format_i64",
        "app/src/model.zeo",
    );
    definition(&mut client, alias, "format_i64", module);
    client.shutdown();
}

#[test]
fn formatting_discovery_uses_semantic_resolution_in_editor_overlays() {
    let project = common::fmt_package::without_core_fmt();
    let main = "app/src/main.zeo";
    let uri = project.uri(main);
    project.write(main, common::fmt_package::MEMBER_PATH);
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("app/")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":common::fmt_package::MEMBER_PATH}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));

    let update = |client: &mut Client, version, text| {
        client.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}),
        );
        client.diagnostics(&uri, version)
    };
    for (version, source) in [
        (2, common::fmt_package::LOCAL_PATH),
        (3, common::fmt_package::STATIC_PATH),
        (4, common::fmt_package::ORDINARY_MEM_PATH),
    ] {
        assert_eq!(update(&mut client, version, source), json!([]));
    }
    let diagnostics = update(&mut client, 5, common::fmt_package::SIBLING_PACKAGE_PATH);
    assert_eq!(diagnostics[0]["code"], "E0201", "{diagnostics}");
    assert!(
        diagnostics[0]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("unknown function 'core.fmt.write_i32'")),
        "{diagnostics}"
    );
    let explicit = "use core.fmt as formatting; fn main() -> i32 { return 0; }";
    let diagnostics = update(&mut client, 6, explicit);
    assert_eq!(diagnostics[0]["code"], "E0204", "{diagnostics}");
    assert_eq!(
        diagnostics[0]["message"], "module 'core.fmt' not found",
        "{diagnostics}"
    );
    assert_eq!(
        update(&mut client, 7, common::fmt_package::LOCAL_PATH),
        json!([])
    );
    std::fs::rename(project.join("core/fmt"), project.join("core/src/fmt")).unwrap();
    assert_eq!(
        update(&mut client, 8, common::fmt_package::TYPE_OPERAND_PATH),
        json!([])
    );
    project.write("core/src/fmt/fmt.zeo", "fn (");
    for (version, source) in [
        (9, common::fmt_package::ORDINARY_MEM_PATH),
        (10, common::fmt_package::FIELD_METHOD),
    ] {
        assert_eq!(update(&mut client, version, source), json!([]));
    }
    assert_eq!(
        std::fs::read_to_string(project.join(main)).unwrap(),
        common::fmt_package::MEMBER_PATH
    );
    client.shutdown();
}

#[test]
fn formatting_navigation_uses_package_modules() {
    let project = common::fmt_package::fixture();
    let main = "app/src/main.zeo";
    let uri = project.uri(main);
    let root =
        "use std; fn main() -> i32 { if std.fmt.format_i64(40) == 42 { return 0; } return 1; }";
    project.write(main, root);
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("app/")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":root}}),
    );
    let explicit = root
        .replace("use std;", "use std.fmt as hosted;")
        .replace("std.fmt.format_i64", "hosted.format_i64");
    for (version, source) in [(1, root), (2, explicit.as_str())] {
        if version == 2 {
            client.notify(
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}),
            );
        }
        assert_eq!(client.diagnostics(&uri, version), json!([]));
        let offset = source.find("format_i64").unwrap();
        let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":offset+2}});
        let definition = client.request("textDocument/definition", &params);
        assert_eq!(
            definition["result"]["uri"],
            project.uri("std/src/fmt/fmt.zeo"),
            "{definition}"
        );
        let hover = client.request("textDocument/hover", &params);
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .unwrap_or_default()
                .contains("format_i64(value: i64) -> i64"),
            "{hover}"
        );
    }

    let legacy =
        "use intrinsic; fn main() -> i32 { _ = intrinsic.fmt.parse_i64_slice(b\"42\"); return 0; }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":legacy}]}),
    );
    let diagnostics = client.diagnostics(&uri, 3);
    assert!(
        diagnostics
            .to_string()
            .contains("unknown function 'intrinsic.fmt.parse_i64_slice'"),
        "{diagnostics}"
    );
    let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":legacy.find("fmt.").unwrap()}});
    let completion = client.request("textDocument/completion", &params);
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["label"] != "fmt"),
        "{completion}"
    );
    client.shutdown();
}

#[test]
fn core_module_same_file_navigation_and_call_help() {
    let project = Workspace::new("zeo lsp ü");
    project.write("package.toml", &format!("manifest-version = 1\n[package]\nname = 'zeo-core'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'core'\nminimum-compiler-version = '{}'\n[targets.test_core]\nkind = 'executable'\nroot-module = 'tests.core'\nintegration-test = true\n", env!("CARGO_PKG_VERSION")));
    project.write("src/testing/testing.zeo", "pub fn expect(value: bool) -> Result<void, i32> { if !value { return Result.Err(1); } return Result.Ok; }");
    let source = "use core;\npub fn is_digit(byte: u8) -> bool { return byte >= b'0' && byte <= b'9'; }\ntest \"digit\" { try core.testing.expect(is_digit(b'7')); }\n";
    project.write("src/ascii/ascii.zeo", source);
    let uri = project.uri("src/ascii/ascii.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let call = json!({"textDocument":{"uri":uri},"position":{"line":2,"character":source.lines().nth(2).unwrap().find("is_digit").unwrap()+2}});
    let definition = client.request("textDocument/definition", call.clone());
    assert_eq!(definition["result"]["uri"], uri, "{definition}");
    assert_eq!(definition["result"]["range"]["start"]["line"], 1);
    let expect_call = json!({"textDocument":{"uri":uri},"position":{"line":2,"character":source.lines().nth(2).unwrap().find("expect").unwrap()+2}});
    let expect_definition = client.request("textDocument/definition", expect_call.clone());
    assert_eq!(
        expect_definition["result"]["uri"],
        project.uri("src/testing/testing.zeo"),
        "{expect_definition}"
    );
    let expect_hover = client.request("textDocument/hover", expect_call);
    assert!(
        expect_hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("fn expect(value: bool)"),
        "{expect_hover}"
    );
    let hover = client.request("textDocument/hover", call);
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("is_digit(byte: u8) -> bool"),
        "{hover}"
    );
    let declaration_hover = client.request(
        "textDocument/hover",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":9}}),
    );
    assert!(
        declaration_hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("is_digit(byte: u8) -> bool"),
        "{declaration_hover}"
    );
    let parameter_hover = client.request(
        "textDocument/hover",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":17}}),
    );
    assert!(
        parameter_hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("byte: u8"),
        "{parameter_hover}"
    );
    let signature = client.request("textDocument/signatureHelp", json!({"textDocument":{"uri":uri},"position":{"line":2,"character":source.lines().nth(2).unwrap().find("b'7'").unwrap()}}));
    assert!(
        signature["result"]["signatures"][0]["label"]
            .as_str()
            .unwrap_or("")
            .contains("is_digit(byte: u8) -> bool"),
        "{signature}"
    );
    client.shutdown();
}

#[test]
fn editor_requires_an_explicit_intrinsic_or_package_import() {
    let project = Workspace::new("zeo lsp ü");
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    let bare =
        "fn main() -> i32 { const data = b\"X\"; if mem.len(data) == 1 { return 42; } return 0; }";
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":bare}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    assert!(
        diagnostics
            .to_string()
            .contains("unqualified intrinsic namespace 'mem'"),
        "{diagnostics}"
    );
    let missing = "use std; fn main() -> i32 { return std.mem.size_of(i32); }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":missing}]}),
    );
    let diagnostics = client.diagnostics(&uri, 2);
    assert!(diagnostics.to_string().contains("zeo-std"), "{diagnostics}");
    let completion = client.request("textDocument/completion", json!({"textDocument":{"uri":uri},"position":{"line":0,"character":missing.find("size_of").unwrap()}}));
    assert!(
        !completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "size_of"),
        "{completion}"
    );
    let qualified = "use intrinsic as ops; fn main() -> i32 { const data = b\"X\"; if ops.mem.len(data) == 1 { return 42; } return 0; }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":qualified}]}),
    );
    assert_eq!(client.diagnostics(&uri, 3), json!([]));
    client.shutdown();
}

#[test]
fn package_namespace_navigation_and_completion_respect_visibility() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "src/main.zeo",
        "use std; fn main() -> i32 { return std.testing.expect(); }",
    );
    let dependency = Workspace::new("zeo lsp ü");
    dependency.write("package.toml", "manifest-version = 1\n[package]\nname = 'std'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.lib]\nkind = 'static-library'\nroot-module = ''\n");
    dependency.write(
        "src/testing/testing.zeo",
        "pub fn expect() -> i32 { return 42; } private fn hidden() -> i32 { return 0; }",
    );
    project.write("package.toml", &format!("manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.std]\npath = {}\n", serde_json::to_string(&dependency.0).unwrap()));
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
    let uri = project.uri("src/main.zeo");
    let mut client = Client::new();
    let source = "use std; fn main() -> i32 { return std.testing.expect(); }";
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let position = json!({"line":0,"character":source.find("expect").unwrap()+2});
    let params = json!({"textDocument":{"uri":uri},"position":position});
    let definition = client.request("textDocument/definition", params.clone());
    assert_eq!(
        definition["result"]["uri"],
        dependency.uri("src/testing/testing.zeo"),
        "{definition}"
    );
    assert_eq!(definition["result"]["range"]["start"]["character"], 7);
    let hover = client.request("textDocument/hover", params);
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("i32"),
        "{hover}"
    );
    let source = "use std; fn main() -> i32 { return std.testing.ex; }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":source}]}),
    );
    client.diagnostics(&uri, 2);
    let completion = client.request("textDocument/completion", json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("ex;").unwrap()+2}}));
    let items = completion["result"]["items"].as_array().unwrap();
    assert!(
        items.iter().any(|item| item["label"] == "expect"),
        "{completion}"
    );
    assert!(
        !items.iter().any(|item| item["label"] == "hidden"),
        "{completion}"
    );
    for (version, member) in [(3, "hidden"), (4, "missing")] {
        let source = format!("use std; fn main() -> i32 {{ return std.testing.{member}(); }}");
        client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        let diagnostics = client.diagnostics(&uri, version);
        assert!(!diagnostics.as_array().unwrap().is_empty(), "{diagnostics}");
        let definition = client.request("textDocument/definition", json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find(member).unwrap()+2}}));
        assert!(definition["result"].is_null(), "{definition}");
    }
    let source = "use std; fn main() -> i32 { return std.testing.added(); }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":5},"contentChanges":[{"text":source}]}),
    );
    client.notify("textDocument/didOpen", json!({"textDocument":{"uri":dependency.uri("src/testing/testing.zeo"),"version":1,"text":"pub fn expect() -> i32 { return 42; } private fn hidden() -> i32 { return 0; } pub fn added() -> i32 { return 1; }"}}));
    assert_eq!(client.diagnostics(&uri, 5), json!([]));
    let definition = client.request("textDocument/definition", json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("added").unwrap()+2}}));
    assert_eq!(
        definition["result"]["uri"],
        dependency.uri("src/testing/testing.zeo"),
        "{definition}"
    );
    assert_eq!(definition["result"]["range"]["start"]["character"], 86);
    client.shutdown();
}

#[test]
fn std_namespace_completion_and_intrinsic_navigation() {
    let project = Workspace::new("zeo lsp ü");
    let dependency = Workspace::new("zeo lsp ü");
    dependency.write("package.toml", &format!("manifest-version = 1\n[package]\nname = 'zeo-std'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'std'\nminimum-compiler-version = '{}'\n[targets.lib]\nkind = 'static-library'\nroot-module = ''\n", env!("CARGO_PKG_VERSION")));
    dependency.write(
        "src/testing/testing.zeo",
        "pub fn expect() -> i32 { return 42; }",
    );
    dependency.write(
        "src/console/console.zeo",
        "pub fn print() -> i32 { return 0; }",
    );
    project.write("package.toml", &format!("manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.std]\npath = {}\n", serde_json::to_string(&dependency.0).unwrap()));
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
    let source = "use std; fn main() -> i32 { const data = b\"X\"; unsafe { const pointer = std.mem.raw_slice(data); } return 0; }";
    let uri = project.uri("src/main.zeo");
    project.write("src/main.zeo", source);
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let complete = |client: &mut Client, offset| {
        client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":0,"character":offset}}),
        )
    };
    let root = complete(&mut client, source.find("std.mem").unwrap() + 4);
    let root_items = root["result"]["items"].as_array().unwrap();
    for name in ["mem", "testing", "console"] {
        assert!(
            root_items.iter().any(|item| item["label"] == name),
            "{root}"
        );
    }
    let mem = complete(&mut client, source.find("raw_slice").unwrap());
    let raw = mem["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "raw_slice")
        .unwrap();
    assert_eq!(
        raw["detail"],
        "unsafe fn raw_slice(source: Slice<T>) -> RawPointer"
    );
    let request = |client: &mut Client, method, offset| {
        client.request(
            method,
            json!({"textDocument":{"uri":uri},"position":{"line":0,"character":offset}}),
        )
    };
    let package = request(
        &mut client,
        "textDocument/definition",
        source.find("use std").unwrap() + 5,
    );
    assert_eq!(
        package["result"]["uri"],
        dependency.uri("package.toml"),
        "{package}"
    );
    let namespace = request(
        &mut client,
        "textDocument/definition",
        source.find("std.mem").unwrap() + 5,
    );
    let intrinsic = request(
        &mut client,
        "textDocument/definition",
        source.find("raw_slice").unwrap() + 2,
    );
    assert_eq!(
        namespace["result"]["uri"], intrinsic["result"]["uri"],
        "{namespace} {intrinsic}"
    );
    let reference = url::Url::parse(intrinsic["result"]["uri"].as_str().unwrap())
        .unwrap()
        .to_file_path()
        .unwrap();
    assert!(
        std::fs::read_to_string(reference)
            .unwrap()
            .contains("fn raw_slice(source: Slice<T>)")
    );
    let hover = request(
        &mut client,
        "textDocument/hover",
        source.find("raw_slice").unwrap() + 2,
    );
    assert_eq!(
        hover["result"]["contents"]["value"],
        "unsafe fn raw_slice(source: Slice<T>) -> RawPointer"
    );
    let module_source = "use std; fn main() -> i32 { return std.testing.expect(); }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":module_source}]}),
    );
    assert_eq!(client.diagnostics(&uri, 2), json!([]));
    let module = request(
        &mut client,
        "textDocument/definition",
        module_source.find("testing").unwrap() + 2,
    );
    assert_eq!(
        module["result"]["uri"],
        dependency.uri("src/testing/testing.zeo"),
        "{module}"
    );
    client.shutdown();
}

#[test]
fn locked_registry_package_namespace_navigates_to_cached_source() {
    let project = Workspace::new("zeo lsp ü");
    project.write("package.toml", "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.std]\nregistry = 'team'\npackage = 'std'\nversion = '1.0.0'\n");
    project.write(
        "src/main.zeo",
        "use std; fn main() -> i32 { return std.testing.expect(); }",
    );
    project.write(
        "packages/team/std/1.0.0/package.toml",
        "manifest-version = 1\n[package]\nname = 'std'\nversion = '1.0.0'\nsource-root = 'src'\n",
    );
    project.write(
        "packages/team/std/1.0.0/src/testing/testing.zeo",
        "pub fn expect() -> i32 { return 42; }",
    );
    let cache = project.0.join("packages");
    let output = common::zeo_bin()
        .arg("lock")
        .arg(project.0.join("package.toml"))
        .arg("--package-cache")
        .arg(&cache)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let uri = project.uri("src/main.zeo");
    let mut client = Client::initialize(
        json!({"capabilities":{},"rootUri":project.uri(""),"initializationOptions":{"packageCache":"packages"}}),
    );
    client.notify("textDocument/didOpen", json!({"textDocument":{"uri":uri,"version":1,"text":"use std; fn main() -> i32 { return std.testing.expect(); }"}}));
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let definition = client.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":uri},"position":{"line":0,"character":51}}),
    );
    assert_eq!(
        definition["result"]["uri"],
        project.uri("packages/team/std/1.0.0/src/testing/testing.zeo"),
        "{definition}"
    );
    client.shutdown();
}

#[test]
fn inherent_methods_consts_and_intrinsic_comptime_features() {
    let project = Workspace::new("zeo lsp ü");
    let source = "use intrinsic;\npub const MAGIC: i32 = 42;\nstruct Counter { value: i32 }\nimpl Counter {\n    fn make(value: i32) -> Counter { return Counter { value }; }\n    fn inc(self: &Self) -> i32 { return self.value + MAGIC; }\n}\nfn helper() -> i32 {\n    const c = Counter.make(1);\n    comptime if (intrinsic.comptime.is_wasm()) { return c.inc(); }\n    return c.inc();\n}\nfn main() -> i32 {\n    const a = helper();\n    const b = Counter.;\n    const p = intrinsic.os;\n    const w = intrinsic.comptime.is_;\n    return a;\n}\n";
    let uri = project.uri("main.zeo");
    project.write("main.zeo", source);
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );

    let assoc = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":14,"character":22}}),
    );
    let assoc_items = assoc["result"]["items"].as_array().unwrap();
    assert!(
        assoc_items.iter().any(|item| item["label"] == "make"),
        "{assoc}"
    );

    let os_root = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":15,"character":26}}),
    );
    let os_items = os_root["result"]["items"].as_array().unwrap();
    assert!(
        os_items.iter().any(|item| item["label"] == "os"),
        "{os_root}"
    );

    let comptime = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":16,"character":36}}),
    );
    let comptime_items = comptime["result"]["items"].as_array().unwrap();
    assert!(
        ["is_wasm", "is_x86_64", "is_aarch64"]
            .iter()
            .all(|label| comptime_items.iter().any(|item| item["label"] == *label)),
        "{comptime}"
    );

    let fixed = source
        .replace("Counter.;", "Counter.make(0).value;")
        .replace("intrinsic.os;", "intrinsic.mem.size_of(i32);")
        .replace(
            "intrinsic.comptime.is_;",
            "intrinsic.comptime.is_x86_64() || intrinsic.comptime.is_aarch64();",
        );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":fixed}]}),
    );
    assert_eq!(client.diagnostics(&uri, 2), json!([]));

    let inc_line = fixed
        .lines()
        .enumerate()
        .find(|(_, l)| l.trim() == "return c.inc();")
        .unwrap()
        .0;
    let inc_col = fixed.lines().nth(inc_line).unwrap().find("inc()").unwrap() + 1;
    let def = client.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":uri},"position":{"line":inc_line,"character":inc_col}}),
    );
    assert_eq!(def["result"]["uri"], uri, "{def}");
    assert_eq!(def["result"]["range"]["start"]["line"], 5, "{def}");

    let hover = client.request(
        "textDocument/hover",
        json!({"textDocument":{"uri":uri},"position":{"line":inc_line,"character":inc_col}}),
    );
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("-> i32"),
        "{hover}"
    );

    let ct_line = fixed.lines().nth(16).unwrap();
    for name in ["is_x86_64", "is_aarch64"] {
        let ct_col = ct_line.find(name).unwrap() + 2;
        let ct_hover = client.request(
            "textDocument/hover",
            json!({"textDocument":{"uri":uri},"position":{"line":16,"character":ct_col}}),
        );
        assert!(
            ct_hover["result"]["contents"]["value"]
                .as_str()
                .unwrap_or("")
                .contains(&format!("{name}() -> bool")),
            "{ct_hover}"
        );
    }

    let const_col = fixed.lines().nth(14).unwrap().find("Counter.make").unwrap();
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":source.replace("Counter.;", "MA;") }]}),
    );
    let ma_comp = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":14,"character":const_col + 2}}),
    );
    assert!(
        ma_comp["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "MAGIC"),
        "{ma_comp}"
    );

    client.shutdown();
}

#[test]
fn intrinsic_operations_have_editor_signatures() {
    let project = Workspace::new("zeo lsp intrinsic api");
    let uri = project.uri("main.zeo");
    let source = concat!(
        "use intrinsic;\n",
        "fn main() -> i32 {\n",
        "    var value: i32 = 0;\n",
        "    unsafe { const shared = intrinsic.mem.raw_ref(&value);\n",
        "        const exclusive = intrinsic.mem.raw_ref_mut(&mut value); }\n",
        "    const lease = intrinsic.mem.lease(&value);\n",
        "    unsafe {\n",
        "        _ = intrinsic.mem.slice_from_raw(lease, intrinsic.mem.raw_null(), 0);\n",
        "        const ptr = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref(&value));\n",
        "        _ = intrinsic.mem.ref_from_raw(lease, ptr);\n",
        "        _ = intrinsic.mem.borrow_raw(ptr);\n",
        "    }\n",
        "    unsafe {\n",
        "        const mut_ptr = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref_mut(&mut value));\n",
        "        _ = intrinsic.mem.borrow_raw_mut(mut_ptr);\n",
        "        const mut_lease = intrinsic.mem.lease_mut(&mut value);\n",
        "        _ = intrinsic.mem.mut_from_raw(move mut_lease, mut_ptr);\n",
        "        _ = intrinsic.mem.borrow_slice_raw(mut_ptr, 1);\n",
        "        _ = intrinsic.mem.borrow_slice_raw_mut(mut_ptr, 1);\n",
        "        const mut_lease_slice = intrinsic.mem.lease_mut(&mut value);\n",
        "        _ = intrinsic.mem.slice_mut_from_raw(move mut_lease_slice, mut_ptr, 1);\n",
        "    }\n",
        "    var arr: [i32; 2] = [1, 2];\n",
        "    const s_arr = intrinsic.mem.slice_from_array(&arr);\n",
        "    _ = intrinsic.mem.split_at(s_arr, 1);\n",
        "    var m_arr = intrinsic.mem.slice_mut_from_array(&mut arr);\n",
        "    _ = intrinsic.mem.slice_as_const(&m_arr);\n",
        "    _ = intrinsic.mem.slice_as_mut(&mut m_arr);\n",
        "    _ = intrinsic.mem.split_at_mut(move m_arr, 1);\n",
        "    const exclusive_lease = intrinsic.mem.lease_mut(&mut value);\n",
        "    _ = move exclusive_lease;\n",
        "    const missing = intrinsic.ffi.callback_null(Callback<i32>);\n",
        "    _ = missing;\n",
        "    const address = intrinsic.mem.raw_null();\n",
        "    if intrinsic.mem.raw_is_null(address) {\n",
        "        unsafe { intrinsic.mem.raw_copy(address, address, 0); }\n",
        "    }\n",
        "    return value;\n",
        "}\n",
        "fn convert<'a>(allocator: &'a HeapAllocator, storage: &mut [u8; 8]) -> Result<SmallCString<'a, 8>, TextError> {\n",
        "    const text = \"hi\";\n",
        "    const bytes = try intrinsic.text.c_string_into(&mut *storage, text);\n",
        "    const heap = try intrinsic.text.c_string_heap(allocator, text);\n",
        "    intrinsic.text.release(move heap);\n",
        "    return intrinsic.text.c_string_small(8, allocator, text);\n",
        "}\n"
    );
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    for (name, asset, detail) in [
        ("raw_ref", "std-mem.zeo", "&T"),
        ("raw_ref_mut", "std-mem.zeo", "&mut T"),
        ("lease", "std-mem.zeo", "Lease<\'a>"),
        ("lease_mut", "std-mem.zeo", "LeaseMut<\'a>"),
        (
            "slice_from_raw",
            "std-mem.zeo",
            "-> Slice<'a> | (lease: Lease<'a>, data: RawPtr<T>, len: usize) -> Slice<'a, T>",
        ),
        (
            "slice_mut_from_raw",
            "std-mem.zeo",
            "-> SliceMut<'a> | (lease: LeaseMut<'a>, data: RawPtr<T>, len: usize) -> SliceMut<'a, T>",
        ),
        (
            "borrow_slice_raw",
            "std-mem.zeo",
            "-> Slice | (data: RawPtr<T>, len: usize) -> Slice<T>",
        ),
        (
            "borrow_slice_raw_mut",
            "std-mem.zeo",
            "-> SliceMut | (data: RawPtr<T>, len: usize) -> SliceMut<T>",
        ),
        ("slice_from_array", "std-mem.zeo", "-> Slice<T>"),
        ("slice_mut_from_array", "std-mem.zeo", "-> SliceMut<T>"),
        ("slice_as_const", "std-mem.zeo", "-> Slice<T>"),
        ("slice_as_mut", "std-mem.zeo", "-> SliceMut<T>"),
        ("split_at", "std-mem.zeo", "-> (Slice<T>, Slice<T>)"),
        (
            "split_at_mut",
            "std-mem.zeo",
            "-> (SliceMut<T>, SliceMut<T>)",
        ),
        ("borrow_raw", "std-mem.zeo", "-> &T"),
        ("borrow_raw_mut", "std-mem.zeo", "-> &mut T"),
        ("ref_from_raw", "std-mem.zeo", "-> &'a T"),
        ("mut_from_raw", "std-mem.zeo", "-> &'a mut T"),
        ("raw_null", "std-mem.zeo", "-> RawPointer"),
        ("callback_null", "std-ffi.zeo", "-> CallbackType"),
        ("raw_is_null", "std-mem.zeo", "-> bool"),
        ("raw_copy", "std-mem.zeo", "length: usize"),
        ("c_string_into", "std-text.zeo", "Result<Slice, TextError>"),
        (
            "c_string_heap",
            "std-text.zeo",
            "Result<CString, TextError>",
        ),
        ("c_string_small", "std-text.zeo", "SmallCString<'a, N>"),
    ] {
        let (line, found) = source
            .lines()
            .enumerate()
            .find_map(|(line, text)| text.find(&format!("{name}(")).map(|found| (line, found)))
            .unwrap();
        let params = json!({"textDocument":{"uri":uri},"position":{"line":line,"character":found + name.len()}});
        let completion = client.request("textDocument/completion", &params);
        assert!(
            completion["result"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == name
                    && item["detail"].as_str().unwrap().contains(detail)),
            "{completion}"
        );
        let nav =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":found + 1}});
        let hover = client.request("textDocument/hover", &nav);
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .unwrap()
                .contains(detail),
            "{hover}"
        );
        let definition = client.request("textDocument/definition", &nav);
        assert!(
            definition["result"]["uri"]
                .as_str()
                .unwrap()
                .ends_with(asset),
            "{definition}"
        );
    }
    client.shutdown();
}
