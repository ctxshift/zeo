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
fn qualified_enum_patterns_navigate_and_complete_unsaved_variants() {
    let project = Workspace::new("zeo lsp enum patterns");
    let library = "pub enum Value { Symbol(i32), String(i32), Empty }";
    project.write("values/lib.zeo", library);
    let uri = project.uri("main.zeo");
    let library_uri = project.uri("values/lib.zeo");
    let head = "use values as v;\nfn classify(value: v.Value) -> i32 {\n    return match value {\n";
    let arm = "        /* 😀 */ v . Value . Symbol(_) => 1,";
    let tail = "\n        _ => 0,\n    };\n}\nfn main() -> i32 { return classify(v.Value.Empty); }";
    let source = format!("{head}{arm}{tail}");
    let position = |line, character| json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
    let column = |name: &str| arm[..arm.find(name).unwrap()].encode_utf16().count();
    let start = column("Symbol");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    for (name, detail) in [("Value", "enum Value"), ("Symbol", "Value.Symbol(i32)")] {
        let params = position(3, column(name) + 1);
        let hover = client.request("textDocument/hover", params.clone());
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .is_some_and(|value| value.contains(detail)),
            "{hover}"
        );
        let definition = client.request("textDocument/definition", params);
        assert_eq!(definition["result"]["uri"], library_uri, "{definition}");
        assert_eq!(
            definition["result"]["range"]["start"],
            json!({"line":0,"character":library.find(name).unwrap()}),
            "{definition}"
        );
    }
    let expression = tail.lines().last().unwrap();
    let constructor = client.request(
        "textDocument/definition",
        position(7, expression.find("Empty").unwrap() + 1),
    );
    assert_eq!(
        constructor["result"]["range"]["start"],
        json!({"line":0,"character":library.find("Empty").unwrap()}),
        "{constructor}"
    );
    let assert_completion = |client: &mut Client, typed: &str, cursor: usize, label: &str| {
        let response = client.request("textDocument/completion", position(3, start + cursor));
        let items = response["result"]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{response}"));
        assert_eq!(items.len(), 1, "{response}");
        assert_eq!(items[0]["label"], label, "{response}");
        assert_eq!(
            items[0]["textEdit"],
            json!({"range":{"start":{"line":3,"character":start},"end":{"line":3,"character":start + typed.len()}},"newText":label}),
            "{response}"
        );
    };
    assert_completion(&mut client, "Symbol", 2, "Symbol");
    let partial = source.replace("Symbol(_)", "Symb(_)");
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":partial}]}),
    );
    assert_completion(&mut client, "Symb", 2, "Symbol");
    assert!(!client.diagnostics(&uri, 2).as_array().unwrap().is_empty());
    assert_completion(&mut client, "Symb", 4, "Symbol");

    project.write("values/lib.zeo", &library.replace("Symbol", "Symbolic"));
    assert_completion(&mut client, "Symb", 4, "Symbolic");
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":library_uri,"version":1,"text":library.replace("Symbol", "Symbiotic")}}),
    );
    assert_completion(&mut client, "Symb", 4, "Symbiotic");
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

#[test]
fn enum_and_same_named_variant_navigate_to_distinct_declarations() {
    let workspace = Workspace::new("zeo lsp same named enum variant");
    let uri = workspace.uri("main.zeo");
    let source = "enum Color { Color, Blue }\n\
        fn classify(v: Color) -> i32 {\n\
        return match v { Color . Color => 1, Color.Blue => 0 };\n\
        }\n\
        fn main() -> i32 { return classify(Color.Color); }";
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    for (line, qualified) in [(2, "Color . Color"), (4, "Color.Color")] {
        let text = source.lines().nth(line).unwrap();
        let prefix = text.find(qualified).unwrap();
        let member = prefix + qualified.rfind("Color").unwrap();
        for (column, target, detail) in [(prefix, 5, "enum Color"), (member, 13, "Color.Color")] {
            let params =
                json!({"textDocument":{"uri":uri},"position":{"line":line,"character":column}});
            let hover = client.request("textDocument/hover", params.clone());
            assert_eq!(hover["result"]["contents"]["value"], detail, "{hover}");
            let definition = client.request("textDocument/definition", params);
            assert_eq!(definition["result"]["uri"], uri, "{definition}");
            assert_eq!(
                definition["result"]["range"]["start"],
                json!({"line":0,"character":target}),
                "{definition}"
            );
        }
    }
    client.shutdown();
}

#[test]
fn completes_new_enum_arms_across_incomplete_overlays() {
    let project = Workspace::new("zeo lsp new enum arms");
    let library = "pub enum Value { Symbol, Empty }";
    project.write("values/lib.zeo", library);
    let uri = project.uri("main.zeo");
    let original = "use values as v;
fn classify(a: v.Value) -> i32 {
    return match a {
        _ => 0,
    };
}
fn main() -> i32 { return match v.Value.Empty { _ => 0 }; }";
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":original}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));

    for (version, line, arm, labels) in [
        (2, 3, "v.Value.", &["Empty", "Symbol"][..]),
        (3, 3, "v.Value.Sy", &["Symbol"][..]),
        (4, 6, "v.Value.", &["Empty", "Symbol"][..]),
        (5, 6, "v.Value.Sy", &["Symbol"][..]),
        (6, 3, "v.Value.Sy", &["Symbolic"][..]),
        (7, 3, "v.Value.Sy", &["System"][..]),
    ] {
        if version == 6 {
            project.write("values/lib.zeo", &library.replace("Symbol", "Symbolic"));
        }
        if version == 7 {
            client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":project.uri("values/lib.zeo"),"version":1,"text":library.replace("Symbol", "System")}}),
            );
        }
        let source = if line == 3 {
            original.replace(
                "        _ => 0,",
                &format!("        {arm}\n        _ => 0,"),
            )
        } else {
            original.replace("{ _ => 0 }; }", &format!("{{ {arm} }}; }}"))
        };
        client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        assert!(
            !client
                .diagnostics(&uri, version)
                .as_array()
                .unwrap()
                .is_empty()
        );
        let row = source.lines().nth(line).unwrap();
        let start = row.rfind(arm).unwrap() + "v.Value.".len();
        let end = row.rfind(arm).unwrap() + arm.len();
        let response = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":end}}),
        );
        let items = response["result"]["items"].as_array().unwrap();
        assert_eq!(
            items
                .iter()
                .map(|item| item["label"].as_str().unwrap())
                .collect::<Vec<_>>(),
            labels,
            "edit {version}: {response}"
        );
        for item in items {
            assert_eq!(
                item["textEdit"],
                json!({"range":{"start":{"line":line,"character":start},"end":{"line":line,"character":end}},"newText":item["label"]})
            );
        }
    }
    client.shutdown();
}

#[test]
fn member_completion_handles_unfinished_statements_and_multiline_calls() {
    let uri = "untitled:member-argument.zeo";
    let mut client = Client::new();
    for (version, expression) in [
        (1, "number(h.Se\n);"),
        (2, "number(h. Se\n);"),
        (3, "number(h.Se  \n);"),
        (4, "h. Se"),
        (5, "h.Se "),
        (6, "h.Se\t"),
    ] {
        let source = format!(
            "struct Holder {{ Selected: i32 }}\nfn number(n: i32) -> i32 {{ return n; }}\n\
             fn main() -> i32 {{ const h = Holder {{ Selected: 1 }}; return {expression}\n}}"
        );
        if version == 1 {
            client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"version":version,"text":source}}),
            );
        } else {
            client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        }
        client.diagnostics(uri, version);
        let start = source.lines().nth(2).unwrap().rfind("Se").unwrap();
        let response = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":2,"character":start+2}}),
        );
        let edit = &response["result"]["items"][0]["textEdit"];
        assert_eq!(
            edit,
            &json!({"range":{"start":{"line":2,"character":start},"end":{"line":2,"character":start+2}},"newText":"Selected"}),
            "{response}"
        );
    }
    client.shutdown();
}

#[test]
fn enum_arm_completion_preserves_commas_and_ignores_comments_and_strings() {
    let uri = "untitled:arm-trivia.zeo";
    let mut client = Client::new();
    let original = "enum Value { Empty, Symbol }\nfn main() -> i32 { return match Value.Empty {\n    Value.Empty => 1,\n    _ => 0,\n}; }";
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":original}}),
    );
    assert_eq!(client.diagnostics(uri, 1), json!([]));
    for (version, before, after, expected) in [
        (2, "Value.Empty => 1,", "Value.Sy,", Some("Symbol")),
        (
            3,
            "Value.Empty => 1,",
            "Value.Sy // TODO\n    Value.Empty => 1,",
            Some("Symbol"),
        ),
        (4, "_ => 0,", "_ => 0,\n    Value. // TODO.Sy", None),
        (5, "_ => 0,", "_ => 0,\n    Value. /* TODO.Sy */", None),
        (
            6,
            "Value.Empty => 1,",
            "Value.Empty => { _ = \"Value.Sy\"; 1 },",
            None,
        ),
        (
            7,
            "Value.Empty => 1,",
            "Value.Sy /* note */\n    Value.Empty => 1,",
            Some("Symbol"),
        ),
        (
            8,
            "Value.Empty => 1,",
            "Value.Sy, /* first */ /* second */",
            Some("Symbol"),
        ),
    ] {
        let source = original.replace(before, after);
        client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        client.diagnostics(uri, version);
        let (line, start) = source
            .lines()
            .enumerate()
            .find_map(|(line, row)| {
                row.find("Sy")
                    .filter(|_| line != 0)
                    .map(|start| (line, start))
            })
            .unwrap();
        let response = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":start+2}}),
        );
        if let Some(label) = expected {
            assert_eq!(
                response["result"]["items"][0]["textEdit"],
                json!({"range":{"start":{"line":line,"character":start},"end":{"line":line,"character":start+2}},"newText":label}),
                "{response}"
            );
        } else {
            assert_eq!(response["result"]["items"], json!([]), "{response}");
        }
    }
    client.shutdown();
}
