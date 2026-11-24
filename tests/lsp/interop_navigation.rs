use crate::common::Workspace;
use crate::{Client, LspWorkspaceExt};
use serde_json::json;

#[test]
fn cpp_exception_policy_survives_lsp_overlays() {
    let project = Workspace::new("zeo-lsp-cpp-exceptions");
    project.write(
        "api.hpp",
        include_str!("../interop/fixtures/cpp-exceptions/api.hpp"),
    );
    let source = r#"cpp import api from "api.hpp" {
    catch demo::ParseError as Parse;
    capture what;
    demo::fail;
}
fn main() -> i32 {
    unsafe {
        match api.fail(1) {
            Result.Ok(value) => { return value; }
            Result.Err(error) => {
                match error {
                    api.CppError.Parse(message) => { if message.truncated { return 1; } }
                    _ => {}
                }
            }
        }
    }
    return 0;
}
"#;
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    let incomplete = source.replace("Parse(message)", "");
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":incomplete}]}),
    );
    let _ = client.diagnostics(&uri, 2);
    let line = source
        .lines()
        .position(|line| line.contains("api.CppError.Parse"))
        .unwrap();
    let column = source.lines().nth(line).unwrap().find("Parse").unwrap();
    let completions = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":line,"character":column}}),
    );
    assert!(
        completions["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "Parse"),
        "{completions}"
    );
    let broken = source.replace("demo::ParseError", "demo::Missing");
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":broken}]}),
    );
    let diagnostics = client.diagnostics(&uri, 3);
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic["code"], "E0205", "{diagnostics}");
    assert_eq!(
        diagnostic["range"]["start"],
        json!({"line":1,"character":10}),
        "{diagnostics}"
    );
    assert_eq!(
        diagnostic["range"]["end"],
        json!({"line":1,"character":23}),
        "{diagnostics}"
    );
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("demo::Missing"),
        "{diagnostics}"
    );
    assert!(
        !diagnostics
            .to_string()
            .contains("zeo-cpp-exception-probe.cpp"),
        "{diagnostics}"
    );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":4},"contentChanges":[{"text":source}]}),
    );
    assert_eq!(client.diagnostics(&uri, 4), json!([]));
    assert_eq!(
        std::fs::read_to_string(project.join("main.zeo")).unwrap(),
        source
    );
    client.shutdown();
}

#[test]
fn semantic_navigation_uses_current_buffers_and_real_definitions() {
    let project = Workspace::new("zeo lsp ü");
    project.write("helper/value.zeo", "pub fn value() -> i32 { return 42; }");
    let uri = project.uri("main.zeo");
    let text = "use helper as h;\nfn main() -> i32 { return h.value(); }";
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":text}}),
    );
    assert_eq!(client.diagnostics(&uri, 1), json!([]));
    let params = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":29}});
    let hover = client.request("textDocument/hover", params.clone());
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("i32"),
        "{hover}"
    );
    let definition = client.request("textDocument/definition", params.clone());
    assert_eq!(definition["result"]["uri"], project.uri("helper/value.zeo"));
    assert_eq!(definition["result"]["range"]["start"]["character"], 7);
    let symbols = client.request("workspace/symbol", json!({"query":"value"}));
    assert_eq!(symbols["result"].as_array().unwrap().len(), 1);
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn retained() -> i32 { return 0; } fn main("}]}));
    let stale = client.request("textDocument/hover", params);
    assert_eq!(stale["error"]["code"], -32801);
    client.diagnostics(&uri, 2);
    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({"textDocument":{"uri":uri}}),
    );
    assert!(
        symbols["result"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "retained")
    );
    client.shutdown();
}

#[test]
fn imported_cpp_call_navigates_to_header() {
    let project = Workspace::new("zeo lsp ü");
    project.write(
        "math.hpp",
        "namespace demo { int answer(int value) noexcept { return value + 1; } }\n",
    );
    let source = "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(41); } }\n";
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    let definition = client.request(
        "textDocument/definition",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":43}}),
    );
    assert_eq!(
        definition["result"]["uri"],
        project.uri("math.hpp"),
        "{definition}"
    );
    assert_eq!(definition["result"]["range"]["start"]["line"], 0);
    let call = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":43}});
    let hover = client.request("textDocument/hover", call);
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("value: i32"),
        "{hover}"
    );
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":43}}),
    );
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "answer"
                && item["detail"].as_str().unwrap_or("").contains("value: i32")),
        "{completion}"
    );
    client.shutdown();
}

#[test]
fn imported_cpp_overloads_navigate_to_the_selected_declarations() {
    let project = Workspace::new("zeo lsp cpp overloads");
    project.write(
        "api.hpp",
        concat!(
            "int choose(double) noexcept;\nint choose(int) noexcept;\n",
            "struct Box {\n    int at(int) noexcept;\n    int at(int) const noexcept;\n};\n",
            "template<class T, int N> struct Sized {\n",
            "    virtual T measure(double) const & noexcept = 0;\n",
            "    virtual T measure(int) const & noexcept = 0;\n};\n",
        ),
    );
    let source = concat!(
        "cpp import api from \"api.hpp\" { choose(int) as pick; Box { at(int) const as read; } Sized<int,-2> { measure(int) const; } }\n",
        "fn main() -> i32 { unsafe { return api.pick(1); } }\n",
        "fn read(box: &api.Box) -> i32 { unsafe { return api.Box_read(box, 1); } }\n",
        "fn size(box: &api.Sized) -> i32 { unsafe { return api.measure(box, 1); } }\n",
    );
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    for (line, name, header_line) in [(1, "pick", 1), (2, "Box_read", 4), (3, "measure", 8)] {
        let character = source.lines().nth(line).unwrap().find(name).unwrap();
        let definition = client.request(
            "textDocument/definition",
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}}),
        );
        assert_eq!(
            definition["result"]["uri"],
            project.uri("api.hpp"),
            "{definition}"
        );
        assert_eq!(
            definition["result"]["range"]["start"]["line"], header_line,
            "{definition}"
        );
    }
    client.shutdown();
}

#[test]
fn imported_c_call_uses_header_names_and_location() {
    let project = Workspace::new("zeo lsp ü");
    project.write("math.h", "int answer(int measurement);\n");
    let source = "c import math from \"math.h\" { answer; }\nfn main() -> i32 { unsafe { return math.answer(41); } }\n";
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    let call = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":43}});
    let definition = client.request("textDocument/definition", call.clone());
    assert_eq!(
        definition["result"]["uri"],
        project.uri("math.h"),
        "{definition}"
    );
    let hover = client.request("textDocument/hover", call);
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("measurement: i32"),
        "{hover}"
    );
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":40}}),
    );
    let items = completion["result"]["items"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["answer"],
        "{completion}"
    );
    let selected = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("answer;").unwrap()+2}});
    let selected_hover = client.request("textDocument/hover", selected.clone());
    assert!(
        selected_hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("measurement: i32"),
        "{selected_hover}"
    );
    let selected_definition = client.request("textDocument/definition", selected);
    assert_eq!(
        selected_definition["result"]["uri"],
        project.uri("math.h"),
        "{selected_definition}"
    );
    let renamed = "c import math from \"math.h\" { answer as compute; }\nfn main() -> i32 { unsafe { return math.compute(41); } }\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":renamed}]}),
    );
    assert_eq!(client.diagnostics(&uri, 2), json!([]));
    let selected = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":renamed.find("answer as").unwrap()+2}});
    let renamed_definition = client.request("textDocument/definition", selected);
    assert_eq!(
        renamed_definition["result"]["uri"],
        project.uri("math.h"),
        "{renamed_definition}"
    );
    client.shutdown();
}

#[test]
fn c_import_list_completes_header_declarations() {
    let project = Workspace::new("zeo lsp ü");
    project.write("package.toml", "manifest-version = 1\n[package]\nname = \"c-editor-probe\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n[c]\ninclude-dirs = [\"src/vendor\"]\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n");
    project.write("src/vendor/math.h", "int answer(int value);\nint extra(int value);\nenum { SUCCESS = 1 };\n#define MAGIC 42\n#define BAD(x) (x)\n");
    let uri = project.uri("src/app/main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    for (version, source, character, expected, insertion) in [
        (
            1,
            "c import math from \"math.h\" {\n    answer;\n    \n}\nfn main() -> i32 { return 0; }\n",
            4,
            "extra",
            "extra;",
        ),
        (
            2,
            "c import math from \"math.h\" {\n    answer;\n    ex\n}\nfn main() -> i32 { return 0; }\n",
            6,
            "extra",
            "extra;",
        ),
        (
            3,
            "c import math from \"math.h\" {\n    answer;\n    macro MA\n}\nfn main() -> i32 { return 0; }\n",
            12,
            "MAGIC",
            "MAGIC;",
        ),
    ] {
        if version == 1 {
            client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"version":version,"text":source}}),
            );
        } else {
            client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        }
        let diagnostics = client.diagnostics(&uri, version);
        if diagnostics.to_string().contains("requires libclang") {
            client.shutdown();
            return;
        }
        let result = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":2,"character":character}}),
        );
        let items = result["result"]["items"].as_array().unwrap();
        let item = items
            .iter()
            .find(|item| item["label"] == expected)
            .unwrap_or_else(|| panic!("{result}"));
        assert_eq!(item["textEdit"]["newText"], insertion);
        assert_eq!(
            item["detail"],
            if version == 3 {
                "const MAGIC: i64 = 42"
            } else {
                "fn extra(value: i32) -> i32"
            }
        );
        assert!(
            !items.iter().any(|item| item["label"] == "answer"
                || item["label"] == "BAD"
                || item["label"] == "main"),
            "{result}"
        );
        if version == 1 {
            assert_eq!(
                items
                    .iter()
                    .find(|item| item["label"] == "SUCCESS")
                    .unwrap()["detail"],
                "const SUCCESS: i32 = 1"
            );
            assert_eq!(
                items.iter().find(|item| item["label"] == "MAGIC").unwrap()["textEdit"]["newText"],
                "macro MAGIC;"
            );
        }
    }
    let unfinished = "c import math from \"math.h\" {\n    \n}\nfn main() -> i32 { return 0; }\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":4},"contentChanges":[{"text":unfinished}]}),
    );
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":4}}),
    );
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "answer"),
        "{completion}"
    );
    let constants = "c import math from \"math.h\" {\n    answer;\n    macro MAGIC;\n    SUCCESS;\n}\nfn main() -> i32 { return 0; }\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":5},"contentChanges":[{"text":constants}]}),
    );
    assert_eq!(client.diagnostics(&uri, 5), json!([]));
    for (line, character, name, detail) in [
        (2, 12, "MAGIC", "const MAGIC: i64 = 42"),
        (3, 7, "SUCCESS", "const SUCCESS: i32 = 1"),
    ] {
        let params =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        let hover = client.request("textDocument/hover", params.clone());
        assert_eq!(
            hover["result"]["contents"]["value"], detail,
            "{name}: {hover}"
        );
        let definition = client.request("textDocument/definition", params);
        assert_eq!(
            definition["result"]["uri"],
            project.uri("src/vendor/math.h"),
            "{name}: {definition}"
        );
    }
    client.shutdown();
}

#[test]
fn imported_cpp_method_shows_header_parameter_names() {
    let project = Workspace::new("zeo lsp ü");
    project.write("package.toml", "manifest-version = 1\n[package]\nname = \"cpp-editor-probe\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n[cpp]\ninclude-dirs = [\"src/vendor\"]\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n");
    project.write(
        "src/vendor/counter.hpp",
        "namespace demo { struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int add(int amount) noexcept { value += amount; return value; } double updateEstimate(double mea) { return mea; } }; }\n",
    );
    let source = "cpp import counter from \"counter.hpp\";\nfn main() -> i32 { unsafe { match counter.Counter(40) { Result.Ok(owner) => { var value = move owner; defer counter.destroy(move value); match counter.updateEstimate(&mut value, 2.0) { Result.Ok(_) => {} Result.Err(_) => {} } return counter.add(&mut value, 2); } Result.Err(_) => { return 1; } } } }\n";
    project.write("src/app/main.zeo", source);
    let uri = project.uri("src/app/main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    let value_column = source.lines().nth(1).unwrap().find("var value").unwrap() + 4;
    let value_params =
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":value_column}});
    let value_hover = client.request("textDocument/hover", value_params);
    assert_eq!(
        value_hover["result"]["contents"]["value"], "value: Counter",
        "{value_hover}"
    );
    let column = source.lines().nth(1).unwrap().find("counter.add").unwrap() + 9;
    let params = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}});
    let definition = client.request("textDocument/definition", params.clone());
    assert_eq!(
        definition["result"]["uri"],
        project.uri("src/vendor/counter.hpp"),
        "{definition}"
    );
    let hover = client.request("textDocument/hover", params.clone());
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("amount: i32"),
        "{hover}"
    );
    assert!(
        !hover["result"]["contents"]["value"]
            .as_str()
            .unwrap_or("")
            .contains("@editable:"),
        "{hover}"
    );
    let column = source
        .lines()
        .nth(1)
        .unwrap()
        .find("counter.updateEstimate")
        .unwrap()
        + 9;
    let update_params =
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}});
    let hover = client.request("textDocument/hover", update_params.clone());
    assert_eq!(
        hover["result"]["contents"]["value"],
        "fn updateEstimate(self: &mut Counter, mea: f64) -> Result<f64, CppError>",
        "{hover}"
    );
    let completion = client.request("textDocument/completion", update_params);
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "updateEstimate"
                && item["detail"]
                    == "fn updateEstimate(self: &mut Counter, mea: f64) -> Result<f64, CppError>"),
        "{completion}"
    );
    let call_column = source
        .lines()
        .nth(1)
        .unwrap()
        .find("updateEstimate(&mut value, 2.0")
        .unwrap()
        + "updateEstimate(&mut value, 2.0".len();
    let signature = client.request(
        "textDocument/signatureHelp",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":call_column}}),
    );
    assert_eq!(
        signature["result"]["signatures"][0]["label"],
        "fn updateEstimate(self: &mut Counter, mea: f64) -> Result<f64, CppError>",
        "{signature}"
    );
    for name in ["counter.Counter(", "counter.destroy("] {
        let column = source.lines().nth(1).unwrap().find(name).unwrap() + 8;
        let params = json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}});
        let definition = client.request("textDocument/definition", params.clone());
        assert_eq!(
            definition["result"]["uri"],
            project.uri("src/vendor/counter.hpp"),
            "{definition}"
        );
        let hover = client.request("textDocument/hover", params.clone());
        let text = hover["result"]["contents"]["value"].as_str().unwrap_or("");
        assert!(!text.contains("@editable:"), "{hover}");
        let label = if name == "counter.Counter(" {
            assert!(
                text.contains("fn Counter(initial: i32) -> Result<Counter, CppError>"),
                "{hover}"
            );
            "Counter"
        } else {
            assert!(
                text.contains("fn destroy(self: Counter) -> void"),
                "{hover}"
            );
            "destroy"
        };
        let completion = client.request("textDocument/completion", params);
        assert!(
            completion["result"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == label
                    && !item["detail"].as_str().unwrap_or("").contains("@editable:")),
            "{completion}"
        );
        assert!(
            !completion["result"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == "Counter_new" || item["label"] == "Counter_release"),
            "{completion}"
        );
    }
    let call_column =
        source.lines().nth(1).unwrap().find("Counter(40").unwrap() + "Counter(40".len();
    let signature = client.request(
        "textDocument/signatureHelp",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":call_column}}),
    );
    assert_eq!(
        signature["result"]["signatures"][0]["label"],
        "fn Counter(initial: i32) -> Result<Counter, CppError>",
        "{signature}"
    );
    let completion = client.request("textDocument/completion", params);
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "add"
                && item["detail"]
                    .as_str()
                    .unwrap_or("")
                    .contains("amount: i32")),
        "{completion}"
    );
    let incomplete = source.replacen("return counter.add", "counter.; return counter.add", 1);
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":incomplete}]}),
    );
    let _ = client.diagnostics(&uri, 2);
    let column = incomplete
        .lines()
        .nth(1)
        .unwrap()
        .find("counter.;")
        .unwrap()
        + "counter.".len();
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}}),
    );
    let items = completion["result"]["items"].as_array().unwrap();
    for name in ["Counter", "CppError", "destroy", "add", "updateEstimate"] {
        assert!(
            items.iter().any(|item| item["label"] == name),
            "missing {name}: {completion}"
        );
    }
    assert!(
        !items
            .iter()
            .any(|item| item["label"] == "value" || item["label"] == "Result"),
        "{completion}"
    );
    let incomplete = source.replacen(
        "defer counter.destroy",
        "counter.\n defer counter.destroy",
        1,
    );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":incomplete}]}),
    );
    let _ = client.diagnostics(&uri, 3);
    let column = incomplete
        .lines()
        .nth(1)
        .unwrap()
        .rfind("counter.")
        .unwrap()
        + "counter.".len();
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}}),
    );
    let items = completion["result"]["items"].as_array().unwrap();
    for name in ["Counter", "CppError", "destroy", "add", "updateEstimate"] {
        assert!(
            items.iter().any(|item| item["label"] == name),
            "missing {name}: {completion}"
        );
    }
    let incomplete = source.replacen(
        "defer counter.destroy",
        "counter.CppError.\n defer counter.destroy",
        1,
    );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":4},"contentChanges":[{"text":incomplete}]}),
    );
    let _ = client.diagnostics(&uri, 4);
    let column = incomplete
        .lines()
        .nth(1)
        .unwrap()
        .rfind("counter.CppError.")
        .unwrap()
        + "counter.CppError.".len();
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}}),
    );
    let items = completion["result"]["items"].as_array().unwrap();
    for name in ["AllocationFailure", "StandardException", "UnknownException"] {
        assert!(
            items.iter().any(|item| item["label"] == name),
            "missing {name}: {completion}"
        );
    }
    assert!(
        !items
            .iter()
            .any(|item| item["label"] == "Counter" || item["label"] == "destroy"),
        "{completion}"
    );
    let incomplete = source.replacen(
        "Result.Err(_) => { return 1; }",
        "Result.Err(error) => { match error { counter.CppError.\n } return 1; }",
        1,
    );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":5},"contentChanges":[{"text":incomplete}]}),
    );
    let _ = client.diagnostics(&uri, 5);
    let column = incomplete
        .lines()
        .nth(1)
        .unwrap()
        .rfind("counter.CppError.")
        .unwrap()
        + "counter.CppError.".len();
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":1,"character":column}}),
    );
    let items = completion["result"]["items"].as_array().unwrap();
    for name in ["AllocationFailure", "StandardException", "UnknownException"] {
        assert!(
            items.iter().any(|item| item["label"] == name),
            "missing {name}: {completion}"
        );
    }
    client.shutdown();
}

#[test]
fn imported_cpp_implicit_members_keep_distinct_hovers_for_shared_header_origins() {
    let project = Workspace::new("zeo lsp shared");
    project.write("box.hpp", "namespace demo { struct Box { int value; }; }\n");
    let source = "cpp import api from \"box.hpp\" { demo::Box { new; value; } }\nfn main() -> i32 { unsafe { match api.Box() { Result.Ok(b) => { var item = move b; defer api.destroy(move item); api.set_value(&mut item, 7); return api.value(&item); } Result.Err(_) => { return 1; } } } }\n";
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    for (needle, expected) in [
        ("api.Box()", "fn Box() -> Result<Box, CppError>"),
        ("api.destroy", "fn destroy(self: Box) -> void"),
        (
            "api.set_value",
            "fn set_value(self: &mut Box, value: i32) -> void",
        ),
        ("api.value", "fn value(self: &Box) -> i32"),
    ] {
        let character = source.lines().nth(1).unwrap().find(needle).unwrap() + 4;
        let params =
            json!({"textDocument":{"uri":uri},"position":{"line":1,"character":character}});
        let definition = client.request("textDocument/definition", params.clone());
        assert_eq!(
            definition["result"]["uri"],
            project.uri("box.hpp"),
            "{needle}: {definition}"
        );
        let hover = client.request("textDocument/hover", params);
        assert_eq!(
            hover["result"]["contents"]["value"], expected,
            "{needle}: {hover}"
        );
    }
    client.shutdown();
}

#[test]
fn imported_cpp_value_signatures_navigate_to_the_header() {
    let project = Workspace::new("zeo lsp cpp value ABI");
    project.write(
        "api.hpp",
        r"#include <string_view>
struct Context;
enum class Mode : unsigned short { Ready = 50000 };
struct Vec { float x, y; constexpr Vec(float x, float y): x(x), y(y) {} };
struct IO { int value; };
inline IO& get_io() noexcept { static IO io; return io; }
inline Context* get_context() noexcept { return nullptr; }
inline Vec translate(const Vec& point, Mode mode, const IO& io, std::string_view label, Context* context) noexcept { return point; }
",
    );
    let source = r#"cpp import api from "api.hpp" {
    get_io;
    get_context;
    translate;
    IO as Settings { value; }
    value Vec as Point;
}
fn main() -> i32 {
    unsafe {
        const io = api.get_io();
        const point = api.Point { x: 1.0, y: 2.0 };
        const moved = api.translate(point, 50000, &io, "label", api.get_context());
        _ = moved;
    }
    return 0;
}
"#;
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::initialize(json!({"capabilities":{},"rootUri":project.uri("")}));
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]), "{diagnostics}");
    for (name, header_line, expected) in [
        ("get_io", 5, &["-> Settings"][..]),
        ("get_context", 6, &["-> RawPointer"][..]),
        (
            "translate",
            7,
            &[
                "point: Point",
                "mode: u16",
                "io: &Settings",
                "label: Text",
                "context: RawPointer",
                "-> Point",
            ][..],
        ),
    ] {
        let call = format!("api.{name}(");
        let (line, character) = source
            .lines()
            .enumerate()
            .find_map(|(line, text)| {
                text.find(&call)
                    .map(|position| (line, position + "api.".len()))
            })
            .unwrap();
        let position =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        let definition = client.request("textDocument/definition", position.clone());
        assert_eq!(
            definition["result"]["uri"],
            project.uri("api.hpp"),
            "{definition}"
        );
        assert_eq!(definition["result"]["range"]["start"]["line"], header_line);
        let hover = client.request("textDocument/hover", position);
        let contents = hover["result"]["contents"]["value"].as_str().unwrap_or("");
        for part in expected {
            assert!(contents.contains(part), "{hover}");
        }
    }
    client.shutdown();
}
