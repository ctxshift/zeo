mod common;

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// Stable codes in the order published by both compiler implementations.
const CODES: [&str; 13] = [
    "E0001", "E0201", "E0202", "E0203", "E0204", "E0205", "E0301", "E0302", "E9000", "EDEV",
    "ETOOL", "W0001", "W0002",
];

fn run(args: &[&str]) -> Output {
    common::zeo_bin()
        .env_remove("ZEO_OUTPUT")
        .arg("explain")
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "exit {:?}, stderr {:?}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

fn explain_json(args: &[&str]) -> Value {
    serde_json::from_str(&success(run(args))).unwrap()
}

fn assert_error(output: Output, message: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains(message), "{stderr:?}");
}

#[test]
fn lists_every_code_in_canonical_order_in_both_formats() {
    let human = success(run(&["--list"]));
    let json = explain_json(&["--list", "--format=json"]);
    assert_eq!(json["schema_version"], 1);
    let codes = json["codes"].as_array().unwrap();
    let listed: Vec<_> = codes
        .iter()
        .map(|entry| entry["code"].as_str().unwrap())
        .collect();
    assert_eq!(listed, CODES);
    assert_eq!(human.lines().count(), CODES.len());
    for (line, entry) in human.lines().zip(codes) {
        assert_eq!(entry.as_object().unwrap().len(), 5);
        assert!(line.starts_with(entry["code"].as_str().unwrap()), "{line}");
        for key in ["title", "summary"] {
            assert!(line.contains(entry[key].as_str().unwrap()), "{line}");
        }
    }
}

#[test]
fn explains_each_code_and_agrees_with_the_catalog_index() {
    let index = explain_json(&["--list", "--format=json"]);
    for row in index["codes"].as_array().unwrap() {
        let code = row["code"].as_str().unwrap();
        let human = success(run(&[code]));
        let report = explain_json(&[code, "--format=json"]);
        assert_eq!(report["schema_version"], 1);
        assert_eq!(report.as_object().unwrap().len(), 10);
        for field in ["code", "severity", "category", "title", "summary"] {
            assert_eq!(report[field], row[field], "{code} {field}");
            let text = report[field].as_str().unwrap();
            assert!(!text.is_empty() && human.contains(text), "{code} {field}");
        }
        assert_eq!(
            report["severity"],
            if code.starts_with('W') {
                "warning"
            } else {
                "error"
            }
        );
        for field in ["common_causes", "safe_fixes"] {
            let items = report[field].as_array().unwrap();
            assert!(!items.is_empty(), "{code} {field}");
            for item in items {
                let item = item.as_str().unwrap();
                assert!(!item.is_empty() && human.contains(item), "{code} {field}");
            }
        }
        for field in ["example_bad", "example_good"] {
            let example = report[field].as_str().unwrap();
            assert!(
                !example.is_empty() && human.contains(example),
                "{code} {field}"
            );
        }
    }
    assert_eq!(
        explain_json(&["e0302", "--format=json"]),
        explain_json(&["E0302", "--format=json"])
    );
    assert_error(
        run(&["E9999"]),
        "unknown diagnostic code 'E9999'; run 'zeo explain --list'",
    );
}

#[test]
fn safe_fixes_and_good_examples_preserve_safety_checks() {
    for code in CODES {
        let report = explain_json(&[code, "--format=json"]);
        let advice = report["safe_fixes"].as_array().unwrap();
        for fix in advice
            .iter()
            .chain(std::iter::once(&report["example_good"]))
        {
            let text = fix.as_str().unwrap();
            assert!(!suggests_bypass(text), "{code}: {text}");
        }
    }
}

fn suggests_bypass(text: &str) -> bool {
    let normalized: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    [
        "unsafe{",
        "std.ownership.leak",
        "intrinsic.ownership.leak",
        "std.num.truncate",
        "core.num.truncate",
        "intrinsic.num.truncate",
        "--runtime-checks=off",
        "--runtime-checksoff",
        "lossycast",
        "leaktheresource",
    ]
    .iter()
    .any(|bypass| normalized.contains(bypass))
}

#[test]
fn safety_predicate_detects_bypasses_with_case_and_spacing() {
    for bypass in [
        "UNSAFE {",
        "unsafe{",
        "std . ownership . leak(value)",
        "STD.num.truncate(i32, value)",
        "--RUNTIME-CHECKS = OFF",
        "--runtime-checks\t off",
    ] {
        assert!(suggests_bypass(bypass), "{bypass}");
    }
    assert!(!suggests_bypass(
        "Use a checked conversion and defer cleanup."
    ));
}

#[test]
fn validates_explain_arguments() {
    assert_eq!(
        success(run(&["E0302"])),
        success(run(&["E0302", "--format=human"]))
    );
    assert_eq!(
        explain_json(&["--format", "json", "E0302"]),
        explain_json(&["E0302", "--format=json"])
    );
    for (args, message) in [
        (&[][..], "expected a diagnostic code or --list"),
        (
            &["--list", "E0302"][..],
            "expected a diagnostic code or --list",
        ),
        (
            &["E0302", "E0001"][..],
            "expected at most one diagnostic code",
        ),
        (
            &["E0302", "--format=xml"][..],
            "expected explain format human or json",
        ),
        (
            &["E0302", "--format="][..],
            "expected explain format human or json",
        ),
        (&["E0302", "--format"][..], "--format requires a value"),
        (&["--format", "--list"][..], "--format requires a value"),
        (
            &["--list", "--format=json", "--format", "human"][..],
            "--format may only be specified once",
        ),
        (
            &["--list", "--list"][..],
            "--list may only be specified once",
        ),
        (
            &["E0302", "--unknown"][..],
            "unknown explain option '--unknown'",
        ),
    ] {
        assert_error(run(args), message);
    }
    let oversized = "a".repeat(5000);
    for args in [
        &["E0302", "--format", oversized.as_str()][..],
        &["E0302", &format!("--format={oversized}")][..],
        &[oversized.as_str()][..],
        &["--help", "--diagnostic-format=json", oversized.as_str()][..],
        &["--bad", oversized.as_str()][..],
    ] {
        assert_error(
            run(args),
            "could not read argument as UTF-8 within the argument size limit",
        );
    }
}

fn collect_code(text: &str, found: &mut BTreeSet<String>) {
    if let Some((code, _)) = text
        .trim_start()
        .strip_prefix('"')
        .and_then(|literal| literal.split_once('"'))
        && code.len() >= 4
        && code.starts_with(['E', 'W'])
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        found.insert(code.to_owned());
    }
}

fn call_argument(input: &str, mut argument: usize) -> Option<&str> {
    if argument == 0 {
        return Some(input);
    }
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        match ch {
            '"' => quoted = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return None,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                argument -= 1;
                if argument == 0 {
                    return Some(&input[index + 1..]);
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_emitted_codes(source: &str, found: &mut BTreeSet<String>) {
    for (marker, argument) in [
        (".code(", 0),
        (".default_code(", 0),
        (".unwrap_or(", 0),
        ("Report::warning(", 4),
        ("warning(", 1),
        ("at_span(", 1),
        ("coded(", 0),
    ] {
        for (index, matched) in source.match_indices(marker) {
            if let Some(literal) = call_argument(&source[index + matched.len()..], argument) {
                collect_code(literal, found);
            }
        }
    }
    for marker in ["code:", "=>"] {
        for (index, matched) in source.match_indices(marker) {
            collect_code(&source[index + matched.len()..], found);
        }
    }
    // The LSP fallback writes its diagnostic code directly into a JSON string.
    for (index, marker) in source.match_indices(r#"\"code\":\""#) {
        let suffix = &source[index + marker.len()..];
        if let Some((code, _)) = suffix.split_once(r#"\""#) {
            collect_code(&format!("\"{code}\""), found);
        }
    }
}

fn scan_sources(path: &Path, extension: &str, found: &mut BTreeSet<String>) {
    for entry in fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan_sources(&path, extension, found);
        } else if path.extension().is_some_and(|ext| ext == extension)
            && !path.ends_with("diagnostics/catalog.rs")
            && !path.ends_with("diagnostic/catalog.zeo")
        {
            let source = fs::read_to_string(path).unwrap();
            collect_emitted_codes(&source, found);
        }
    }
}

#[test]
fn drift_scanner_detects_each_emission_form() {
    for (source, expected) in [
        (r#"report.code("E1111")"#, "E1111"),
        (r#"report.default_code("E1211")"#, "E1211"),
        (r#"Report { code: "E1212" }"#, "E1212"),
        (r#"code: details.code.unwrap_or("E1213")"#, "E1213"),
        (
            r#"Report::warning(path, get_source("a,b"), start, end, "W1111", "warning")"#,
            "W1111",
        ),
        (r#"diagnostic.warning(span, "W1112", "warning")"#, "W1112"),
        (r#"at_span(span, "E1214", message)"#, "E1214"),
        (r#"diagnostic.coded("E1215", message)"#, "E1215"),
        (r#"ProblemKind.Other => "E1216","#, "E1216"),
        (
            r#"append(output, "{\"code\":\"E1217\",\"message\":");"#,
            "E1217",
        ),
    ] {
        let mut found = BTreeSet::new();
        collect_emitted_codes(source, &mut found);
        assert_eq!(found, BTreeSet::from([expected.to_owned()]), "{source}");
    }
}

#[test]
fn emitted_codes_are_documented() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut emitted = BTreeSet::new();
    scan_sources(&root.join("src"), "rs", &mut emitted);
    scan_sources(&root.join("compiler/src"), "zeo", &mut emitted);
    for code in CODES {
        assert!(emitted.contains(code), "scanner missed {code}: {emitted:?}");
    }

    let index = explain_json(&["--list", "--format=json"]);
    let listed: BTreeSet<_> = index["codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["code"].as_str().unwrap().to_owned())
        .collect();
    let missing: Vec<_> = emitted.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "undocumented diagnostic codes: {missing:?}"
    );
}

#[test]
fn rust_explain_handles_closed_stdout() {
    for args in [
        &["explain", "E0302"][..],
        &["explain", "--list", "--format=json"][..],
        &["explain", "--help"][..],
    ] {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .env_remove("ZEO_OUTPUT")
            .args(args)
            .stdout(Stdio::from(writer))
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
    }
}

fn diagnostic_run(workspace: &common::Workspace, args: &[&str], format: Option<&str>) -> Output {
    let mut command = common::zeo_bin();
    command.current_dir(&workspace.0).args(args);
    if let Some(format) = format {
        command.env("ZEO_OUTPUT", format);
    } else {
        command.env_remove("ZEO_OUTPUT");
    }
    command.output().unwrap()
}

fn assert_compact(stderr: &[u8], rows: &[Value]) {
    let text = std::str::from_utf8(stderr).unwrap();
    assert!(!text.contains(" | ") && !text.contains('\x1b'), "{text:?}");
    let expected: Vec<_> = rows
        .iter()
        .map(|row| {
            let prefix = if row["primary"].is_null() {
                String::new()
            } else {
                let primary = &row["primary"];
                format!(
                    "{}:{}:{}: ",
                    primary["path"].as_str().unwrap(),
                    primary["line"],
                    primary["column"]
                )
            };
            format!(
                "{prefix}{}[{}]: {}",
                row["severity"].as_str().unwrap(),
                row["code"].as_str().unwrap(),
                row["message"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(text.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn diagnostic_formats_handle_real_errors_and_lint_warnings() {
    let ws = common::Workspace::new("zeo-diagnostic-formats");
    ws.write_file("syntax.zeo", "fn main() -> i32 { return 0 }\n");
    ws.write_file(
        "ownership.zeo",
        "fn main() -> i32 { const count = 0; count = 1; return count; }\n",
    );
    ws.write_file("style.zeo", "fn main() -> i32 {\n\treturn 0;  \n}\n");
    for (command, source, status, codes) in [
        ("check", "syntax.zeo", 1, &["E0001"][..]),
        ("check", "ownership.zeo", 1, &["E0302"][..]),
        ("lint", "style.zeo", 0, &["W0001", "W0002"][..]),
    ] {
        let json = diagnostic_run(&ws, &[command, source], Some("json"));
        assert_eq!(json.status.code(), Some(status), "{source}: {json:?}");
        let report: Value = serde_json::from_slice(&json.stderr).unwrap();
        let rows = report["diagnostics"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|entry| entry["code"].as_str().unwrap())
                .collect::<Vec<_>>(),
            codes,
            "{source}"
        );
        for (args, env) in [
            (
                &[command, source, "--diagnostic-format=compact"][..],
                Some("bogus"),
            ),
            (&[command, source][..], Some("compact")),
            (&[command, source][..], Some("COMPACT")),
            (
                &[
                    command,
                    "--diagnostic-format=json",
                    source,
                    "--diagnostic-format=compact",
                ][..],
                Some("human"),
            ),
        ] {
            let compact = diagnostic_run(&ws, args, env);
            assert_eq!(compact.status.code(), Some(status), "{source}: {compact:?}");
            assert_compact(&compact.stderr, rows);
        }
        let human = diagnostic_run(&ws, &[command, source], None);
        assert_eq!(human.status.code(), Some(status));
        assert!(String::from_utf8_lossy(&human.stderr).contains(&format!("[{}]", codes[0])));
        assert_ne!(
            human.stderr,
            diagnostic_run(&ws, &[command, source], Some("compact")).stderr
        );
        let override_human = diagnostic_run(
            &ws,
            &[command, source, "--diagnostic-format=human"],
            Some("compact"),
        );
        assert_eq!(override_human.status, human.status);
        assert_eq!(override_human.stderr, human.stderr);
        let agent = common::zeo_bin()
            .current_dir(&ws.0)
            .args([command, source])
            .env_remove("ZEO_OUTPUT")
            .envs(["CLAUDECODE", "CODEX_CI", "OPENCODE", "GEMINI_CLI", "CI"].map(|key| (key, "1")))
            .output()
            .unwrap();
        assert_eq!(agent.status, human.status);
        assert_eq!(agent.stderr, human.stderr);
    }
    let no_span = diagnostic_run(&ws, &["explain", "E9999"], Some("compact"));
    assert_eq!(no_span.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&no_span.stderr).trim_end(),
        "error[E9000]: unknown diagnostic code 'E9999'; run 'zeo explain --list'"
    );
    let multiline = diagnostic_run(
        &ws,
        &["explain", "E9999\r\nline\nescape\x1b[31m"],
        Some("compact"),
    );
    assert_eq!(multiline.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&multiline.stderr).trim_end(),
        "error[E9000]: unknown diagnostic code 'E9999 line escape [31m'; run 'zeo explain --list'"
    );
    assert_error(
        diagnostic_run(&ws, &["check", "syntax.zeo"], Some("bogus")),
        "expected ZEO_OUTPUT to be human, compact, or json",
    );
}

#[test]
fn empty_output_environment_selects_human_diagnostics() {
    let ws = common::Workspace::new("zeo-empty-output-format");
    ws.write_file("input.zeo", "fn main() -> i32 { return 0 }\n");
    let args = ["check", "input.zeo"];
    let human = diagnostic_run(&ws, &args, None);
    let empty = diagnostic_run(&ws, &args, Some(""));
    assert_eq!(empty.status.code(), Some(1));
    assert_eq!(empty.stderr, human.stderr);
}

#[test]
fn verify_forwards_captured_errors_in_compact_mode() {
    let ws = common::Workspace::new("zeo-verify-compact");
    ws.write_file(
        "input.zeo",
        "fn id(x: i32) -> i32 ensures(result == x) { return x; }\nfn main() -> i32 { const count = 0; count = 1; return count; }\n",
    );
    let command = ["verify", "export", "input.zeo", "--contracts", "-o", "out"];
    for (flags, env) in [
        (&[][..], "compact"),
        (&["--diagnostic-format=compact"][..], "json"),
        (&["--diagnostic-format", "compact"][..], "human"),
    ] {
        let args: Vec<_> = command
            .iter()
            .copied()
            .chain(flags.iter().copied())
            .collect();
        let output = diagnostic_run(&ws, &args, Some(env));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let lines: Vec<_> = stderr.lines().collect();
        assert_eq!(lines.len(), 1, "{stderr}");
        assert!(lines[0].contains("input.zeo:2:"), "{stderr}");
        assert!(lines[0].contains(": error[E0302]: "), "{stderr}");
    }
}

#[test]
fn verify_usage_respects_diagnostic_format_and_status() {
    let ws = common::Workspace::new("zeo-verify-usage");
    let compact = diagnostic_run(&ws, &["verify", "export"], Some("compact"));
    assert_eq!(compact.status.code(), Some(2), "{compact:?}");
    let stderr = String::from_utf8(compact.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(stderr.starts_with("error[E9000]: "), "{stderr}");
    let json = diagnostic_run(
        &ws,
        &["verify", "--diagnostic-format", "json", "export"],
        Some("compact"),
    );
    assert_eq!(json.status.code(), Some(2), "{json:?}");
    let report: Value = serde_json::from_slice(&json.stderr).unwrap();
    assert_eq!(report["diagnostics"][0]["code"], "E9000");
    let compact_help = diagnostic_run(
        &ws,
        &["verify", "export", "--help", "--diagnostic-format=compact"],
        None,
    );
    assert_eq!(compact_help.status.code(), Some(2), "{compact_help:?}");
    assert!(compact_help.stdout.is_empty(), "{compact_help:?}");
    assert_eq!(
        String::from_utf8_lossy(&compact_help.stderr)
            .lines()
            .count(),
        1
    );
    let json_help = diagnostic_run(
        &ws,
        &["verify", "--diagnostic-format", "json", "export", "-h"],
        None,
    );
    assert_eq!(json_help.status.code(), Some(2), "{json_help:?}");
    assert!(json_help.stdout.is_empty(), "{json_help:?}");
    let report: Value = serde_json::from_slice(&json_help.stderr).unwrap();
    assert_eq!(report["diagnostics"][0]["code"], "E9000");
}

#[test]
fn rust_format_selection_skips_a_consumed_option_value() {
    let ws = common::Workspace::new("zeo-consumed-option-value");
    ws.write_file("input.zeo", "fn main() -> i32 { return 0 }\n");
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&ws.0)
        .env("ZEO_OUTPUT", "json")
        .args([
            "check",
            "input.zeo",
            "--package-cache",
            "--diagnostic-format=compact",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(json["diagnostics"][0]["code"], "E0001");
}

#[test]
fn verify_missing_option_value_preserves_later_diagnostic_format() {
    let ws = common::Workspace::new("zeo-verify-missing-option-value");
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&ws.0)
        .args(["verify", "export", "--target", "--diagnostic-format=json"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(json["diagnostics"][0]["code"], "E9000");
}

#[test]
fn check_separator_does_not_suppress_later_diagnostic_format() {
    let ws = common::Workspace::new("zeo-check-separator-format");
    ws.write_file("input.zeo", "fn main() -> i32 { return 0 }\n");
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .current_dir(&ws.0)
        .args(["check", "input.zeo", "--", "--diagnostic-format=json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert!(
        json["diagnostics"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "{output:?}"
    );
}
