use crate::common::Workspace;
use crate::{Client, LspWorkspaceExt};
use serde_json::json;

#[test]
fn cpp_owned_string_helpers_complete_and_keep_call_origins() {
    let project = Workspace::new("zeo-lsp-cpp-string");
    project.write(
        "api.hpp",
        "#include <string>\nstd::string copy(std::string value);\n",
    );
    let source = r#"cpp import api from "api.hpp" { copy; }
fn measure() -> Result<usize, api.CppError> {
    unsafe {
        const text = try api.copy("hello");
        defer api.destroy(move text);
        _ = text.len();
        _ = text.bytes();
        _ = api.CppString_bytes(&text);
        return Result.Ok(api.CppString_len(&text));
    }
}
fn main() -> i32 { return 0; }
"#;
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]));
    for (line, needle, detail) in [
        (
            3,
            "copy",
            "fn copy(value: Text) -> Result<CppString, CppError>",
        ),
        (5, ".len", "fn len(value: &CppString) -> usize"),
        (6, ".bytes", "fn bytes(value: &CppString) -> Slice"),
        (7, "CppString_bytes", "fn bytes(value: &CppString) -> Slice"),
        (8, "CppString_len", "fn len(value: &CppString) -> usize"),
    ] {
        let character = source.lines().nth(line).unwrap().find(needle).unwrap() + 1;
        let position =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        let definition = client.request("textDocument/definition", &position);
        assert_eq!(
            definition["result"]["uri"],
            project.uri("api.hpp"),
            "{definition}"
        );
        let hover = client.request("textDocument/hover", &position);
        assert_eq!(hover["result"]["contents"]["value"], detail, "{hover}");
    }

    let character = source.lines().nth(6).unwrap().find("bytes").unwrap();
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":6,"character":character}}),
    );
    for method in ["len", "bytes"] {
        assert!(
            completion["result"]["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["label"] == method)),
            "{completion}"
        );
    }
    client.shutdown();
}

#[test]
fn private_cpp_owner_fields_use_the_import_site_in_lsp_diagnostics() {
    let project = Workspace::new("zeo-lsp-cpp-private-field");
    project.write(
        "api.hpp",
        "#include <string>\nstd::string make_string();\nstruct Owner {};\n",
    );
    let source = r#"cpp import api from "api.hpp" { make_string; Owner { new; } }
fn string_raw(value: &api.CppString) -> RawPointer { return (*value).raw; }
fn owner_raw(value: &api.Owner) -> RawPointer { return (*value).raw; }
fn main() -> i32 { return 0; }
"#;
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    let rendered = diagnostics.to_string();
    if rendered.contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert!(!rendered.contains(".cpp-generated.zeo"), "{diagnostics}");
    let items = diagnostics.as_array().unwrap();
    assert_eq!(items.len(), 2, "{diagnostics}");
    for (diagnostic, line) in items.iter().zip([1, 2]) {
        assert_eq!(diagnostic["code"], "E0302", "{diagnostic}");
        assert_eq!(diagnostic["range"]["start"]["line"], line, "{diagnostic}");
        let related = &diagnostic["relatedInformation"][0]["location"];
        assert_eq!(related["uri"], uri, "{diagnostic}");
        assert_eq!(related["range"]["start"]["line"], 0, "{diagnostic}");
    }
    client.shutdown();
}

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
    let (line, mapping) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("catch demo::"))
        .unwrap();
    let header = include_str!("../interop/fixtures/cpp-exceptions/api.hpp");
    let header_line = header
        .lines()
        .position(|line| line.starts_with("struct ParseError"))
        .unwrap();
    for character in [
        mapping.find("ParseError").unwrap(),
        mapping.rfind("Parse").unwrap(),
    ] {
        let params =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        let definition = client.request("textDocument/definition", &params);
        assert_eq!(
            definition["result"]["uri"],
            project.uri("api.hpp"),
            "{definition}"
        );
        assert_eq!(
            definition["result"]["range"]["start"]["line"], header_line,
            "{definition}"
        );
        let hover = client.request("textDocument/hover", &params);
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .is_some_and(|detail| detail.contains("CppError.Parse")
                    && detail.contains("demo::ParseError")),
            "{hover}"
        );
        let rename = client.request("textDocument/prepareRename", &params);
        assert!(rename["error"].is_object(), "{rename}");
    }
    let tokens = client.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":uri}}),
    );
    assert!(
        tokens["result"]["data"]
            .as_array()
            .is_some_and(|tokens| !tokens.is_empty()),
        "{tokens}"
    );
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
fn imported_c_value_struct_completes_and_navigates_to_header() {
    let project = Workspace::new("zeo-lsp-c-value");
    project.write(
        "api.h",
        "typedef struct NativePoint { int x; int y; } NativePoint;\nNativePoint origin(void);\n",
    );
    let source = concat!(
        "c import api from \"api.h\" { origin; value NativePoint as Point; }\n",
        "fn main() -> i32 { unsafe { const point: api.Point = api.origin(); return point.x; } }\n",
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
    assert_eq!(diagnostics, json!([]));
    for (line, name) in [(0, "NativePoint"), (1, "Point")] {
        let character = source.lines().nth(line).unwrap().find(name).unwrap();
        let position =
            json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        let definition = client.request("textDocument/definition", position.clone());
        assert_eq!(
            definition["result"]["uri"],
            project.uri("api.h"),
            "{definition}"
        );
        assert_eq!(
            definition["result"]["range"]["start"]["line"], 0,
            "{definition}"
        );
        let hover = client.request("textDocument/hover", position);
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .unwrap_or("")
                .contains("struct Point"),
            "{hover}"
        );
    }
    for (version, prefix, expected) in [
        (2, "Nat", "value NativePoint;"),
        (3, "value Nat", "NativePoint;"),
    ] {
        let source = format!(
            "c import api from \"api.h\" {{\n    {prefix}\n}}\nfn main() -> i32 {{ return 0; }}\n"
        );
        client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
        client.diagnostics(&uri, version);
        let completion = client.request(
            "textDocument/completion",
            json!({"textDocument":{"uri":uri},"position":{"line":1,"character":4+prefix.len()}}),
        );
        let items = completion["result"]["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|item| item["label"] == "NativePoint"
                    && item["textEdit"]["newText"] == expected),
            "{completion}"
        );
    }
    let unfinished = "c import api from \"api.h\" {\n    value NativePoint as Point;\n    ori\n}\nfn main() -> i32 { return 0; }\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":4},"contentChanges":[{"text":unfinished}]}),
    );
    client.diagnostics(&uri, 4);
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":2,"character":7}}),
    );
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "origin" && item["detail"] == "fn origin() -> Point"),
        "{completion}"
    );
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
    project.write("package.toml", "manifest-version = 1\n[package]\nname = \"c-editor-probe\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n[c]\ninclude-dirs = [\"src/vendor\"]\ndefines = { MAGIC_VALUE = \"1\" }\n[c.windows-x64]\ninclude-dirs = [\"src/host\"]\ndefines = { MAGIC_VALUE = \"42\" }\n[c.windows-arm64]\ninclude-dirs = [\"src/host\"]\ndefines = { MAGIC_VALUE = \"42\" }\n[c.linux-x64]\ninclude-dirs = [\"src/host\"]\ndefines = { MAGIC_VALUE = \"42\" }\n[c.linux-arm64]\ninclude-dirs = [\"src/host\"]\ndefines = { MAGIC_VALUE = \"42\" }\n[c.macos-arm64]\ninclude-dirs = [\"src/host\"]\ndefines = { MAGIC_VALUE = \"42\" }\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n");
    let header = if cfg!(any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(
            target_arch = "aarch64",
            any(windows, target_os = "linux", target_os = "macos")
        ),
    )) {
        "src/host/math.h"
    } else {
        "src/vendor/math.h"
    };
    let magic = if header == "src/host/math.h" {
        "MAGIC_VALUE"
    } else {
        "42"
    };
    project.write(header, "int answer(int value);\nint extra(int value);\nenum { SUCCESS = 1, FAILURE = -1 };\n#define MAGIC MAGIC_REPLACEMENT\n#define BAD(x) (x)\ntypedef void (*handler)(void *);\n#define NO_HANDLER ((handler)0)\n#define NO_CONTEXT ((void *)0)\n#define BUILTIN ((void *)(__UINTPTR_TYPE__)__builtin_LINE())\n#define BUILTIN_COLUMN ((void *)(__UINTPTR_TYPE__)__builtin_COLUMN())\n#define FUNCTION_SIZE ((void *)(__UINTPTR_TYPE__)sizeof(__func__))\n#define FUNCTION_EXTENSION_SIZE sizeof(__FUNCTION__)\n#define PRETTY_FUNCTION_SIZE sizeof(__PRETTY_FUNCTION__)\n#define FUNCSIG_SIZE sizeof(__FUNCSIG__)\nenum { LOC = 42 };\n#define LOC(x) (__LINE__ + (x))\n#define ENUM_ALIAS LOC\n#define DISCARD(x) 42\n#define STABLE DISCARD(__LINE__)\n".replace("MAGIC_REPLACEMENT", magic).as_str());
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
        if std::env::var_os("ZEO_REQUIRE_LIBCLANG").is_none()
            && diagnostics.to_string().contains("requires libclang")
        {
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
            for name in [
                "BUILTIN",
                "BUILTIN_COLUMN",
                "FUNCTION_SIZE",
                "FUNCTION_EXTENSION_SIZE",
                "PRETTY_FUNCTION_SIZE",
                "FUNCSIG_SIZE",
            ] {
                assert!(!items.iter().any(|item| item["label"] == name), "{result}");
            }
            for name in ["ENUM_ALIAS", "STABLE"] {
                let candidate = items
                    .iter()
                    .find(|item| item["label"] == name)
                    .unwrap_or_else(|| panic!("{result}"));
                assert_eq!(candidate["detail"], format!("const {name}: i64 = 42"));
                assert_eq!(candidate["textEdit"]["newText"], format!("macro {name};"));
            }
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
            for (name, ty) in [
                ("NO_HANDLER", "Callback<RawPointer, void>"),
                ("NO_CONTEXT", "RawPointer"),
            ] {
                let candidate = items
                    .iter()
                    .find(|item| item["label"] == name)
                    .unwrap_or_else(|| panic!("{result}"));
                assert_eq!(candidate["textEdit"]["newText"], format!("macro {name};"));
                assert_eq!(candidate["detail"], format!("const {name}: {ty} = 0"));
            }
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
    let constants = concat!(
        "c import math from \"math.h\" {\n",
        "    answer;\n    macro MAGIC;\n    SUCCESS;\n",
        "    macro NO_HANDLER as Missing;\n    macro NO_CONTEXT;\n}\n",
        "fn main() -> i32 {\n    _ = math.Missing;\n    _ = math.NO_CONTEXT;\n    return 0;\n}\n",
    );
    client.notify(
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":5},"contentChanges":[{"text":constants}]}),
    );
    assert_eq!(client.diagnostics(&uri, 5), json!([]));
    for (line, character, name, detail) in [
        (2, 12, "MAGIC", "const MAGIC: i64 = 42"),
        (3, 7, "SUCCESS", "const SUCCESS: i32 = 1"),
        (
            4,
            13,
            "NO_HANDLER",
            "const Missing: Callback<RawPointer, void> = 0",
        ),
        (
            4,
            26,
            "Missing",
            "const Missing: Callback<RawPointer, void> = 0",
        ),
        (5, 13, "NO_CONTEXT", "const NO_CONTEXT: RawPointer = 0"),
        (
            8,
            14,
            "Missing",
            "const Missing: Callback<RawPointer, void> = 0",
        ),
        (9, 14, "NO_CONTEXT", "const NO_CONTEXT: RawPointer = 0"),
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
            project.uri(header),
            "{name}: {definition}"
        );
    }
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":8,"character":13}}),
    );
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "Missing"
                && item["detail"] == "const Missing: Callback<RawPointer, void> = 0"),
        "{completion}"
    );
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

#[test]
fn cpp_selection_names_and_aliases_navigate_to_header_declarations() {
    let project = Workspace::new("zeo lsp cpp selections");
    let header = concat!(
        "#pragma once\n",
        "#define API_VERSION 3\n",
        "namespace demo {\n",
        "inline constexpr int limit = 8;\n",
        "struct Point { int x; int y; };\n",
        "int choose(double) noexcept;\n",
        "int choose(int value) noexcept;\n",
        "template <typename T> T identity(T value) noexcept { return value; }\n",
        "struct Box {\n",
        "  Box(int value);\n",
        "  int operator()() const noexcept;\n",
        "  int value;\n",
        "  const Point& operator[](int) const noexcept;\n",
        "};\n",
        "}\n"
    );
    project.write("api.hpp", header);
    let source = concat!(
        "cpp import api from \"api.hpp\" {\n",
        "  macro API_VERSION as Version;\n",
        "  demo::limit as Limit;\n",
        "  value demo::Point as PointValue;\n",
        "  demo::choose(int) as pick;\n",
        "  demo::identity<double> as pick_double;\n",
        "  demo::Box as BoxHandle {\n",
        "    new(int) as create;\n",
        "    operator()() const as read;\n",
        "    value as field;\n",
        "    operator[](int) const as at;\n",
        "  }\n",
        "}\n",
        "fn main() -> i32 { return 0; }\n",
    );
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]));
    for (line, name, alias, header_line, detail) in [
        (1, "API_VERSION", "Version", 1, "const Version"),
        (2, "demo::limit", "Limit", 3, "const Limit"),
        (3, "demo::Point", "PointValue", 4, "struct PointValue"),
        (4, "demo::choose", "pick", 6, "fn pick(value: i32) -> i32"),
        (
            5,
            "demo::identity<double>",
            "pick_double",
            7,
            "fn pick_double(value: f64) -> f64",
        ),
        (6, "demo::Box", "BoxHandle", 8, "struct BoxHandle"),
        (7, "new", "create", 9, "fn create(value: i32)"),
        (
            8,
            "operator()",
            "read",
            10,
            "fn read(self: &BoxHandle) -> i32",
        ),
        (9, "value", "field", 11, "fn field(self: &BoxHandle) -> i32"),
        (10, "operator[]", "at;", 12, "fn at(self: &BoxHandle"),
    ] {
        let text = source.lines().nth(line).unwrap();
        for token in [name, alias] {
            let character = text.find(token).unwrap() + token.len() / 2;
            let params =
                json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
            let hover = client.request("textDocument/hover", &params);
            assert!(
                hover["result"]["contents"]["value"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(detail),
                "{token}: {hover}"
            );
            let definition = client.request("textDocument/definition", &params);
            assert_eq!(
                definition["result"]["uri"],
                project.uri("api.hpp"),
                "{token}: {definition}"
            );
            assert_eq!(
                definition["result"]["range"]["start"]["line"], header_line,
                "{token}: {definition}"
            );
            let rename = client.request("textDocument/prepareRename", &params);
            assert!(rename["error"].is_object(), "{token}: {rename}");
        }
    }
    let tokens = client.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument":{"uri":uri}}),
    );
    assert!(
        tokens["result"]["data"]
            .as_array()
            .is_some_and(|tokens| !tokens.is_empty()),
        "{tokens}"
    );
    client.shutdown();
}

#[test]
fn cpp_header_change_invalidates_editor_inspection_without_disk_cache() {
    let project = Workspace::new("zeo lsp cpp cache");
    project.write("api.hpp", "#include \"detail.hpp\"\n");
    project.write("detail.hpp", "int answer(int value) noexcept;\n");
    let source = "cpp import api from \"api.hpp\" { answer; }\nfn main() -> i32 { return 0; }\n";
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]));
    for (version, expected) in [(2, "i32"), (3, "f64")] {
        if version == 3 {
            project.write("detail.hpp", "\ndouble answer(double value) noexcept;\n");
        }
        let version = if version == 3 {
            client.notify(
                "workspace/didChangeWatchedFiles",
                json!({"changes":[
                    {"uri":project.uri("detail.hpp"),"type":2}
                ]}),
            );
            2
        } else {
            client.notify("textDocument/didChange", json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":source}]}));
            version
        };
        assert_eq!(client.diagnostics(&uri, version), json!([]));
        let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("answer").unwrap()}});
        let hover = client.request("textDocument/hover", &params);
        assert_eq!(
            hover["result"]["contents"]["value"],
            format!("fn answer(value: {expected}) -> {expected}"),
            "{hover}"
        );
        let definition = client.request("textDocument/definition", &params);
        assert_eq!(
            definition["result"]["uri"],
            project.uri("detail.hpp"),
            "{definition}"
        );
        assert_eq!(
            definition["result"]["range"]["start"]["line"],
            u32::from(expected == "f64"),
            "{definition}"
        );
        assert!(!project.join(".zeo-cache").exists());
    }
    client.shutdown();
}

#[test]
fn newly_available_cpp_header_refreshes_hover_with_or_without_a_watch_event() {
    for (include, watched) in [
        ("opt.hpp", false),
        ("opt.hpp", true),
        ("existing/opt.hpp", false),
        ("existing/nested/opt.hpp", false),
        ("build/opt.hpp", false),
    ] {
        check_cpp_optional_header(include, watched, None);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn cpp_optional_header_symlink_refreshes_when_its_target_appears() {
    let external = Workspace::new("zeo lsp external header");
    check_cpp_optional_header(
        "existing/opt.hpp",
        false,
        Some(&external.join("target.hpp")),
    );
}

fn check_cpp_optional_header(include: &str, watched: bool, link_target: Option<&std::path::Path>) {
    let project = Workspace::new("zeo lsp optional header");
    let (define, operand) = if include == "existing/nested/opt.hpp" {
        (
            format!("#define OPTIONAL_HEADER \"{include}\"\n"),
            "OPTIONAL_HEADER".to_owned(),
        )
    } else {
        (String::new(), format!("\"{include}\""))
    };
    project.write("api.hpp", &format!(
            "#include \"exceptions.hpp\"\n{define}#if __has_include({operand})\n#include {operand}\n#else\nint answer() noexcept;\n#endif\n"
        ));
    std::fs::create_dir_all(project.join(include).parent().unwrap()).unwrap();
    if let Some(target) = link_target {
        let link = project.join(include);
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink(target, &link);
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_file(target, &link);
        #[cfg(not(any(unix, windows)))]
        let result: std::io::Result<()> = Err(std::io::ErrorKind::Unsupported.into());
        if let Err(error) = result {
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || (cfg!(windows) && error.raw_os_error() == Some(1314))
            {
                eprintln!("file symlink creation is unavailable: {error}");
                return;
            }
            panic!("cannot create optional header symlink: {error}");
        }
    }

    project.write("exceptions.hpp", "#pragma once\n");
    let source = "cpp import api from \"api.hpp\" { answer; }\nfn main() -> i32 { return 0; }\n";
    project.write("main.zeo", source);
    let uri = project.uri("main.zeo");
    let mut client = Client::new();
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument":{"uri":uri,"version":1,"text":source}}),
    );
    let diagnostics = client.diagnostics(&uri, 1);
    if diagnostics.to_string().contains("requires libclang") {
        client.shutdown();
        return;
    }
    assert_eq!(diagnostics, json!([]));
    let params = json!({"textDocument":{"uri":uri},"position":{"line":0,"character":source.find("answer").unwrap()}});
    let hover = client.request("textDocument/hover", &params);
    assert_eq!(
        hover["result"]["contents"]["value"], "fn answer() -> i32",
        "{hover}"
    );

    let target = link_target.map_or_else(|| project.join(include), std::path::Path::to_owned);
    std::fs::write(target, "double answer() noexcept;\n").unwrap();
    let version = if watched {
        client.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes":[
                {"uri":project.uri(include),"type":1}
            ]}),
        );
        1
    } else {
        client.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":source}]}),
        );
        2
    };
    assert_eq!(client.diagnostics(&uri, version), json!([]));
    let hover = client.request("textDocument/hover", &params);
    assert_eq!(
        hover["result"]["contents"]["value"], "fn answer() -> f64",
        "{include}, watched={watched}: {hover}"
    );
    assert!(!project.join(".zeo-cache").exists());
    client.shutdown();
}
