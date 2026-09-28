mod support;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

struct Client {
    child: Child,
    messages: Receiver<Value>,
}

impl Client {
    fn new() -> Self {
        Self::initialize(json!({"capabilities":{}}))
    }
    fn initialize(params: Value) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_zeo-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, messages) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("Content-Length: ") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                if send.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        let mut client = Self { child, messages };
        client.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":params}));
        let result = client.receive();
        assert_eq!(result["id"], 1);
        assert_eq!(
            result["result"]["capabilities"]["positionEncoding"],
            "utf-16"
        );
        client.notify("initialized", json!({}));
        client
    }
    fn send(&mut self, value: Value) {
        let bytes = serde_json::to_vec(&value).unwrap();
        let input = self.child.stdin.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n", bytes.len()).unwrap();
        input.write_all(&bytes).unwrap();
        input.flush().unwrap();
    }
    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}));
    }
    fn receive(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(15))
            .expect("server response")
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":42,"method":method,"params":params}));
        loop {
            let message = self.receive();
            if message["id"] == 42 {
                return message;
            }
        }
    }
    fn diagnostics(&self, uri: &str, version: i32) -> Value {
        loop {
            let message = self.receive();
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
                && message["params"]["version"] == version
            {
                return message["params"]["diagnostics"].clone();
            }
        }
    }
    fn shutdown(&mut self) {
        self.send(json!({"jsonrpc":"2.0","id":99,"method":"shutdown","params":null}));
        loop {
            if self.receive()["id"] == 99 {
                break;
            }
        }
        self.notify("exit", json!(null));
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn semantic_navigation_uses_current_buffers_and_real_definitions() {
    let project = Project::new();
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
    let project = Project::new();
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
fn imported_c_call_uses_header_names_and_location() {
    let project = Project::new();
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
    let project = Project::new();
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
        client.diagnostics(&uri, version);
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
    let project = Project::new();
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
fn core_module_same_file_navigation_and_call_help() {
    let project = Project::new();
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
fn editor_rejects_bare_intrinsics_and_accepts_explicit_std() {
    let project = Project::new();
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
    let qualified = "use std; fn main() -> i32 { const data = b\"X\"; if std.mem.len(data) == 1 { return 42; } return 0; }";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":qualified}]}),
    );
    assert_eq!(client.diagnostics(&uri, 2), json!([]));
    client.shutdown();
}

#[test]
fn package_namespace_navigation_and_completion_respect_visibility() {
    let project = Project::new();
    project.write(
        "src/main.zeo",
        "use std; fn main() -> i32 { return std.testing.expect(); }",
    );
    let dependency = Project::new();
    dependency.write("package.toml", "manifest-version = 1\n[package]\nname = 'std'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.lib]\nkind = 'static-library'\nroot-module = ''\n");
    dependency.write(
        "src/testing/testing.zeo",
        "pub fn expect() -> i32 { return 42; } private fn hidden() -> i32 { return 0; }",
    );
    project.write("package.toml", &format!("manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.std]\npath = {}\n", serde_json::to_string(&dependency.0).unwrap()));
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let project = Project::new();
    let dependency = Project::new();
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
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        "unsafe fn raw_slice(source: Slice) -> RawPointer"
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
            .contains("fn raw_slice(source: Slice)")
    );
    let hover = request(
        &mut client,
        "textDocument/hover",
        source.find("raw_slice").unwrap() + 2,
    );
    assert_eq!(
        hover["result"]["contents"]["value"],
        "unsafe fn raw_slice(source: Slice) -> RawPointer"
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
    let project = Project::new();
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
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let source = "// 💡\r\nstruct Seed { x:i32 } schema Fields=reflect.fields(Seed); comptime struct Made=reflect.record(Fields); fn main()->i32 { const value=new Made { x:42 }; {const value=0; const ignore=value;} return value.x; }";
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
    assert!(
        tokens.contains(&(1, body.find("value=0").unwrap() as u64, 5, 6, 1)),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&(1, body.find("Made=").unwrap() as u64, 4, 2, 3)),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&(1, body.rfind("x;").unwrap() as u64, 1, 7, 2)),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&(1, body.rfind("value.x").unwrap() as u64, 5, 6, 0)),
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
    let project = Project::new();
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
    let project = Project::new();
    project.write("helper/lib.zeo", "pub fn answer()->i32{return 42;}");
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    let source = "use helper; struct Item { value: i32 } fn main()->i32 { const item=new Item { value: helper.answer() }; return item.value; }";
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
    let project = Project::new();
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
    support::write(&path, format!("// changed\n{library}")).unwrap();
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
            assert_eq!(response["error"]["code"], -32800);
            break;
        }
    }
    client
        .send(json!({"jsonrpc":"2.0","id":51,"method":"textDocument/completion","params":params}));
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { return 0; }"}]}));
    loop {
        let response = client.receive();
        if response["id"] == 51 {
            assert_eq!(response["error"]["code"], -32801);
            break;
        }
    }
    client.shutdown();
}

#[test]
fn completion_uses_checker_scopes_import_visibility_and_member_types() {
    let project = Project::new();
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
            "struct Item { count: i32 } fn main() -> i32 { const item = new Item { count: 42 }; return item.co; }",
            "co;",
            "count",
            "main",
            "i32",
        ),
        (
            4,
            "struct Item { count: i32 } fn main() -> i32 { const item = new Item { count: 42 }; return item.; }",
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
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Project(std::path::PathBuf);
impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "zeo lsp ü {} {}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn uri(&self, path: &str) -> String {
        url::Url::from_file_path(self.0.join(path)).unwrap().into()
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        support::write(path, text).unwrap();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn multi_target_manifest_selects_open_document_target() {
    let project = Project::new();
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
    let project = Project::new();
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
    let project = Project::new();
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
    let project = Project::new();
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
    let project = Project::new();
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
    let small = Project::new();
    let large = Project::new();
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
    let app = Project::new();
    let dependency = Project::new();
    dependency.write("package.toml","manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n");
    let source = "pub fn value() -> i32 { const big: usize = 70000; return 42; } fn main() -> i32 { return value(); }";
    dependency.write("src/main.zeo", source);
    app.write("package.toml",&format!("manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = {}\n",serde_json::to_string(&dependency.0).unwrap()));
    let main = "use dep; fn main() -> i32 { return dep.value(); }";
    app.write("main.zeo", main);
    for project in [&app, &dependency] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let project = Project::new();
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
    let project = Project::new();
    project.write("choice.txt", "true");
    let uri = project.uri("main.zeo");
    let root = project.uri("");
    let mut client = Client::initialize(
        json!({"capabilities":{},"rootUri":root,"initializationOptions":{"comptimeInputs":{"choice":"choice.txt"}}}),
    );
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"use std; fn main() -> i32 { return std.comptime.input.choice(); }"}}));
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
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"use std; resource struct Thing { value: i32 }\r\nfn main() -> i32 { const value = new Thing { value: 1 }; std.ownership.leak(move value); return value.value; }"}}));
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
    client.notify("textDocument/didOpen",json!({"textDocument":{"uri":uri,"version":1,"text":"use std; fn loop_forever() -> i32 { while true {} return 0; } fn main() -> i32 { return std.comptime.eval(loop_forever()); }"}}));
    let diagnostics = client.diagnostics(uri, 1);
    assert!(diagnostics.to_string().contains("limit"), "{diagnostics}");
    client.notify("textDocument/didChange",json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"fn main() -> i32 { return 0; }"}]}));
    assert_eq!(client.diagnostics(uri, 2), json!([]));
    client.shutdown();
}
