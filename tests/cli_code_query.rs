//! Behavior of the live declaration reports through both compiler entry points.

mod common;

use common::{Workspace, zeo_bin};
use serde_json::Value;
use std::process::{Command, Output, Stdio};

/// Method declaration used to verify the exact source slice.
const METHOD: &str = "pub fn inc(\n        self: Self,\n        delta: i32,\n    ) -> i32 {\n        return add(self.value, delta);\n    }";

fn package() -> Workspace {
    let ws = Workspace::new("zeo-code-query");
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
    ws.write_file(
        "src/app/main.zeo",
        "use host.adapter as seam;\nfn main() -> i32 { return seam.step(40); }\n",
    );
    ws.write_file("src/clean/main.zeo", "fn main() -> i32 { return 0; }\n");
    ws.write_file(
        "src/host/adapter/adapter.zeo",
        &format!(
            r#"pub struct Counter {{ value: i32, }}
impl Counter {{
    {METHOD}
}}
enum Choice {{ One, Two }}
extern C fn native_step(n: i32) -> i32;
fn add(n: i32, delta: i32) -> i32 {{ return n + delta; }}
pub fn step(n: i32) -> i32 {{
    const counter = Counter {{ value: n }};
    return counter.inc(2);
}}
test "counts upward" {{}}
"#
        ),
    );
    ws
}

fn command(mut command: Command, ws: &Workspace) -> Command {
    command
        .current_dir(&ws.0)
        .env("CC", "no-such-native-compiler")
        .env_remove("ZEO_OUTPUT");
    command
}

fn run(ws: &Workspace, args: &[&str]) -> Output {
    command(zeo_bin(), ws).args(args).output().unwrap()
}

fn success(result: Output) -> String {
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

fn failure(result: Output) -> String {
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(result.stdout.is_empty(), "{result:?}");
    String::from_utf8(result.stderr).unwrap()
}

fn json(result: Output) -> Value {
    let report: Value = serde_json::from_str(&success(result)).unwrap();
    assert_eq!(report["schema_version"], 1, "{report}");
    report
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().unwrap()
}

fn symbol<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["qualified_name"] == name)
        .unwrap_or_else(|| panic!("missing {name} in {rows:?}"))
}

#[test]
fn map_lists_checked_declarations_without_a_native_compiler() {
    let ws = package();
    let human = success(run(&ws, &["map"]));
    assert!(
        human.contains("module host.adapter (src/host/adapter/adapter.zeo)\n"),
        "{human}"
    );
    assert!(
        human.contains("  src/host/adapter/adapter.zeo:3  pub method Counter.inc\n"),
        "{human}"
    );
    assert!(human.contains("private function add\n"), "{human}");
    assert!(human.contains("private enum Choice\n"), "{human}");
    assert!(human.contains("private test counts upward\n"), "{human}");
    assert!(!human.contains("  | "), "{human}");

    let report = json(run(&ws, &["map", "--format=json"]));
    let targets = array(&report, "targets");
    assert_eq!(targets.len(), 2, "{report}");
    assert_eq!(targets[0]["name"], "app");
    assert_eq!(targets[1]["name"], "clean");
    let app = &targets[0];
    let modules = array(app, "modules");
    assert_eq!(modules[0]["path"], "app");
    assert_eq!(app["entry"], modules[0]["id"]);
    assert_eq!(modules[1]["path"], "host.adapter");
    let symbols = array(app, "symbols");
    let method = symbol(symbols, "Counter.inc");
    assert_eq!(method["module"], modules[1]["id"]);
    assert_eq!(method["visibility"], "pub");
    assert_eq!(
        method["signature"],
        "pub fn inc( self: Self, delta: i32, ) -> i32"
    );
    assert_eq!(method["span"]["line"], 3);
    assert_eq!(method["span"]["column"], 12);
    assert_eq!(symbol(symbols, "native_step")["boundary"], "import");
    assert_eq!(symbol(symbols, "native_step")["link_name"], "native_step");
    assert_eq!(symbol(symbols, "counts upward")["visibility"], "private");
    assert!(!ws.join(".zeo-cache").exists());
}

#[test]
fn map_filters_visibility_kinds_and_targets() {
    let ws = package();
    let human = success(run(
        &ws,
        &[
            "map",
            "package.toml",
            "--target",
            "app",
            "--pub",
            "--kind",
            "method,record",
            "--sig",
        ],
    ));
    assert!(
        human.contains("pub record Counter  | pub struct Counter"),
        "{human}"
    );
    assert!(
        human.contains("pub method Counter.inc  | pub fn inc( self: Self, delta: i32, ) -> i32"),
        "{human}"
    );
    assert!(!human.contains("private "), "{human}");
    assert!(!human.contains("pub function step"), "{human}");
    assert!(!human.contains("module clean"), "{human}");

    let report = json(run(
        &ws,
        &[
            "map", "--format", "json", "--kind", "function", "--target", "app",
        ],
    ));
    let targets = array(&report, "targets");
    assert_eq!(targets.len(), 1, "{report}");
    let symbols = array(&targets[0], "symbols");
    assert_eq!(symbols.len(), 4, "{symbols:?}");
    assert!(symbols.iter().all(|row| row["kind"] == "function"));
    let report = json(run(
        &ws,
        &[
            "map",
            "--format=json",
            "--kind",
            "record",
            "--kind",
            "test",
            "--target",
            "app",
        ],
    ));
    let symbols = array(&array(&report, "targets")[0], "symbols");
    assert_eq!(symbols.len(), 2, "{symbols:?}");
    assert_eq!(symbols[0]["name"], "Counter");
    assert_eq!(symbols[1]["name"], "counts upward");
    assert!(!ws.join(".zeo-cache").exists());
}

#[test]
fn map_and_show_handle_a_loose_file() {
    let ws = Workspace::new("zeo-code-query-loose");
    ws.source("fn main() -> i32 { return 0; }\n");
    let report = json(run(
        &ws,
        &[
            "map",
            "input.zeo",
            "--format=json",
            "--platform",
            "host",
            "--single-threaded",
        ],
    ));
    let target = &array(&report, "targets")[0];
    assert!(target["name"].is_null());
    assert_eq!(
        symbol(array(target, "symbols"), "main")["span"]["file"],
        "input.zeo"
    );
    let report = json(run(
        &ws,
        &[
            "show",
            "--symbol",
            "main",
            "input.zeo",
            "--format=json",
            "--body",
        ],
    ));
    assert_eq!(
        array(&report, "matches")[0]["body"],
        "fn main() -> i32 { return 0; }"
    );
    assert!(!ws.join(".zeo-cache").exists());
}

#[test]
fn show_matches_bare_qualified_and_module_qualified_names() {
    let ws = package();
    for args in [
        &["show", "inc", "--format=json"][..],
        &["show", "Counter.inc", "--format=json"],
        &[
            "show",
            "package.toml",
            "host.adapter.Counter.inc",
            "--format=json",
        ],
        &["show", "--symbol", "Counter.inc", "--format=json"],
        &[
            "show",
            "package.toml",
            "--symbol",
            "Counter.inc",
            "--format",
            "json",
        ],
    ] {
        let report = json(run(&ws, args));
        let rows = array(&report, "matches");
        assert_eq!(rows.len(), 1, "{args:?}: {rows:?}");
        assert_eq!(rows[0]["qualified_name"], "Counter.inc");
        assert_eq!(rows[0]["target"], "app");
        assert!(rows[0]["body"].is_null());
        assert!(array(&rows[0], "callers").is_empty());
        assert!(array(&rows[0], "callees").is_empty());
    }
    let report = json(run(&ws, &["show", "main", "--format=json"]));
    let rows = array(&report, "matches");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["target"], "app");
    assert_eq!(rows[1]["target"], "clean");
}

#[test]
fn show_reports_full_body_and_checked_call_edges() {
    let ws = package();
    let args = ["show", "Counter.inc", "--body", "--callers", "--callees"];
    let human = success(run(&ws, &args));
    assert!(human.starts_with("pub method Counter.inc\nmodule: host.adapter\nlocation: src/host/adapter/adapter.zeo:3-8\n"), "{human}");
    assert!(
        human.contains(&format!("\nbody:\n{METHOD}\ncallers:")),
        "{human}"
    );
    assert!(
        human.contains("  src/host/adapter/adapter.zeo:15  step\n"),
        "{human}"
    );
    assert!(
        human.contains("  src/host/adapter/adapter.zeo:7  host.adapter.add\n"),
        "{human}"
    );

    let output = json(run(&ws, &[&args[..], &["--format=json"]].concat()));
    let row = &array(&output, "matches")[0];
    assert_eq!(row["body"], METHOD);
    assert_eq!(row["decl_span"]["line"], 3);
    assert_eq!(row["decl_span"]["column"], 5);
    assert_eq!(row["decl_span"]["end_line"], 8);
    assert_eq!(row["decl_span"]["end_column"], 6);
    let callers = array(row, "callers");
    assert_eq!(callers.len(), 1, "{callers:?}");
    assert_eq!(callers[0]["caller"], "step");
    assert_eq!(callers[0]["callee"], "counter.inc");
    let callees = array(row, "callees");
    assert_eq!(callees.len(), 1, "{callees:?}");
    assert_eq!(callees[0]["name"], "add");
    assert_eq!(callees[0]["call_span"]["line"], 7);

    let output = json(run(
        &ws,
        &["show", "host.adapter.add", "--callers", "--format=json"],
    ));
    assert_eq!(
        array(&array(&output, "matches")[0], "callers")[0]["caller"],
        "Counter.inc"
    );
    let boundary = success(run(&ws, &["show", "native_step", "--body"]));
    assert!(
        boundary.contains(
            "boundary: import (native_step)\nbody:\nextern C fn native_step(n: i32) -> i32;\n"
        ),
        "{boundary}"
    );
    assert!(!ws.join(".zeo-cache").exists());
}

#[test]
fn rejects_bad_query_arguments_and_forwards_diagnostic_formats() {
    let ws = package();
    for (args, expected) in [
        (
            &["show", "unknown"][..],
            "symbol 'unknown' not found; run 'zeo map' to list declarations",
        ),
        (&["show"], "expected a symbol"),
        (&["map", "x", "y"], "too many positional arguments"),
        (
            &["show", "x", "y", "--symbol", "z"],
            "too many positional arguments",
        ),
        (
            &["map", "--kind", "method,banana"],
            "unknown declaration kind 'banana'",
        ),
        (&["map", "--kind", "record,"], "unknown declaration kind ''"),
        (
            &["map", "--format=banana"],
            "expected query format human or json",
        ),
        (
            &["show", "main", "--format", "json", "--format=human"],
            "--format may only be specified once",
        ),
        (&["map", "--banana"], "unknown map option '--banana'"),
        (&["show", "--pub"], "unknown show option '--pub'"),
        (
            &["map", "--kind", "--diagnostic-format=json"],
            "unknown declaration kind '--diagnostic-format=json'",
        ),
        (
            &["show", "--format", "--diagnostic-format=json"],
            "expected query format human or json",
        ),
        (
            &["show", "--symbol", "--diagnostic-format=json"],
            "symbol '--diagnostic-format=json' not found",
        ),
        (
            &["map", "--target", "--diagnostic-format=json", "--banana"],
            "unknown map option '--banana'",
        ),
    ] {
        let error = failure(run(&ws, args));
        assert!(error.contains(expected), "{args:?}: {error}");
        assert!(!error.starts_with('{'), "{args:?}: {error}");
    }

    for (args, expected) in [
        (
            &["map", "--kind", "banana", "--diagnostic-format=json"][..],
            "unknown declaration kind 'banana'",
        ),
        (
            &["show", "--diagnostic-format", "json", "unknown"],
            "symbol 'unknown' not found; run 'zeo map' to list declarations",
        ),
        (
            &["map", "--", "--diagnostic-format=json"],
            "unknown map option '--'",
        ),
    ] {
        let err = failure(run(&ws, args));
        let report: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(report["diagnostics"][0]["message"], expected, "{report}");
    }

    ws.write_file("invalid.zeo", "fn main() -> i32 { return 0 }\n");
    for args in [
        &["map", "invalid.zeo", "--diagnostic-format=compact"][..],
        &["show", "invalid.zeo", "main", "--diagnostic-format=compact"],
    ] {
        let error = failure(run(&ws, args));
        assert!(error.contains("error[E0001]"), "{error}");
        assert!(!error.contains(" | "), "{error}");
    }
}

#[test]
fn rust_queries_exit_successfully_when_stdout_is_closed() {
    let ws = package();
    for args in [
        &["map"][..],
        &["map", "--format=json"],
        &["show", "Counter.inc", "--format=json"],
        &["map", "--help"],
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        // The Rust harness binary is available even when the behavior suite selects another compiler.
        let result = command(Command::new(env!("CARGO_BIN_EXE_zeo")), &ws)
            .args(args)
            .stdout(Stdio::from(writer))
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        assert!(result.stderr.is_empty(), "{args:?}: {result:?}");
    }
}

#[test]
fn interface_members_inherit_the_interfaces_visibility() {
    let ws = Workspace::new("zeo-code-query-interface");
    ws.source(
        "pub interface Value { type Item; const OFFSET: i32; fn read(value: &Self) -> i32; }\n\
         private interface Hidden { type Item; const OFFSET: i32; fn read(value: &Self) -> i32; }\n\
         fn main() -> i32 { return 0; }\n",
    );
    let report = json(run(&ws, &["map", "input.zeo", "--pub", "--format=json"]));
    let symbols = array(&array(&report, "targets")[0], "symbols");
    assert_eq!(symbols.len(), 4, "{symbols:?}");
    for (member, kind) in [
        ("read", "method"),
        ("Item", "associated_type"),
        ("OFFSET", "associated_constant"),
    ] {
        assert_eq!(symbol(symbols, &format!("Value.{member}"))["kind"], kind);
        for (owner, visibility) in [("Value", "pub"), ("Hidden", "private")] {
            let name = format!("{owner}.{member}");
            let report = json(run(&ws, &["show", "input.zeo", &name, "--format=json"]));
            let row = &array(&report, "matches")[0];
            assert_eq!(row["visibility"], visibility, "{report}");
        }
    }
}

#[test]
fn compound_method_owners_keep_their_full_type_names() {
    let ws = Workspace::new("zeo-code-query-compound");
    ws.source(
        "interface Read { fn read(value: &Self) -> i32; }\n\
         impl Read for [i32;\n    2] { fn read(value: &Self) -> i32 { return 2; } }\n\
         impl Read for [i32; 3] { fn read(value: &Self) -> i32 { return 3; } }\n\
         impl Read for (i32,\n    i32) { fn read(value: &Self) -> i32 { return 4; } }\n\
         fn main() -> i32 { return 0; }\n",
    );
    let report = json(run(
        &ws,
        &["map", "input.zeo", "--kind", "method", "--format=json"],
    ));
    let symbols = array(&array(&report, "targets")[0], "symbols");
    assert_eq!(symbols.len(), 4, "{symbols:?}");
    for owner in ["[i32; 2]", "[i32; 3]", "(i32, i32)"] {
        let name = format!("{owner}.read");
        assert_eq!(symbol(symbols, &name)["name"], "read");
        let report = json(run(&ws, &["show", "input.zeo", &name, "--format=json"]));
        let matches = array(&report, "matches");
        assert_eq!(matches.len(), 1, "{report}");
        assert_eq!(matches[0]["qualified_name"], name);
    }
}

#[test]
fn consumed_option_values_do_not_set_checker_flags() {
    let ws = Workspace::new("zeo-code-query-consumed");
    ws.source("fn main() -> i32 { return 0; }\n");
    for command in [&["map", "input.zeo"][..], &["show", "input.zeo", "main"]] {
        let atomics = [
            command,
            &["--package-cache", "--target-atomics", "--single-threaded"],
        ]
        .concat();
        success(run(&ws, &atomics));
        let pointer_bits = [
            command,
            &[
                "--package-cache",
                "--target-pointer-bits",
                "--platform",
                "wasm32-freestanding",
            ],
        ]
        .concat();
        success(run(&ws, &pointer_bits));
    }
}

#[test]
fn invalid_target_values_are_rejected_even_when_followed_by_valid_values() {
    let ws = Workspace::new("zeo-code-query-target-validation");
    ws.source("fn main() -> i32 { return 0; }\n");
    for (flag, valid, expected) in [
        ("--platform", "host", "unsupported platform"),
        ("--native-target", "x86_64-windows", "ARCH-OS"),
    ] {
        for command in [&["map", "input.zeo"][..], &["show", "input.zeo", "main"]] {
            let args = [command, &[flag, "invalid", flag, valid]].concat();
            let err = failure(run(&ws, &args));
            assert!(err.contains(expected), "{args:?}: {err}");
        }
    }
}

#[test]
fn duplicate_native_targets_are_rejected() {
    let ws = Workspace::new("zeo-code-query-duplicate-native-target");
    ws.source("fn main() -> i32 { return 0; }\n");
    for command in [&["map", "input.zeo"][..], &["show", "input.zeo", "main"]] {
        for second in ["x86_64-windows", "invalid"] {
            let args = [
                command,
                &[
                    "--native-target",
                    "x86_64-windows",
                    "--native-target",
                    second,
                ],
            ]
            .concat();
            let err = failure(run(&ws, &args));
            assert!(err.contains("duplicate --native-target"), "{args:?}: {err}");
        }
    }
}

#[test]
fn help_takes_precedence_over_invalid_target_values() {
    let ws = Workspace::new("zeo-code-query-target-help");
    ws.source("fn main() -> i32 { return 0; }\n");
    for command in ["map", "show"] {
        let help = success(run(&ws, &[command, "--help"]));
        for flag in ["--help", "-h"] {
            for target in ["--platform", "--native-target"] {
                let args = [command, "input.zeo", flag, target, "invalid"];
                assert_eq!(success(run(&ws, &args)), help, "{args:?}");
                let args = [&args[..], &["--diagnostic-format=json"]].concat();
                let err = failure(run(&ws, &args));
                let report: Value = serde_json::from_str(&err).unwrap();
                assert_eq!(
                    report["diagnostics"][0]["message"],
                    "--diagnostic-format is not supported with help",
                    "{args:?}: {report}"
                );
            }
        }
    }
}

#[test]
fn signatures_preserve_spaces_and_escapes_inside_literals() {
    let ws = Workspace::new("zeo-code-query-quoted-signature");
    ws.source(
        "fn main() -> i32 { return 0; }\ntest  \"seed  twice\" {}\ntest  \"seed\\\"  again\" {}\n",
    );
    let report = json(run(
        &ws,
        &["map", "input.zeo", "--kind", "test", "--format=json"],
    ));
    let symbols = array(&array(&report, "targets")[0], "symbols");
    assert_eq!(
        symbol(symbols, "seed  twice")["signature"],
        r#"test "seed  twice""#
    );
    let report = json(run(
        &ws,
        &["show", "input.zeo", "seed\"  again", "--format=json"],
    ));
    assert_eq!(
        array(&report, "matches")[0]["signature"],
        r#"test "seed\"  again""#
    );
}
