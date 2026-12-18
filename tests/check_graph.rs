mod common;

use common::{Workspace, zeo_bin};
use serde_json::{Value, json};
use std::process::Output;

fn run(ws: &Workspace, args: &[&str]) -> Output {
    zeo_bin()
        .current_dir(&ws.0)
        .env("CC", "no-such-native-compiler")
        .args(args)
        .output()
        .unwrap()
}

fn graph(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["schema_version"], 1);
    json
}

fn rows<'a>(target: &'a Value, key: &str) -> &'a [Value] {
    target[key].as_array().unwrap()
}

fn row<'a>(rows: &'a [Value], field: &str, expected: &str) -> &'a Value {
    rows.iter()
        .find(|row| row[field] == expected)
        .unwrap_or_else(|| panic!("missing {field}={expected} in {rows:#?}"))
}

const MAIN: &str = r"use host.adapter as seam;
// extern C fn bogus(); bogus();
fn main() -> i32 {
    return seam /* alias */ . step(
        41, // fake_call()
    );
}
";

fn package() -> Workspace {
    let ws = Workspace::new("zeo-check-graph");
    ws.write_file(
        "package.toml",
        r#"
manifest-version = 1
[package]
name = "inspection"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[targets.clean]
kind = "executable"
root-module = "clean"
"#,
    );
    ws.write_file("src/app/main.zeo", MAIN);
    ws.write_file("src/clean/main.zeo", "fn main() -> i32 { return 0; }");
    ws.write_file(
        "src/host/adapter/adapter.zeo",
        r"extern C fn native_step(n: i32) -> i32;
pub fn step(n: i32) -> i32 { unsafe { return native_step(n); } }
",
    );
    ws
}

#[test]
fn manifest_graph_resolves_alias_and_ffi_with_current_spans() {
    let ws = package();
    let args = ["check", "--target", "app", "--emit-graph=json"];
    let cold = run(&ws, &args);
    let report = graph(&cold);
    assert!(!ws.join(".zeo-cache").exists());
    let app = &report["targets"][0];
    assert_eq!(app["name"], "app");
    let modules = rows(app, "modules");
    let adapter = row(modules, "path", "host.adapter");
    assert_eq!(adapter["files"], json!(["src/host/adapter/adapter.zeo"]));

    let import = row(rows(app, "imports"), "alias", "seam");
    assert_eq!(import["path"], "host.adapter");
    assert_eq!(import["module"], app["entry"]);
    assert_eq!(import["target"], adapter["id"]);
    assert_eq!(
        import["span"],
        json!({
            "file": "src/app/main.zeo", "line": 1, "column": 5, "end_line": 1, "end_column": 25
        })
    );
    let calls = rows(app, "calls");
    assert_eq!(calls.len(), 2);
    let call = row(calls, "callee", "seam.step");
    assert_eq!(call["target"]["module"], adapter["id"]);
    assert_eq!(call["target"]["name"], "step");
    assert_eq!(
        call["span"],
        json!({
            "file": "src/app/main.zeo", "line": 4, "column": 12, "end_line": 6, "end_column": 6
        })
    );
    let external = row(rows(app, "symbols"), "name", "native_step");
    assert_eq!(external["boundary"], "import");
    assert_eq!(external["link_name"], "native_step");
    assert_eq!(
        external["span"],
        json!({
            "file": "src/host/adapter/adapter.zeo", "line": 1, "column": 13, "end_line": 1, "end_column": 24
        })
    );
    let ffi_target = &row(calls, "callee", "native_step")["target"];
    assert_eq!(ffi_target["boundary"], "import");
    assert_eq!(ffi_target["link_name"], "native_step");
    assert_eq!(ffi_target["span"], external["span"]);

    let emit = run(
        &ws,
        &["emit-c", "package.toml", "-o", "emitted", "--target", "app"],
    );
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    assert!(ws.join(".zeo-cache").is_dir());
    let warm = run(&ws, &args);
    assert_eq!(warm.stdout, cold.stdout);
    ws.write_file(
        "src/app/main.zeo",
        &format!("\r\n{}", MAIN.replace('\n', "\r\n")),
    );
    let edited = graph(&run(&ws, &args));
    let call = row(rows(&edited["targets"][0], "calls"), "callee", "seam.step");
    assert_eq!(
        call["span"],
        json!({
            "file": "src/app/main.zeo", "line": 5, "column": 12, "end_line": 7, "end_column": 6
        })
    );

    let all = graph(&run(&ws, &["check", "package.toml", "--emit-graph=json"]));
    assert_eq!(all["targets"][0]["name"], "app");
    assert_eq!(all["targets"][1]["name"], "clean");
    assert_eq!(all["targets"][1]["calls"], json!([]));
}

#[test]
fn header_aliases_preserve_the_native_symbol_without_a_generated_location() {
    let ws = Workspace::new("zeo-check-graph-header");
    ws.write_file("shim.h", "int spawn_raw(int value);\n");
    ws.source(
        r#"
c import host from "shim.h" { spawn_raw as run; }
fn main() -> i32 { unsafe { return host.run(42); } }
"#,
    );
    let report = graph(&run(&ws, &["check", "input.zeo", "--emit-graph=json"]));
    let target = &report["targets"][0];
    let import = row(rows(target, "imports"), "alias", "host");
    assert_eq!(rows(target, "imports").len(), 1);
    assert_eq!(import["kind"], "c");
    assert_eq!(import["path"], "shim.h");
    let call = row(rows(target, "calls"), "callee", "host.run");
    assert_eq!(call["target"]["module"], import["target"]);
    assert_eq!(call["target"]["name"], "run");
    assert_eq!(call["target"]["link_name"], "spawn_raw");
    assert_eq!(call["target"]["boundary"], "import");
    assert_eq!(call["target"]["span"], Value::Null);
    assert_eq!(call["span"]["file"], "input.zeo");
}

#[test]
fn standalone_distinguishes_specialized_and_indirect_calls() {
    let ws = Workspace::new("zeo-check-graph-standalone");
    ws.write_file(
        "src/main.zeo",
        r"use intrinsic;
fn identity<T>(x: T) -> T { return move x; }
fn invoke(callback: Callback<i32, i32>) -> i32 { return callback(1); }
fn add_one(x: i32) -> i32 { return x + 1; }
fn main() -> i32 {
    /* café */ const first = identity::<i32>(invoke(add_one));
    comptime if false { return unselected(0); }
    return first;
}
",
    );
    let as_file = run(&ws, &["check", "src/main.zeo", "--emit-graph=json"]);
    let as_module = run(&ws, &["check", "src", "--emit-graph=json"]);
    let report = graph(&as_file);
    graph(&as_module);
    assert_eq!(as_file.stdout, as_module.stdout);
    let target = &report["targets"][0];
    assert_eq!(target["name"], Value::Null);
    let calls = rows(target, "calls");
    let direct = row(calls, "callee", "identity");
    assert_eq!(direct["target"]["name"], "identity");
    assert_eq!(direct["span"]["column"], 31);
    assert_eq!(direct["span"]["file"], "main.zeo");
    assert_eq!(row(calls, "callee", "invoke")["target"]["name"], "invoke");
    assert_eq!(row(calls, "callee", "callback")["target"], Value::Null);
    assert_eq!(row(calls, "callee", "unselected")["target"], Value::Null);
}

#[test]
fn generic_call_sites_report_the_concrete_method_candidates() {
    let ws = Workspace::new("zeo-check-graph-methods");
    ws.source(
        r"interface Value { fn read(value: &Self) -> i32; }
impl Value for i32 { fn read(value: &Self) -> i32 { return *value; } }
impl Value for u32 { fn read(value: &Self) -> i32 { return 2; } }
fn get<T: Value>(value: &T) -> i32 { return T.read(value); }
fn main() -> i32 {
    const s: i32 = 40;
    const u: u32 = 2;
    return get::<i32>(&s) + get::<u32>(&u);
}
",
    );
    let report = graph(&run(&ws, &["check", "input.zeo", "--emit-graph=json"]));
    let method = row(rows(&report["targets"][0], "calls"), "callee", "T.read");
    assert_eq!(method["target"], Value::Null);
    let candidates = rows(method, "candidates");
    assert_eq!(candidates.len(), 2);
    for (candidate, line) in candidates.iter().zip([2, 3]) {
        assert_eq!(candidate["name"], "read");
        assert_eq!(candidate["span"]["line"], line);
    }
}

#[test]
fn grouped_callees_preserve_the_written_text_and_full_call_span() {
    let ws = Workspace::new("zeo-check-graph-grouping");
    ws.source(
        r"use intrinsic;
struct Widget { x: i32, }
impl Widget { fn read(self: Self) -> i32 { return self.x; } }
fn make() -> Widget { return Widget { x: 42 }; }
fn add(n: i32) -> i32 { return n + 1; }
fn pick() -> Callback<i32, i32> { return add; }
fn main() -> i32 {
    const a = (make()).read();
    return a + ((/* café */ pick()))(40) + (add)(1);
}
",
    );
    let report = graph(&run(&ws, &["check", "input.zeo", "--emit-graph=json"]));
    let calls = rows(&report["targets"][0], "calls");
    let method = row(calls, "callee", "(make()).read");
    assert_eq!(method["target"]["name"], "read");
    assert_eq!(
        method["span"],
        json!({
            "file": "input.zeo", "line": 8, "column": 15, "end_line": 8, "end_column": 30
        })
    );
    let callback = row(calls, "callee", "((/* café */ pick()))");
    assert_eq!(callback["target"], Value::Null);
    assert_eq!(
        callback["span"],
        json!({
            "file": "input.zeo", "line": 9, "column": 16, "end_line": 9, "end_column": 42
        })
    );
    assert_eq!(row(calls, "callee", "pick")["span"]["column"], 30);
    assert_eq!(row(calls, "callee", "(add)")["target"]["name"], "add");
}

#[test]
fn failed_target_publishes_only_the_established_diagnostic() {
    let ws = package();
    ws.write_file(
        "src/clean/main.zeo",
        "fn main() -> i32 { return missing(); }",
    );
    let plain = run(&ws, &["check", "--diagnostic-format=json"]);
    let inspection = run(
        &ws,
        &["check", "--emit-graph=json", "--diagnostic-format=json"],
    );
    assert_eq!(inspection.status.code(), Some(1));
    assert!(inspection.stdout.is_empty());
    assert_eq!(inspection.stderr, plain.stderr);
    assert!(!inspection.stderr.is_empty());
    let selected = run(&ws, &["check", "--target", "app"]);
    assert!(selected.status.success());
    assert!(selected.stdout.is_empty());
    for args in [
        &["check", "--emit-graph=xml"][..],
        &["lint", "--emit-graph=json"][..],
    ] {
        let rejected = run(&ws, args);
        assert_eq!(rejected.status.code(), Some(1));
        assert!(rejected.stdout.is_empty());
    }
    let help = run(&ws, &["check", "--help"]);
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--emit-graph=json")
    );
}
