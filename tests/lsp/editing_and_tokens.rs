use crate::common::{self, Workspace};
use crate::{Client, LspWorkspaceExt};
use serde_json::json;

#[test]
fn map_err_mapper_resolves_to_its_function_definition() {
    let mut client = Client::new();
    let uri = "untitled:map-err.zeo";
    let call = "fn main() -> i32 { _ = read().map_err(convert); return 0; }";
    let source = format!(
        "fn convert(error: i32) -> u32 {{ return 2; }}\nfn read() -> Result<i32, i32> {{ return Result.Err(1); }}\n{call}\n"
    );
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(uri, 1), json!([]));
    let definition = client.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":uri},"position":{"line":2,"character":call.find("convert").unwrap() + 1}}),
    );
    assert_eq!(
        definition["result"]["range"]["start"],
        json!({"line":0,"character":3}),
        "{definition}"
    );
    client.shutdown();
}

#[test]
fn code_actions_preserve_compiler_applicability_and_snapshot_versions() {
    let mut client = Client::new();
    let uri = "untitled:fixes.zeo";
    for (version, text, preferred, replacement) in [
        (1, "fn main()->i32 { return 42 }", true, ";"),
        (
            2,
            "fn main()->i32 { const value=42; return vlaue; }",
            false,
            "value",
        ),
    ] {
        if version == 1 {
            client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"version":version,"text":text}}),
            );
        } else {
            client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}));
        }
        let diagnostics = client.diagnostics(uri, version);
        let response=client.request("textDocument/codeAction",json!({"textDocument":{"uri":uri},"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":text.len()}},"context":{"diagnostics":diagnostics}}));
        let actions = response["result"]
            .as_array()
            .unwrap_or_else(|| panic!("{response}"));
        let action = actions.first().unwrap_or_else(|| panic!("{response}"));
        assert_eq!(action["isPreferred"], preferred);
        assert_eq!(
            action["edit"]["documentChanges"][0]["textDocument"]["version"],
            version
        );
        assert_eq!(
            action["edit"]["documentChanges"][0]["edits"][0]["newText"],
            replacement
        );
        assert_eq!(
            action["data"]["applicability"],
            if preferred {
                "machine-applicable"
            } else {
                "maybe-incorrect"
            }
        );
        assert!(action.get("command").is_none());
        let unrelated=client.request("textDocument/codeAction",json!({"textDocument":{"uri":uri},"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":text.len()}},"context":{"diagnostics":[],"only":["source.fixAll"]}}));
        assert_eq!(unrelated["result"], json!([]));
    }
    client.shutdown();
}

#[test]
fn semantic_tokens_preserve_scopes_generated_origins_and_invalidation() {
    let mut client = Client::new();
    let uri = "untitled:tokens.zeo";
    let source = "// 💡\r\nstruct Seed { x:i32 } /* \u{1f4a1} */ schema Fields=reflect.fields(Seed); comptime struct Made=reflect.record(Fields); fn main()->i32 { const value=Made { x:42 }; {const value=0; const ignore=value;} return value.x; }";
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(uri, 1), json!([]));
    let response = client.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":uri}}),
    );
    let data = response["result"]["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{response}"));
    let mut line = 0;
    let mut character = 0;
    let mut tokens = Vec::new();
    for token in data.chunks_exact(5) {
        let delta = token[0].as_u64().unwrap();
        line += delta;
        character = if delta == 0 {
            character + token[1].as_u64().unwrap()
        } else {
            token[1].as_u64().unwrap()
        };
        tokens.push((
            line,
            character,
            token[2].as_u64().unwrap(),
            token[3].as_u64().unwrap(),
            token[4].as_u64().unwrap(),
        ));
    }
    let body = source.split('\n').nth(1).unwrap();
    let column = |byte| body[..byte].encode_utf16().count() as u64;
    assert!(
        tokens.contains(&(1, column(body.find("value=0").unwrap()), 5, 6, 1)),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&(1, column(body.find("Made=").unwrap()), 4, 2, 3)),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&(1, column(body.rfind("x;").unwrap()), 1, 7, 2)),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&(1, column(body.rfind("value.x").unwrap()), 5, 6, 0)),
        "{tokens:?}"
    );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main("}]}),
    );
    let stale = client.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":uri}}),
    );
    assert_eq!(stale["error"]["code"], -32801);
    client.diagnostics(uri, 2);
    assert_eq!(
        client.request(
            "textDocument/semanticTokens/full",
            json!({"textDocument":{"uri":uri}})
        )["result"]["data"],
        json!([])
    );
    client.shutdown();
}

#[test]
fn references_and_rename_preserve_identity_versions_and_reject_unsafe_edits() {
    let project = Workspace::new("zeo lsp ü");
    let uri = project.uri("main.zeo");
    let helper = project.uri("helper/lib.zeo");
    let library = "pub fn answer() -> i32 { return 42; }";
    project.write("helper/lib.zeo", library);
    let source = "use helper as h; fn main() -> i32 { const value = h.answer(); { const value = 1; const inner = value; } return value; }";
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":helper,"version":7,"text":library}}),
    );
    client.diagnostics(&uri, 1);
    let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.rfind("value;").unwrap()},"context":{"includeDeclaration":true}});
    let references = client.request("textDocument/references", params.clone());
    assert_eq!(
        references["result"].as_array().unwrap().len(),
        2,
        "{references}"
    );
    let mut rename = params.clone();
    rename["newName"] = json!("result");
    let edit = client.request("textDocument/rename", rename.clone());
    assert_eq!(
        edit["result"]["documentChanges"][0]["textDocument"]["version"], 1,
        "{edit}"
    );
    assert_eq!(
        edit["result"]["documentChanges"][0]["edits"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    rename["newName"] = json!("inner");
    assert!(client.request("textDocument/rename", rename)["error"].is_object());
    let edit = client.request("textDocument/rename",json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("answer()").unwrap()},"newName":"response"}));
    let changes = edit["result"]["documentChanges"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert!(
        changes
            .iter()
            .any(|c| c["textDocument"]["uri"] == helper && c["textDocument"]["version"] == 7)
    );
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { const value = unknown; return value; }"}]}));
    client.diagnostics(&uri, 2);
    assert!(client.request("textDocument/rename",json!({"textDocument":{"uri":uri},"position":{"line":0,"character":24},"newName":"result"}))["error"].is_object());
    client.shutdown();
}

#[test]
fn rename_rejects_builtin_types_and_implicit_import_paths() {
    let project = Workspace::new("zeo lsp ü");
    project.write("helper/lib.zeo", "pub fn answer()->i32{return 42;}");
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    let source = "use helper; struct Item { value: i32 } fn main()->i32 { const item=Item { value: helper.answer() }; return item.value; }";
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    for (offset, name) in [
        (source.find("Item").unwrap(), "bool"),
        (source.find("Item").unwrap(), "u8"),
        (source.find("helper;").unwrap(), "h"),
    ] {
        let response=client.request("textDocument/rename",json!({"textDocument":{"uri":uri},"position":{"line":0,"character":offset},"newName":name}));
        assert!(response["error"].is_object(), "{response}");
    }
    client.shutdown();
}

#[test]
fn rename_rejects_read_only_and_unreported_disk_changes() {
    let project = Workspace::new("zeo lsp ü");
    let path = project.0.join("helper/lib.zeo");
    let library = "pub fn answer() -> i32 { return 42; }";
    project.write("helper/lib.zeo", library);
    let uri = project.uri("main.zeo");
    let source = "use helper; fn main() -> i32 { return helper.answer(); }";
    let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("answer()").unwrap()},"newName":"response"});
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    client.diagnostics(&uri, 1);
    let original = std::fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&path, readonly).unwrap();
    let response = client.request("textDocument/rename", params.clone());
    std::fs::set_permissions(&path, original).unwrap();
    assert!(response["error"].is_object(), "{response}");
    project.write(
        "another.zeo",
        "use helper; fn main() -> i32 { return helper.answer(); }",
    );
    assert!(client.request("textDocument/rename", params.clone())["error"].is_object());
    std::fs::remove_file(project.0.join("another.zeo")).unwrap();
    common::write_source(&path, format!("// changed\n{library}")).unwrap();
    assert_eq!(
        client.request("textDocument/rename", params)["error"]["code"],
        -32801
    );
    client.shutdown();
}

#[test]
fn completion_cancellation_and_newer_edits_do_not_return_stale_edits() {
    let mut client = Client::new();
    let uri = "untitled:completion.zeo";
    let text = "fn main() -> i32 { const value = 42; return va; }";
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":text}}),
    );
    client.diagnostics(uri, 1);
    let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":text.find("va;").unwrap()+2}});
    client
        .send(json!({"jsonrpc":"2.0","id":50,"method":"textDocument/completion","params":params}));
    client.notify("$/cancelRequest", json!({"id":50}));
    loop {
        let response = client.receive();
        if response["id"] == 50 {
            // A fast worker can reply before the following notification reaches the server.
            if let Some(items) = response["result"]["items"].as_array() {
                assert!(items.iter().any(|item| item["label"] == "value"));
            } else {
                assert_eq!(response["error"]["code"], -32800);
            }
            break;
        }
    }
    client
        .send(json!({"jsonrpc":"2.0","id":51,"method":"textDocument/completion","params":params}));
    let edited = text.replace("value", "valid");
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":edited}]}),
    );
    loop {
        let response = client.receive();
        if response["id"] == 51 {
            // A fast worker can reply before the following notification reaches the server.
            if let Some(items) = response["result"]["items"].as_array() {
                assert!(items.iter().any(|item| item["label"] == "value"));
            } else {
                assert_eq!(response["error"]["code"], -32801);
            }
            break;
        }
    }
    let current = client.request("textDocument/completion", params);
    let items = current["result"]["items"].as_array().unwrap();
    assert!(items.iter().any(|item| item["label"] == "valid"));
    assert!(items.iter().all(|item| item["label"] != "value"));
    client.shutdown();
}

#[test]
fn completion_uses_checker_scopes_import_visibility_and_member_types() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "helper/lib.zeo",
        "pub fn answer() -> i32 { return 42; } private fn hidden() -> i32 { return 0; } pub fn identity<T>(value:T)->T {return move value;}",
    );
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    for (version, source, marker, expected, absent, detail) in [
        (
            1,
            "use helper as h; fn main() -> i32 { return h.an; }",
            "an;",
            "answer",
            "hidden",
            "i32",
        ),
        (
            2,
            "fn main() -> i32 { const value = 1; { const value = true; const inner = va; } return value; }",
            "va;",
            "value",
            "inner",
            "bool",
        ),
        (
            3,
            "struct Item { count: i32 } fn main() -> i32 { const item = Item { count: 42 }; return item.co; }",
            "co;",
            "count",
            "main",
            "i32",
        ),
        (
            4,
            "struct Item { count: i32 } fn main() -> i32 { const item = Item { count: 42 }; return item.; }",
            "; }",
            "count",
            "main",
            "i32",
        ),
        (
            5,
            "fn identity<T>(value:T)->T {return move value;} fn main()->i32 {return id;}",
            "id;",
            "identity",
            "main",
            "generic fn",
        ),
        (
            6,
            "use helper as h; fn main()->i32 {return h.id;}",
            "id;",
            "identity",
            "hidden",
            "generic fn",
        ),
    ] {
        if version == 1 {
            client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"version":version,"text":source}}),
            );
        } else {
            client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        }
        client.diagnostics(&uri, version);
        let cursor = if version == 4 {
            source.rfind(marker).unwrap()
        } else {
            source.find(marker).unwrap() + 2
        };
        let response = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":0,"character":cursor}}),
        );
        let items = response["result"]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{response}"));
        let item = items
            .iter()
            .find(|item| item["label"] == expected)
            .unwrap_or_else(|| panic!("{response}"));
        assert!(
            item["detail"].as_str().unwrap().contains(detail),
            "{response}"
        );
        assert!(
            !items.iter().any(|item| item["label"] == absent),
            "{response}"
        );
    }
    client.shutdown();
}

#[test]
fn result_map_err_completion_formats_error_payload_and_empty_mapper() {
    let project = Workspace::new("zeo lsp result completion");
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    for (version, error, receiver, mapper_argument) in [
        (1, "i32", "value", "i32"),
        (2, "void", "value", ""),
        (3, "i32", "probe()", "i32"),
    ] {
        let source = format!(
            "fn probe() -> Result<i32, {error}> {{ return Result.Ok(1); }} \
             fn main() -> i32 {{ const value = probe(); const next = {receiver}.map_; return 0; }}"
        );
        if version == 1 {
            client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"version":version,"text":source}}),
            );
        } else {
            client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        }
        client.diagnostics(&uri, version);
        let cursor = source.find("map_;").unwrap() + "map_".len();
        let response = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":0,"character":cursor}}),
        );
        let item = response["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["label"] == "map_err")
            .unwrap_or_else(|| panic!("{response}"));
        assert_eq!(item["kind"], 3);
        assert_eq!(
            item["detail"],
            format!("fn map_err(self, mapper: fn({mapper_argument}) -> E) -> Result<i32, E>")
        );
    }
    client.shutdown();
}
