mod common;

use common::{Workspace, zeo_bin};
use serde_json::Value;
use std::{
    fmt::Write as _,
    fs,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

const SOURCE: &str = "fn bump(x: i8) -> i8 { return x + 1; }\nfn main() -> i32 { return 0; }";
const LAWS: &str = r#"
schema = 1
[[law]]
id = "bump"
source = "input.zeo"
function = "bump"
parameters = [{name = "x", type = "i8"}]
result = "i8"
mode = "total"
requires = "toInt x < 127"
ensures = "toInt result = toInt x + 1"
"#;
const PROOF: &str = include_str!("../verification/lean/tests/law-inputs/law-bump.lean");
const WITNESS: &str = include_str!("../verification/lean/tests/law-inputs/law-bump.witness.lean");
const ROUTE_SOURCE: &str =
    "fn route(x: i8, up: bool) -> i8 { if up { return x + 1; } return x - 1; }";
const ROUTE_LAW: &str = r#"
[[law]]
id = "route"
source = "input.zeo"
function = "route"
parameters = [{name = "x", type = "i8"}, {name = "up", type = "bool"}]
result = "i8"
mode = "total"
requires = "if up then toInt x < 127 else -128 < toInt x"
ensures = "toInt result = (if up then toInt x + 1 else toInt x - 1)"
"#;

fn fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify");
    ws.source(SOURCE);
    ws.write_file("laws.toml", LAWS);
    ws.write_file("proofs/law-bump.lean", PROOF);
    ws.write_file("proofs/law-bump.witness.lean", WITNESS);
    fs::create_dir(ws.join("empty-path")).unwrap();
    ws
}

fn verify(ws: &Workspace, action: &str, input: &str, output: &str) -> Command {
    let mut cmd = zeo_bin();
    cmd.current_dir(&ws.0)
        .env_remove("ZEO_VERIFY_TIMEOUT_MS")
        .args(["verify", action, input, "--laws", "laws.toml", "-o", output]);
    if action == "check" {
        cmd.args(["--proofs", "proofs"]);
    }
    cmd
}

fn run(cmd: &mut Command, expected: i32) -> Output {
    let output = cmd.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{cmd:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn report(ws: &Workspace, directory: &str, state: &str) -> Value {
    let report: Value =
        serde_json::from_slice(&fs::read(ws.join(directory).join("report.json")).unwrap()).unwrap();
    assert_eq!(report["state"], state, "{report:#}");
    if state == "verified" {
        let mut expected = std::collections::BTreeSet::new();
        for field in [
            "theorem_axioms",
            "translation_theorem_axioms",
            "backend_theorem_axioms",
        ] {
            for axioms in report[field]
                .as_object()
                .into_iter()
                .flat_map(serde_json::Map::values)
            {
                for axiom in axioms.as_array().unwrap() {
                    expected.insert(axiom.as_str().unwrap());
                }
            }
        }
        assert_eq!(report["used_axioms"], serde_json::json!(expected));
    }
    report
}

fn failed(ws: &Workspace, directory: &str, output: &Output, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "expected {message:?}: {stderr}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("verified"));
    let report = report(ws, directory, "failed");
    assert!(
        report["failure"].to_string().contains(message),
        "{report:#}"
    );
    assert!(report["used_axioms"].is_null());
}

const NATIVE_CONTRACTS: &str =
    include_str!("../verification/lean/tests/native-contracts/input.zeo");

fn inline_fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("verification/lean/tests/inline-laws")
}

fn inline_verify(ws: &Workspace, action: &str, input: &str, output: &str) -> Command {
    let mut cmd = zeo_bin();
    cmd.current_dir(&ws.0)
        .env_remove("ZEO_VERIFY_TIMEOUT_MS")
        .args(["verify", action, input, "-o", output]);
    if action == "check" {
        cmd.args(["--proofs", "proofs"]);
    }
    cmd
}

#[test]
fn inline_laws_discover_deterministically_and_keep_law_dependencies_out_of_builds() {
    let ws = Workspace::new("zeo-inline-law-package");
    for file in [
        "app/package.toml",
        "app/src/app/main.zeo",
        "app/src/app/second.zeo",
        "spec/package.toml",
        "spec/src/rules/rules.zeo",
    ] {
        ws.write_file(
            file,
            &fs::read_to_string(inline_fixtures().join("package").join(file)).unwrap(),
        );
    }
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .env("PATH", "")
            .args(["lock", "app/package.toml"]),
        0,
    );
    for output in ["first", "second"] {
        run(
            inline_verify(&ws, "export", "app/package.toml", output).env("PATH", ""),
            0,
        );
    }
    let manifest = report(&ws, "first", "exported");
    assert_eq!(
        manifest["inputs"]["laws"],
        report(&ws, "second", "exported")["inputs"]["laws"]
    );
    let laws = manifest["inputs"]["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_ne!(laws[0]["id"], laws[1]["id"]);
    assert!(
        laws.iter()
            .all(|law| law["selector"]["declaration"] == "agreement")
    );
    for artifact in ["Model.lean", "Obligations.lean"] {
        assert_eq!(
            fs::read(ws.join("first").join(artifact)).unwrap(),
            fs::read(ws.join("second").join(artifact)).unwrap()
        );
    }
    assert!(
        manifest["inputs"]["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["selector"]["declaration"] == "proof_helper")
    );

    ws.write_file(
        "spec/src/rules/rules.zeo",
        "pub fn proof_helper(value: u8) -> u8 { return true; }",
    );
    let dependency_failure = run(
        inline_verify(&ws, "export", "app/package.toml", "changed").env("PATH", ""),
        1,
    );
    failed(&ws, "changed", &dependency_failure, "rules.zeo");
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .env("PATH", "")
            .args(["check", "app/package.toml"]),
        0,
    );
    run(
        zeo_bin().current_dir(&ws.0).env("PATH", "").args([
            "emit-c",
            "app/package.toml",
            "-o",
            "ordinary-c",
        ]),
        0,
    );
    let units: Vec<_> = fs::read_dir(ws.join("ordinary-c"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(!units.is_empty());
    assert!(
        units.iter().all(|c| !c.contains("rules.zeo")
            && !c.contains("proof_helper")
            && !c.contains("$law_"))
    );
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["build", "app/package.toml", "-o", "ordinary.exe"]),
        0,
    );
    run(&mut Command::new(ws.join("ordinary.exe")), 0);
}

#[test]
fn inline_laws_format_and_report_source_errors() {
    let ws = Workspace::new("zeo-inline-law-diagnostics");
    ws.source("law law(x:bool)requires(x)ensures(x);\r\nfn main()->i32{return 0;}\r\n");
    let fmt = || {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0).args(["fmt", "input.zeo"]);
        cmd
    };
    run(fmt().arg("--check"), 1);
    run(&mut fmt(), 0);
    let formatted = fs::read_to_string(ws.join("input.zeo")).unwrap();
    assert!(
        formatted.starts_with("law law(x: bool) requires(x) ensures(x);\r\n"),
        "{formatted:?}"
    );
    run(fmt().arg("--check"), 0);
    assert_eq!(fs::read_to_string(ws.join("input.zeo")).unwrap(), formatted);

    for (source, message) in [
        ("law missing(x: bool) requires(x);", "expected 'ensures'"),
        (
            "law again() ensures(true);\nlaw again() ensures(true);",
            "duplicate law 'again'",
        ),
        ("law bad() ensures(123);", "bool"),
        (
            "use helpers; law bad() ensures(helpers.hidden());",
            "hidden",
        ),
    ] {
        ws.source(&format!("{source}\nfn main() -> i32 {{ return 0; }}"));
        ws.write_file(
            "helpers/helper.zeo",
            "private fn hidden() -> bool { return true; }",
        );
        let output = run(
            inline_verify(&ws, "export", "input.zeo", "rejected").env("PATH", ""),
            1,
        );
        failed(&ws, "rejected", &output, message);
        assert!(String::from_utf8_lossy(&output.stderr).contains("input.zeo:"));
    }

    ws.source(&fs::read_to_string(inline_fixtures().join("effect.zeo")).unwrap());
    let output = run(
        inline_verify(&ws, "export", "input.zeo", "effect").env("PATH", ""),
        1,
    );
    failed(&ws, "effect", &output, "static storage is unsupported");
    assert!(String::from_utf8_lossy(&output.stderr).contains("input.zeo:3:"));
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn inline_laws_check_symmetry_identity_and_reject_false_or_vacuous_claims() {
    let ws = Workspace::new("zeo-inline-law-lean");
    let fixtures = inline_fixtures();
    for path in fs::read_dir(fixtures.join("proofs")).unwrap() {
        let path = path.unwrap();
        ws.write_file(
            Path::new("proofs").join(path.file_name()),
            &fs::read_to_string(path.path()).unwrap(),
        );
    }
    for file in [
        "input.zeo",
        "false.zeo",
        "empty.zeo",
        "overflow.zeo",
        "partial_domain.zeo",
    ] {
        let source = fs::read_to_string(fixtures.join(file)).unwrap();
        ws.write_file(file, &source.replace("\r\n", "\n").replace('\n', "\r\n"));
    }
    run(&mut inline_verify(&ws, "check", "input.zeo", "passed"), 0);
    let verified = report(&ws, "passed", "verified");
    assert_eq!(verified["theorem_axioms"].as_object().unwrap().len(), 4);
    for (file, name, message) in [
        ("false.zeo", "false_property", "unresolved law property"),
        ("empty.zeo", "empty_domain", "unresolved input witness"),
        ("overflow.zeo", "both_calls_fail", "unresolved law property"),
        (
            "partial_domain.zeo",
            "partial_domain",
            "unresolved law property",
        ),
    ] {
        let output = run(&mut inline_verify(&ws, "check", file, name), 1);
        failed(&ws, name, &output, message);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("{file}:")) && stderr.contains(name),
            "{stderr}"
        );
        assert_eq!(
            stderr.contains("unresolved input witness"),
            file == "empty.zeo"
        );
        assert_eq!(
            stderr.contains("unresolved law property"),
            file != "empty.zeo"
        );
        if file == "partial_domain.zeo" {
            assert!(stderr.contains("partial_domain.zeo:5:5:"), "{stderr}");
        }
    }
}

const PAIRED_IMPLEMENTATION: &str =
    include_str!("../verification/lean/tests/paired-laws/input.zeo");
const PAIRED_LAW: &str = include_str!("../verification/lean/tests/paired-laws/input_law.zeo");
const PAIRED_PACKAGE: &str = r#"
manifest-version = 1
[package]
name = "paired-laws"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
"#;

fn paired_law_fixture() -> Workspace {
    let ws = Workspace::new("zeo-paired-laws");
    ws.source(
        &PAIRED_IMPLEMENTATION
            .replace("\r\n", "\n")
            .replace('\n', "\r\n"),
    );
    ws.write_file(
        "input_law.zeo",
        &PAIRED_LAW.replace("\r\n", "\n").replace('\n', "\r\n"),
    );
    let proofs =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("verification/lean/tests/paired-laws/proofs");
    for proof in fs::read_dir(proofs).unwrap() {
        let proof = proof.unwrap();
        ws.write_file(
            Path::new("proofs").join(proof.file_name()),
            &fs::read_to_string(proof.path()).unwrap(),
        );
    }
    ws
}

#[test]
fn paired_laws_discover_and_validate_in_the_selected_module() {
    let ws = Workspace::new("zeo-paired-law-package");
    ws.write_file("package.toml", PAIRED_PACKAGE);
    ws.write_file("src/app/input.zeo", PAIRED_IMPLEMENTATION);
    ws.write_file(
        "src/app/other.zeo",
        "private fn enabled() -> bool { return false; }\n\
         private fn hidden() -> bool { return true; }\n\
         fn shared() -> bool { return true; }\n\
         test \"ordinary\" {}",
    );
    ws.write_file(
        "src/helpers/helpers.zeo",
        "pub fn exposed() -> bool { return true; }\n\
         fn internal() -> bool { return true; }",
    );
    // The same simple name is legal in two declaring files.
    let paired =
        "use helpers;\nlaw enabled_inline() ensures(enabled() && shared() && helpers.exposed());";
    ws.write_file("src/app/input_law.zeo", paired);
    let export = || {
        let mut cmd = inline_verify(&ws, "export", "package.toml", "out");
        cmd.env("PATH", "");
        cmd
    };
    run(&mut export(), 0);
    let exported = report(&ws, "out", "exported");
    let laws = exported["inputs"]["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_ne!(laws[0]["id"], laws[1]["id"]);
    for (law, file) in laws.iter().zip(["/input.zeo", "/input_law.zeo"]) {
        assert_eq!(law["selector"]["declaration"], "enabled_inline");
        assert!(law["selector"]["source"].as_str().unwrap().ends_with(file));
    }
    let enabled: Vec<_> = exported["inputs"]["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|func| func["selector"]["declaration"] == "enabled")
        .collect();
    assert_eq!(enabled.len(), 1);
    assert!(
        enabled[0]["selector"]["source"]
            .as_str()
            .unwrap()
            .ends_with("/input.zeo")
    );

    for (text, message) in [
        (
            "law wrong_file() ensures(hidden());",
            "function 'hidden' is not visible",
        ),
        (
            "use helpers; law wrong_module() ensures(helpers.internal());",
            "only public functions",
        ),
        (
            "law repeat() ensures(true);\r\nlaw repeat() ensures(true);",
            "duplicate law 'repeat'",
        ),
        (
            "fn shared() -> bool { return false; }",
            "may contain only laws and imports",
        ),
    ] {
        ws.write_file("src/app/input_law.zeo", text);
        let output = run(&mut export(), 1);
        failed(&ws, "out", &output, message);
        assert!(String::from_utf8_lossy(&output.stderr).contains("input_law.zeo:"));
    }

    ws.write_file("src/app/input_law.zeo", "use nonexistent; invalid syntax");
    let ordinary = |args: &[&str]| {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0).env("PATH", "").args(args);
        cmd
    };
    run(&mut ordinary(&["check", "package.toml"]), 0);
    let listed = run(&mut ordinary(&["test", "--list", "package.toml"]), 0);
    assert!(String::from_utf8_lossy(&listed.stdout).contains("ordinary"));
    run(
        &mut ordinary(&["emit-c", "package.toml", "-o", "ordinary-c"]),
        0,
    );
    let units: Vec<_> = fs::read_dir(ws.join("ordinary-c"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(!units.is_empty());
    assert!(units.iter().all(|c| !c.contains("input_law.zeo")
        && !c.contains("$law_")
        && !c.contains("nonexistent")));

    let native_path = std::env::var_os("PATH").unwrap_or_default();
    let lean_exe = format!("lean{}", std::env::consts::EXE_SUFFIX);
    let native_path = std::env::join_paths(
        std::env::split_paths(&native_path).filter(|dir| !dir.join(&lean_exe).is_file()),
    )
    .unwrap();
    run(
        ordinary(&["build", "package.toml", "-o", "ordinary.exe"]).env("PATH", native_path),
        0,
    );
    run(&mut Command::new(ws.join("ordinary.exe")), 0);

    ws.write_file("src/app/input_law.zeo", paired);
    for (moved, expected) in [
        ("src/app/orphan_law.zeo", "'orphan.zeo'"),
        ("src/app/Input_law.zeo", "'Input.zeo'"),
    ] {
        // Move through a different basename for case-insensitive filesystems.
        let original = ws.join("src/app/input_law.zeo");
        let temporary = ws.join("src/app/swap");
        fs::rename(&original, &temporary).unwrap();
        fs::rename(&temporary, ws.join(moved)).unwrap();
        let output = run(&mut export(), 1);
        failed(&ws, "out", &output, expected);
        assert!(String::from_utf8_lossy(&output.stderr).contains("same directory with exact case"));
        fs::rename(ws.join(moved), &temporary).unwrap();
        fs::rename(&temporary, &original).unwrap();
    }
    fs::rename(ws.join("src/app/input.zeo"), ws.join("src/app/moved.zeo")).unwrap();
    let output = run(&mut export(), 1);
    failed(&ws, "out", &output, "requires 'input.zeo'");
    fs::rename(
        ws.join("src/app/input_law.zeo"),
        ws.join("src/app/moved_law.zeo"),
    )
    .unwrap();
    run(&mut export(), 0);
    let renamed = report(&ws, "out", "exported");
    let renamed = renamed["inputs"]["laws"].as_array().unwrap();
    assert_eq!(renamed.len(), 2);
    for (before, after) in laws.iter().zip(renamed) {
        assert_ne!(before["id"], after["id"]);
        assert!(
            after["selector"]["source"]
                .as_str()
                .unwrap()
                .contains("/moved")
        );
    }
}

#[test]
fn paired_laws_reject_standalone_case_mismatches() {
    let ws = paired_law_fixture();
    if ws.join("Input.zeo").is_file() {
        let output = run(
            inline_verify(&ws, "export", "Input.zeo", "out").env("PATH", ""),
            1,
        );
        failed(&ws, "out", &output, "use the exact on-disk filename");
    }
    run(
        inline_verify(&ws, "export", "input.zeo", "out").env("PATH", ""),
        0,
    );
    assert_eq!(
        report(&ws, "out", "exported")["inputs"]["laws"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    fs::rename(ws.join("input_law.zeo"), ws.join("temporary")).unwrap();
    fs::rename(ws.join("temporary"), ws.join("Input_law.zeo")).unwrap();
    let output = run(
        inline_verify(&ws, "export", "input.zeo", "out").env("PATH", ""),
        1,
    );
    failed(&ws, "out", &output, "same directory with exact case");
    assert!(String::from_utf8_lossy(&output.stderr).contains("Input_law.zeo"));
}

#[test]
fn paired_laws_reject_production_inputs_under_alternate_spellings() {
    let ws = Workspace::new("zeo-paired-law-input-alias");
    ws.write_file("demo.zeo", "fn main() -> i32 { return 0; }");
    ws.write_file("demo_law.zeo", "fn main() -> i32 { return 37; }");
    let cli = |args: &[&str]| {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0).args(args);
        cmd
    };
    for input in ["demo_law.zeo", "demo_LAW.zeo", "DEMO_LAW.ZEO"] {
        if !ws.join(input).is_file() {
            continue;
        }
        for args in [
            &["check", input][..],
            &["emit-c", input, "-o", "side.c"],
            &["build", input, "-o", "side.exe"],
        ] {
            let output = run(&mut cli(args), 1);
            assert!(String::from_utf8_lossy(&output.stderr).contains("paired law file"));
        }
        assert!(!ws.join("side.c").exists());
        assert!(!ws.join("side.exe").exists());
    }
    if ws.join("Demo.zeo").is_file() {
        run(&mut cli(&["check", "Demo.zeo"]), 0);

        // A cached ordinary file can become a paired law through a case-only rename.
        ws.write_file("cached_LAW.zeo", "fn main() -> i32 { return 0; }");
        run(
            &mut cli(&["build", "cached_LAW.zeo", "-o", "cached.exe"]),
            0,
        );
        fs::rename(ws.join("cached_LAW.zeo"), ws.join("temporary")).unwrap();
        fs::rename(ws.join("temporary"), ws.join("cached_law.zeo")).unwrap();
        let output = run(&mut cli(&["build", "cached_LAW.zeo", "-o", "side.exe"]), 1);
        assert!(String::from_utf8_lossy(&output.stderr).contains("paired law file"));
        assert!(!ws.join("side.exe").exists());
    }
}

#[test]
fn paired_laws_distinguish_module_names_by_resolved_directory() {
    let ws = Workspace::new("zeo-paired-law-module-alias");
    ws.write_file("package.toml", PAIRED_PACKAGE);
    ws.write_file(
        "src/app/main.zeo",
        "use Lib; use lib; fn main() -> i32 { return 0; }",
    );
    ws.write_file(
        "src/lib/library.zeo",
        "private fn enabled() -> bool { return true; }",
    );
    ws.write_file(
        "src/lib/library_law.zeo",
        "law enabled() ensures(enabled());",
    );
    let mut export = inline_verify(&ws, "export", "package.toml", "out");
    export.env("PATH", "");
    if ws.join("src/Lib").is_dir() {
        let output = run(&mut export, 1);
        failed(&ws, "out", &output, "resolve to the same directory");
    } else {
        ws.write_file(
            "src/Lib/library.zeo",
            "private fn enabled() -> bool { return true; }",
        );
        ws.write_file(
            "src/Lib/library_law.zeo",
            "law enabled() ensures(enabled());",
        );
        run(&mut export, 0);
        let result = report(&ws, "out", "exported");
        let laws = result["inputs"]["laws"].as_array().unwrap();
        assert_eq!(laws.len(), 2);
        assert_ne!(laws[0]["id"], laws[1]["id"]);
    }
}

#[test]
fn paired_laws_are_not_unit_test_implementations() {
    let ws = Workspace::new("zeo-paired-law-test-pair");
    ws.write_file("package.toml", PAIRED_PACKAGE);
    ws.write_file("src/app/input.zeo", PAIRED_IMPLEMENTATION);
    ws.write_file("src/app/input_law_test.zeo", "test \"invalid pair\" {}");
    for with_law in [false, true] {
        if with_law {
            ws.write_file("src/app/input_law.zeo", PAIRED_LAW);
        }
        for args in [
            &["test", "package.toml", "--list"][..],
            &["test", "package.toml"],
        ] {
            let output = run(zeo_bin().current_dir(&ws.0).args(args), 1);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("unit-test sidecar needs paired implementation file"),
                "{stderr}"
            );
            assert!(stderr.contains("input_law.zeo"), "{stderr}");
        }
    }
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn paired_laws_check_with_inline_laws_and_reject_a_false_paired_property() {
    let ws = paired_law_fixture();
    run(&mut inline_verify(&ws, "check", "input.zeo", "out"), 0);
    let verified = report(&ws, "out", "verified");
    assert_eq!(verified["inputs"]["laws"].as_array().unwrap().len(), 2);
    assert_eq!(verified["theorem_axioms"].as_object().unwrap().len(), 4);

    ws.write_file(
        "input_law.zeo",
        "law enabled_paired() ensures(!enabled());\r\n",
    );
    let output = run(&mut inline_verify(&ws, "check", "input.zeo", "out"), 1);
    failed(&ws, "out", &output, "unresolved law property");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("input_law.zeo:") && error.contains("enabled_paired"));
    if ws.join("Input.zeo").is_file() {
        let output = run(&mut inline_verify(&ws, "check", "Input.zeo", "out"), 1);
        failed(&ws, "out", &output, "use the exact on-disk filename");
    }
}

const LAW_TARGET_PACKAGE: &str =
    include_str!("../verification/lean/tests/package-laws/package.toml");
const ROUND_TRIP: &str = "src/laws/serialization/roundtrip.zeo";

fn package_law_fixture() -> Workspace {
    let ws = Workspace::new("zeo-package-laws");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("verification/lean/tests/package-laws");
    for path in [
        "package.toml",
        "src/app/main.zeo",
        "src/app/main_law.zeo",
        "src/encode/encode.zeo",
        "src/decode/decode.zeo",
        "src/arithmetic/arithmetic.zeo",
        "src/laws/arithmetic/increment.zeo",
        ROUND_TRIP,
    ] {
        let text = fs::read_to_string(fixture.join(path)).unwrap();
        ws.write_file(path, &text.replace("\r\n", "\n").replace('\n', "\r\n"));
    }
    let proofs = fixture.join("proofs");
    for proof in fs::read_dir(proofs).unwrap() {
        let proof = proof.unwrap();
        ws.write_file(
            Path::new("proofs").join(proof.file_name()),
            &fs::read_to_string(proof.path()).unwrap(),
        );
    }
    ws
}

fn assert_package_laws(result: &Value, expected: &[&str]) {
    let laws = result["inputs"]["laws"].as_array().unwrap();
    let names: Vec<_> = laws
        .iter()
        .map(|law| law["selector"]["declaration"].as_str().unwrap())
        .collect();
    assert_eq!(names, expected);
}

#[test]
fn package_law_targets_select_and_discover_each_layout_once() {
    let ws = package_law_fixture();
    run(
        inline_verify(&ws, "export", "package.toml", "suite").env("PATH", ""),
        0,
    );
    let suite = report(&ws, "suite", "exported");
    assert_package_laws(
        &suite,
        &[
            "inline_true",
            "paired_false",
            "twice_from_zero",
            "flag_round_trip",
        ],
    );
    for (target, expected) in [
        ("serialization", &["flag_round_trip"][..]),
        ("arithmetic", &["twice_from_zero"][..]),
        ("app", &["inline_true", "paired_false"][..]),
    ] {
        run(
            inline_verify(&ws, "export", "package.toml", target)
                .env("PATH", "")
                .args(["--target", target]),
            0,
        );
        let selected = report(&ws, target, "exported");
        assert_package_laws(&selected, expected);
        for law in selected["inputs"]["laws"].as_array().unwrap() {
            assert!(suite["inputs"]["laws"].as_array().unwrap().contains(law));
        }
    }

    let (package, targets) = LAW_TARGET_PACKAGE.split_once("[targets.app]").unwrap();
    let (_, laws) = targets.split_once("[law-targets.serialization]").unwrap();
    ws.write_file(
        "package.toml",
        &format!("{package}[law-targets.serialization]{laws}"),
    );
    run(
        inline_verify(&ws, "export", "package.toml", "laws-only").env("PATH", ""),
        0,
    );
    assert_package_laws(
        &report(&ws, "laws-only", "exported"),
        &["twice_from_zero", "flag_round_trip"],
    );
}

#[test]
fn package_law_targets_require_explicit_imports_and_public_declarations() {
    let ws = package_law_fixture();
    for (text, message) in [
        (
            "use encode;\r\nlaw hidden() ensures(encode.encode_flag(false) == 0);",
            "only public functions",
        ),
        ("law missing() ensures(decode.flag(1));", "decode"),
        (
            "use laws.arithmetic;\r\nlaw sibling() ensures(true);",
            "verification-only law target",
        ),
        (
            "pub fn helper() -> bool { return true; }\r\nlaw helper_law() ensures(helper());",
            "may contain only laws and imports",
        ),
    ] {
        ws.write_file(ROUND_TRIP, text);
        let output = run(
            inline_verify(&ws, "export", "package.toml", "out")
                .args(["--target", "serialization"])
                .env("PATH", ""),
            1,
        );
        failed(&ws, "out", &output, message);
        assert!(String::from_utf8_lossy(&output.stderr).contains("roundtrip.zeo:"));
    }
    for mode in ["--contracts", "--laws"] {
        let mut command = inline_verify(&ws, "export", "package.toml", "out");
        command.args(["--target", "serialization", mode]);
        if mode == "--laws" {
            command.arg("external.toml");
        }
        let output = run(&mut command, 1);
        failed(
            &ws,
            "out",
            &output,
            "law targets require source-law verification",
        );
    }
}

#[test]
fn package_law_targets_reject_overlaps_and_duplicate_files() {
    let ws = package_law_fixture();
    for module in [
        "laws.serialization",
        "laws",
        "laws.serialization.nested",
        "app",
    ] {
        ws.write_file(
            "package.toml",
            &LAW_TARGET_PACKAGE.replace("\"laws.arithmetic\"", &format!("\"{module}\"")),
        );
        let output = run(&mut inline_verify(&ws, "export", "package.toml", "out"), 1);
        failed(&ws, "out", &output, "overlaps target");
    }
    if cfg!(windows) {
        ws.write_file(
            "package.toml",
            &LAW_TARGET_PACKAGE.replace("\"laws.arithmetic\"", "\"Laws.Serialization\""),
        );
        let output = run(&mut inline_verify(&ws, "export", "package.toml", "out"), 1);
        failed(&ws, "out", &output, "overlaps target");
    }
    ws.write_file("package.toml", LAW_TARGET_PACKAGE);
    fs::hard_link(
        ws.join(ROUND_TRIP),
        ws.join("src/laws/arithmetic/alias.zeo"),
    )
    .unwrap();
    let output = run(&mut inline_verify(&ws, "export", "package.toml", "out"), 1);
    failed(&ws, "out", &output, "duplicate source discovery");
}

#[test]
fn package_law_targets_reject_inline_and_paired_file_aliases_in_build_target_selection() {
    for alias in ["second.zeo", "first_law.zeo"] {
        let ws = package_law_fixture();
        ws.write_file("src/app/first.zeo", "law duplicate() ensures(true);\r\n");
        fs::hard_link(ws.join("src/app/first.zeo"), ws.join("src/app").join(alias)).unwrap();

        for target in [None, Some("app")] {
            let mut command = inline_verify(&ws, "export", "package.toml", "out");
            command.env("PATH", "");
            if let Some(target) = target {
                command.args(["--target", target]);
            }
            let output = run(&mut command, 1);
            failed(&ws, "out", &output, "duplicate source discovery");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("first.zeo") && stderr.contains(alias));
        }

        run(
            inline_verify(&ws, "export", "package.toml", "isolated")
                .env("PATH", "")
                .args(["--target", "serialization"]),
            0,
        );
        assert_package_laws(&report(&ws, "isolated", "exported"), &["flag_round_trip"]);
        run(
            zeo_bin().current_dir(&ws.0).env("PATH", "").args([
                "emit-c",
                "package.toml",
                "-o",
                "ordinary-c",
                "--target",
                "app",
            ]),
            0,
        );
    }
}

#[test]
fn source_laws_reject_file_aliases_without_package_law_targets() {
    let ws = Workspace::new("zeo-source-law-aliases");
    ws.write_file("package.toml", PAIRED_PACKAGE);
    ws.write_file("src/app/main.zeo", "fn main() -> i32 { return 0; }\r\n");
    ws.write_file("src/app/first.zeo", "law duplicate() ensures(true);\r\n");
    fs::hard_link(
        ws.join("src/app/first.zeo"),
        ws.join("src/app/first_law.zeo"),
    )
    .unwrap();

    for input in ["package.toml", "src/app"] {
        let output = run(
            inline_verify(&ws, "export", input, "out").env("PATH", ""),
            1,
        );
        failed(&ws, "out", &output, "duplicate source discovery");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("first.zeo") && stderr.contains("first_law.zeo"));
    }
}

#[test]
#[cfg(any(unix, windows))]
fn package_law_targets_recheck_directory_aliases_on_a_warm_build() {
    let ws = package_law_fixture();
    ws.write_file(
        "src/app/main.zeo",
        "use arithmetic;\r\nfn main() -> i32 { _ = arithmetic.increment(0); return 0; }\r\n",
    );
    let emit = |output: &str| {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0)
            .env("PATH", "")
            .args(["emit-c", "package.toml", "-o", output]);
        cmd
    };
    run(&mut emit("cold-c"), 0);

    let laws = ws.join("src").join("laws");
    let law_root = laws.join("serialization");
    fs::rename(&law_root, laws.join("original")).unwrap();
    let arithmetic = ws.join("src").join("arithmetic");
    #[cfg(unix)]
    std::os::unix::fs::symlink(arithmetic, &law_root).unwrap();
    #[cfg(windows)]
    run(
        Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([&law_root, &arithmetic]),
        0,
    );

    let output = run(&mut emit("warm-c"), 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("verification-only law target"));
}

#[test]
fn package_law_targets_stay_out_of_ordinary_build_and_test_without_lean() {
    let ws = package_law_fixture();
    // Both discovery and checking would fail if ordinary commands opened this source.
    ws.write_file(
        ROUND_TRIP,
        "use missing_proof_dependency;\r\ninvalid syntax",
    );
    let lean_exe = format!("lean{}", std::env::consts::EXE_SUFFIX);
    let native_path = std::env::join_paths(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|dir| !dir.join(&lean_exe).is_file()),
    )
    .unwrap();
    let ordinary = |args: &[&str]| {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0).env("PATH", &native_path).args(args);
        cmd
    };
    run(&mut ordinary(&["check", "package.toml"]), 0);
    run(
        &mut ordinary(&["build", "package.toml", "-o", "ordinary.exe"]),
        0,
    );
    run(&mut Command::new(ws.join("ordinary.exe")), 0);
    let tested = run(&mut ordinary(&["test", "package.toml"]), 0);
    assert!(String::from_utf8_lossy(&tested.stdout).contains("1 passed"));
    run(
        &mut ordinary(&["emit-c", "package.toml", "-o", "ordinary-c"]),
        0,
    );
    let units: Vec<_> = fs::read_dir(ws.join("ordinary-c"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(!units.is_empty());
    for unit in units {
        for proof_only in [
            "roundtrip.zeo",
            "main_law.zeo",
            "increment",
            "flag_round_trip",
            "$law_",
        ] {
            assert!(!unit.contains(proof_only), "{proof_only}");
        }
    }
    ws.write_file(
        "src/app/main.zeo",
        "use laws.serialization;\r\nfn main() -> i32 { return 0; }",
    );
    let output = run(&mut ordinary(&["check", "package.toml"]), 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("verification-only law target"));
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn package_law_targets_check_the_suite_and_reject_a_broken_round_trip() {
    let ws = package_law_fixture();
    run(&mut inline_verify(&ws, "check", "package.toml", "out"), 0);
    let result = report(&ws, "out", "verified");
    assert_package_laws(
        &result,
        &[
            "inline_true",
            "paired_false",
            "twice_from_zero",
            "flag_round_trip",
        ],
    );
    assert_eq!(result["theorem_axioms"].as_object().unwrap().len(), 8);
    run(
        inline_verify(&ws, "check", "package.toml", "selected").args(["--target", "serialization"]),
        0,
    );
    let result = report(&ws, "selected", "verified");
    assert_package_laws(&result, &["flag_round_trip"]);
    assert_eq!(result["theorem_axioms"].as_object().unwrap().len(), 2);

    ws.write_file(
        "src/decode/decode.zeo",
        "pub fn flag(byte: u8) -> bool { return byte != 1; }\r\n",
    );
    let output = run(
        inline_verify(&ws, "check", "package.toml", "selected").args(["--target", "serialization"]),
        1,
    );
    failed(&ws, "selected", &output, "unresolved law property");
    assert!(String::from_utf8_lossy(&output.stderr).contains("roundtrip.zeo:"));
}

fn native_contracts(ws: &Workspace, action: &str, output: &str) -> Command {
    let mut cmd = zeo_bin();
    cmd.current_dir(&ws.0)
        .env_remove("ZEO_VERIFY_TIMEOUT_MS")
        .args(["verify", action, "input.zeo", "--contracts", "-o", output]);
    if action == "check" {
        cmd.args(["--proofs", "proofs"]);
    }
    cmd
}

#[test]
fn native_contracts_export_with_source_locations_and_without_lean() {
    let ws = Workspace::new("zeo-native-contract-export");
    ws.source(NATIVE_CONTRACTS);
    run(native_contracts(&ws, "export", "out").env("PATH", ""), 0);
    let export = report(&ws, "out", "exported");
    assert_eq!(export["inputs"]["contract_mode"], "conditional");
    assert_eq!(export["inputs"]["laws"], serde_json::json!([]));
    assert!(export["used_axioms"].is_null());
    let entries = export["inputs"]["contracts"].as_array().unwrap();
    assert_eq!(entries.len(), 7);
    let call = entries
        .iter()
        .find(|entry| entry["kind"] == "caller_precondition")
        .unwrap();
    assert_eq!(call["selector"]["declaration"], "guarded");
    assert_eq!(call["callee"]["declaration"], "positive");
    assert_eq!(
        call["span"]["byte_start"],
        NATIVE_CONTRACTS.find("positive(value);").unwrap()
    );
    let obligations = fs::read_to_string(ws.join("out/Obligations.lean")).unwrap();
    assert!(obligations.contains("≠ .unmet"));
    assert!(obligations.contains("| .failed _ => True"));

    run(
        native_contracts(&ws, "export", "total")
            .args(["--total"])
            .env("PATH", ""),
        0,
    );
    let export = report(&ws, "total", "exported");
    assert_eq!(export["inputs"]["contract_mode"], "total");
    assert_eq!(export["inputs"]["contracts"].as_array().unwrap().len(), 6);
    let obligations = fs::read_to_string(ws.join("total/Obligations.lean")).unwrap();
    assert!(obligations.contains("| .failed _ => False"));
}

#[test]
fn native_contracts_format_and_typecheck_without_lean() {
    let ws = Workspace::new("zeo-native-contract-check");
    let check = || {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0)
            .env("PATH", "")
            .args(["check", "input.zeo"]);
        cmd
    };
    let fmt = || {
        let mut cmd = zeo_bin();
        cmd.current_dir(&ws.0)
            .env("PATH", "")
            .args(["fmt", "input.zeo"]);
        cmd
    };
    ws.source("fn main() ->i32 ensures (result == 0){return 0;}\n");
    run(fmt().arg("--check"), 1);
    run(&mut fmt(), 0);
    let formatted = fs::read(ws.join("input.zeo")).unwrap();
    run(fmt().arg("--check"), 0);
    assert_eq!(fs::read(ws.join("input.zeo")).unwrap(), formatted);
    run(&mut check(), 0);
    for (source, diagnostic) in [
        (
            "fn main() -> i32 requires(result == 0) { return 0; }",
            "'result' is only available in ensures clauses",
        ),
        (
            "fn f() -> void ensures(result == 0) {}",
            "'result' requires a non-void return type",
        ),
        (
            "fn f(x: i32) -> i32 requires(x + 1) { return x; }",
            "contract predicate must be boolean",
        ),
        (
            "fn f(x: i32) -> i32 ensures(result == local) { const local = x; return local; }",
            "contract references must name a parameter or the successful result",
        ),
        (
            "fn f(x: i32) -> i32 requires(x == true) { return x; }",
            "unsupported operator or operand types",
        ),
        (
            "fn f(x: i32) -> i32 requires(x > 0) requires(x < 10) { return x; }",
            "duplicate 'requires' clause",
        ),
    ] {
        if source.starts_with("fn main") {
            ws.source(source);
        } else {
            ws.source(&format!("{source}\nfn main() -> i32 {{ return 0; }}"));
        }
        let output = run(&mut check(), 1);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(diagnostic),
            "expected {diagnostic:?} for {source:?}: {stderr}"
        );
    }
    ws.source("fn requires(ensures: i32) -> i32 { return ensures; } fn main() -> i32 { return requires(0); }");
    run(&mut check(), 0);
}

#[test]
fn missing_native_proofs_point_to_their_source_clauses_and_calls() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("verification/lean/tests/native-contracts/proofs");
    for (suffix, empty, line, column) in [
        ("call0.lean", false, 25, 16),
        ("706f736974697665_requires.lean", true, 19, 32),
    ] {
        let ws = Workspace::new("zeo-missing-native-proof");
        ws.source(NATIVE_CONTRACTS);
        for proof in fs::read_dir(&fixtures).unwrap() {
            let proof = proof.unwrap();
            let filename = proof.file_name();
            if !filename.to_string_lossy().ends_with(suffix) {
                ws.write_file(
                    Path::new("proofs").join(filename),
                    &fs::read_to_string(proof.path()).unwrap(),
                );
            } else if empty {
                ws.write_file(Path::new("proofs").join(filename), "");
            }
        }
        let output = run(native_contracts(&ws, "check", "out").env("PATH", ""), 1);
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains(&format!("input.zeo:{line}:{column}:"))
        );
        let checked = report(&ws, "out", "failed");
        let primary = &checked["failure"]["diagnostics"][0]["primary"];
        assert_eq!(primary["path"], "input.zeo");
        assert_eq!(primary["line"], line);
        assert_eq!(primary["column"], column);
        assert!(checked["used_axioms"].is_null());
    }
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn native_contract_observer_preserves_a_checked_failure_in_a_call_argument() {
    let ws = Workspace::new("zeo-native-contract-trap");
    ws.source(
        r"
fn positive(value: i32) -> i32 requires(value > 0) { return value; }
fn trapped(value: i32) -> i32 {
    const values: [i32; 2] = [positive(value / 0), 0];
    return values[1];
}
fn main() -> i32 { return 0; }
",
    );
    ws.write_file(
        "proofs/contract-696e7075742e7a656f_706f736974697665_requires.lean",
        include_str!("../verification/lean/tests/native-contracts/proofs/contract-696e7075742e7a656f_706f736974697665_requires.lean"),
    );
    ws.write_file(
        "proofs/contract-696e7075742e7a656f_74726170706564_call0.lean",
        r"
by
  intro value _
  have zero : toInt (Word.ofInt (IntType.i 32) 0) = 0 := by decide
  have traps : ZeoGenerated.fn_696e7075742e7a656f_74726170706564_.contractCall0 value =
      .failed .divisionByZero := by
    simp [zeo_model, Word.binary, zero]
  rw [traps]
  exact fun impossible => nomatch impossible
",
    );
    run(&mut native_contracts(&ws, "check", "out"), 0);
    assert_eq!(
        report(&ws, "out", "verified")["theorem_axioms"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn legacy_laws_can_match_every_checked_failure_explicitly() {
    let ws = fixture();
    ws.source("fn main() -> i32 { return 0; }");
    ws.write_file(
        "laws.toml",
        r#"
schema = 1
[[law]]
id = "categorized"
source = "input.zeo"
function = "main"
parameters = []
result = "i32"
mode = "total"
requires = "True"
ensures = '''
match ZeoGenerated.fn_696e7075742e7a656f_6d61696e_ with
| .ok value => value = result
| .failed .integerOverflow | .failed .divisionByZero
| .failed .invalidShiftCount | .failed .numericConversionFailed => False
| .failed .arrayIndexOutOfBounds | .failed .sliceIndexOutOfBounds
| .failed .subsliceOutOfBounds => False'''
"#,
    );
    ws.write_file(
        "proofs/law-categorized.lean",
        "by rintro ⟨⟩ _; exact ⟨_, rfl, rfl⟩",
    );
    ws.write_file("proofs/law-categorized.witness.lean", "True.intro");
    run(&mut verify(&ws, "check", "input.zeo", "out"), 0);
    assert_eq!(
        report(&ws, "out", "verified")["theorem_axioms"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn native_contract_rejects_sorry_at_the_guarded_call() {
    rejects_caller_placeholder("by sorry");
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn native_contract_rejects_padded_sorry_at_the_guarded_call() {
    rejects_caller_placeholder(
        "by\n  -- an incomplete proof for a caller precondition is not a valid proof of this proposition\n  sorry",
    );
}

fn rejects_caller_placeholder(term: &str) {
    let ws = Workspace::new("zeo-native-contract-placeholder");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("verification/lean/tests/native-contracts/proofs");
    for proof in fs::read_dir(fixtures).unwrap() {
        let proof = proof.unwrap();
        let filename = proof.file_name();
        let text = if filename.to_string_lossy().ends_with("_call0.lean") {
            term.to_owned()
        } else {
            fs::read_to_string(proof.path()).unwrap()
        };
        ws.write_file(Path::new("proofs").join(filename), &text);
    }
    ws.source(NATIVE_CONTRACTS);
    let output = run(&mut native_contracts(&ws, "check", "out"), 1);
    failed(
        &ws,
        "out",
        &output,
        "verification terms cannot use sorry, admit or sorryAx",
    );
    let checked = report(&ws, "out", "failed");
    let localized: Vec<_> = checked["failure"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|diagnostic| !diagnostic["primary"].is_null())
        .collect();
    let [caller] = localized.as_slice() else {
        panic!("expected one source diagnostic: {checked:#}");
    };
    assert_eq!(
        caller["message"],
        "unresolved caller precondition for 'guarded' calling 'input.zeo#positive'"
    );
    assert_eq!(caller["primary"]["path"], "input.zeo");
    assert_eq!(caller["primary"]["line"], 25);
    assert_eq!(caller["primary"]["column"], 16);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn native_contracts_check_real_proofs_and_reject_unresolved_obligations() {
    let ws = Workspace::new("zeo-native-contract-lean");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("verification/lean/tests/native-contracts/proofs");
    for proof in fs::read_dir(fixtures).unwrap() {
        let proof = proof.unwrap();
        ws.write_file(
            Path::new("proofs").join(proof.file_name()),
            &fs::read_to_string(proof.path()).unwrap(),
        );
    }
    ws.source(NATIVE_CONTRACTS);
    run(&mut native_contracts(&ws, "check", "conditional"), 0);
    let checked = report(&ws, "conditional", "verified");
    assert_eq!(checked["theorem_axioms"].as_object().unwrap().len(), 7);
    assert!(
        checked["translation_theorem_axioms"]
            .as_object()
            .unwrap()
            .is_empty()
    );

    let output = run(
        native_contracts(&ws, "check", "total-fails").arg("--total"),
        1,
    );
    failed(
        &ws,
        "total-fails",
        &output,
        "unresolved successful execution satisfying ensures for 'bump'",
    );

    let total = NATIVE_CONTRACTS.replace("\r\n", "\n").replace(
        "fn bump(value: i32) -> i32 ensures(result == value + 1) {\n    return value + 1;\n}\n",
        "",
    );
    assert!(!total.contains("fn bump("));
    ws.source(&total);
    run(native_contracts(&ws, "check", "total").arg("--total"), 0);
    let checked = report(&ws, "total", "verified");
    assert_eq!(checked["inputs"]["contract_mode"], "total");
    assert_eq!(checked["theorem_axioms"].as_object().unwrap().len(), 5);

    for (old, new, diagnostic) in [
        (
            "return value + 1;",
            "return value + 2;",
            "unresolved ensures on successful returns for 'bump'",
        ),
        (
            "requires(value > 0)",
            "requires(value > 2_147_483_647)",
            "unresolved requires must admit an input for 'positive'",
        ),
        (
            "if value > 0 {",
            "if value >= 0 {",
            "unresolved caller precondition for 'guarded' calling 'input.zeo#positive'",
        ),
    ] {
        ws.source(&NATIVE_CONTRACTS.replace(old, new));
        let output = run(&mut native_contracts(&ws, "check", "negative"), 1);
        failed(&ws, "negative", &output, diagnostic);
        if old.starts_with("if ") {
            let checked = report(&ws, "negative", "failed");
            let names: Vec<_> = checked["failure"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| !item["primary"].is_null())
                .map(|item| item["message"].as_str().unwrap())
                .collect();
            assert_eq!(names, [diagnostic]);
        }
    }
}

#[test]
fn exports_checked_inputs_without_lean_and_distinguishes_failures() {
    let ws = fixture();
    let export = run(
        verify(&ws, "export", "input.zeo", "out").env("PATH", ws.join("empty-path")),
        0,
    );
    assert!(String::from_utf8_lossy(&export.stdout).contains("exported (unchecked)"));
    let data = report(&ws, "out", "exported");
    assert!(data["lean"].is_null());
    assert_eq!(data["inputs"]["state"], "exported");
    assert_eq!(data["inputs"]["roots"][0]["source"], "input.zeo");
    assert_eq!(data["inputs"]["laws"][0]["id"], "bump");
    assert_eq!(data["inputs"]["laws"][0]["mode"], "total");
    assert_eq!(data["inputs"]["effective_profile"]["name"], "iteration");
    assert_eq!(data["inputs"]["effective_profile"]["optimized"], true);
    assert_eq!(
        data["inputs"]["configuration"]["settings"]["pointer_bits"],
        usize::BITS
    );
    assert_eq!(
        data["inputs"]["zeo_executable_sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        data["dependencies"]["embedded_modules"]
            .as_object()
            .unwrap()
            .len(),
        11
    );
    for path in ["Model.lean", "Obligations.lean", "manifest.json"] {
        assert!(ws.join("out").join(path).is_file());
    }
    assert!(!ws.join("out/Proofs.lean").exists());
    assert!(!ws.join("out/.zeo-verify").exists());
    let result = run(
        verify(&ws, "check", "input.zeo", "out").env("PATH", ws.join("empty-path")),
        1,
    );
    failed(&ws, "out", &result, "Lean 4.24.0 is missing");

    let result = run(
        verify(&ws, "export", "input.zeo", "unused").args(["--runtime-checks", "maybe"]),
        2,
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("--runtime-checks expects on or off"));
    assert!(!ws.join("unused").exists());
    run(zeo_bin().args(["verify", "--help"]), 0);
}

const TRANSLATION_SOURCE: &str = include_str!("../verification/lean/tests/checked-ir.zeo");

#[test]
fn validates_current_emitted_c_and_rejects_stale_c_without_lean() {
    let ws = fixture();
    run(
        zeo_bin().current_dir(&ws.0).args([
            "emit-c",
            "input.zeo",
            "-o",
            "input.c",
            "--profile",
            "iteration",
        ]),
        0,
    );
    let export = || {
        let mut cmd = verify(&ws, "export", "input.zeo", "out");
        cmd.env("PATH", ws.join("empty-path"))
            .args(["--validate-c", "--c-input", "input.c"]);
        cmd
    };
    run(&mut export(), 0);
    let data = report(&ws, "out", "exported");
    assert!(data["lean"].is_null());
    assert!(data["theorem_axioms"].is_null());
    assert!(data["translation_theorem_axioms"].is_null());
    let evidence = &data["inputs"]["c_translation_validation"];
    assert_eq!(evidence["covered"][0]["function"]["declaration"], "bump");
    assert_eq!(evidence["covered"][0]["inputs_checked"], 256);
    assert_eq!(data["inputs"]["configuration"]["runtime_checks"], true);
    assert_eq!(data["inputs"]["effective_profile"]["name"], "iteration");
    let current = fs::read_to_string(ws.join("input.c")).unwrap();
    assert_eq!(
        fs::read(ws.join("out/Emitted.c")).unwrap(),
        current.as_bytes()
    );
    assert_eq!(
        evidence["c_sha256"],
        zeo_build::fingerprint::file(&ws.join("out/Emitted.c")).unwrap()
    );
    assert_eq!(
        data["manifest_sha256"],
        zeo_build::fingerprint::file(&ws.join("out/manifest.json")).unwrap()
    );

    ws.write_file(
        "input.c",
        &current.replacen("zeo_calculate(0,", "zeo_calculate(1,", 1),
    );
    let changed = run(&mut export(), 1);
    failed(&ws, "out", &changed, "outcome mismatch");
    ws.write_file("input.c", &current);
    ws.source(&SOURCE.replace("return 0", "return 1"));
    let stale = run(&mut export(), 1);
    failed(&ws, "out", &stale, "stale C validation artifact");
    let unchecked = run(export().args(["--runtime-checks", "off"]), 1);
    failed(&ws, "out", &unchecked, "runtime checks to be enabled");
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn reports_c_translation_separately_from_both_lean_audits() {
    let ws = fixture();
    run(
        verify(&ws, "check", "input.zeo", "out").arg("--validate-c"),
        0,
    );
    let data = report(&ws, "out", "verified");
    assert_eq!(data["theorem_axioms"].as_object().unwrap().len(), 2);
    assert_eq!(
        data["translation_theorem_axioms"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        data["inputs"]["c_translation_validation"]["covered"][0]["inputs_checked"],
        256
    );
}

const BACKEND_SOURCE: &str = include_str!("../verification/lean/tests/backend/input.zeo");

fn backend_fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify-backend");
    ws.source(BACKEND_SOURCE);
    ws.write_file(
        "laws.toml",
        include_str!("../verification/lean/tests/backend/laws.toml"),
    );
    ws.write_file(
        "proofs/law-mix.lean",
        include_str!("../verification/lean/tests/backend/proofs/law-mix.lean"),
    );
    ws.write_file(
        "proofs/law-mix.witness.lean",
        include_str!("../verification/lean/tests/backend/proofs/law-mix.witness.lean"),
    );
    fs::create_dir(ws.join("empty-path")).unwrap();
    ws
}

#[test]
fn backend_rejects_unsupported_inputs_before_lean() {
    let ws = backend_fixture();
    let check = || {
        let mut cmd = verify(&ws, "check", "input.zeo", "out");
        cmd.env("PATH", ws.join("empty-path"))
            .arg("--prove-backend");
        cmd
    };
    for body in [
        "return x + 1;",
        "return x ^ x;",
        "const y: u32 = x; return y;",
        "if x == 0 { return 0; } return x;",
    ] {
        ws.source(&BACKEND_SOURCE.replace("return ((x & 4294967040) | 18) ^ 2147483648;", body));
        let output = run(&mut check(), 1);
        failed(&ws, "out", &output, "x86-64 backend supports only");
        assert!(!ws.join("out/Function.x64.bin").exists());
    }
    let output = run(
        verify(&ws, "export", "input.zeo", "unused").arg("--prove-backend"),
        2,
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--prove-backend requires verify check")
    );
    ws.source(BACKEND_SOURCE);
    let output = run(check().args(["--backend-input", "out/Function.x64.bin"]), 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("aliases verification output"));
    let output = run(&mut check(), 1);
    failed(&ws, "out", &output, "Lean 4.24.0 is missing");
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn backend_accepts_current_source_candidates_and_rejects_stale_ones() {
    let ws = Workspace::new("zeo-backend-candidates");
    let source = "fn mix(x: u32) -> u32 { return x; }\nfn main() -> i32 { return 0; }\n";
    ws.source(source);
    ws.write_file(
        "laws.toml",
        r#"schema = 1
[[law]]
id = "mix"
source = "input.zeo"
function = "mix"
parameters = [{ name = "x", type = "u32" }]
result = "u32"
mode = "total"
requires = "True"
ensures = "True"
"#,
    );
    run(&mut verify(&ws, "suggest", "input.zeo", "suggestions"), 0);
    fs::rename(ws.join("suggestions/candidates"), ws.join("proofs")).unwrap();
    run(&mut verify(&ws, "check", "input.zeo", "ordinary"), 0);
    let ordinary = report(&ws, "ordinary", "verified");
    let mut check = verify(&ws, "check", "input.zeo", "backend");
    check.arg("--prove-backend");
    run(&mut check, 0);
    let backend = report(&ws, "backend", "verified");
    assert_eq!(ordinary["theorem_axioms"], backend["theorem_axioms"]);
    assert_eq!(
        backend["backend_theorem_axioms"].as_object().unwrap().len(),
        2
    );
    assert_eq!(
        backend["inputs"]["backend_preservation"]["artifact_bytes"],
        3
    );
    ws.source(&source.replace("return x;", "return x ^ 1;"));
    let result = run(&mut check, 1);
    failed(&ws, "backend", &result, "stale candidate");
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn proves_exact_x86_64_bytes_and_rejects_mutated_instruction() {
    let ws = backend_fixture();
    let mut check = verify(&ws, "check", "input.zeo", "out");
    check.arg("--prove-backend");
    run(&mut check, 0);
    let data = report(&ws, "out", "verified");
    let evidence = &data["inputs"]["backend_preservation"];
    assert_eq!(evidence["function"]["declaration"], "mix");
    assert_eq!(evidence["input_bits"], 32);
    assert_eq!(evidence["artifact_bytes"], 18);
    assert_eq!(data["backend_theorem_axioms"].as_object().unwrap().len(), 2);
    assert_eq!(data["theorem_axioms"].as_object().unwrap().len(), 2);
    assert!(
        data["translation_theorem_axioms"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    assert!(data["inputs"]["c_translation_validation"].is_null());
    let digests = evidence["artifact_sha256"].as_object().unwrap();
    assert_eq!(digests.len(), 4);
    for (name, digest) in digests {
        assert_eq!(
            *digest,
            zeo_build::fingerprint::file(&ws.join("out").join(name)).unwrap()
        );
    }
    let mut bytes = fs::read(ws.join("out/Function.x64.bin")).unwrap();
    assert_eq!(
        bytes,
        [
            0x89, 0xc8, 0x25, 0x00, 0xff, 0xff, 0xff, 0x0d, 0x12, 0x00, 0x00, 0x00, 0x35, 0x00,
            0x00, 0x00, 0x80, 0xc3
        ]
    );
    let mut supplied = verify(&ws, "check", "input.zeo", "replay");
    supplied.args(["--prove-backend", "--backend-input", "supplied.bin"]);
    fs::write(ws.join("supplied.bin"), &bytes).unwrap();
    run(&mut supplied, 0);
    let replayed = report(&ws, "replay", "verified");
    assert_eq!(replayed["inputs"]["backend_preservation"], *evidence);

    bytes[2] = 0x35; // XOR EAX, imm32 in place of AND EAX, imm32.
    fs::write(ws.join("supplied.bin"), &bytes).unwrap();
    let output = run(&mut supplied, 1);
    failed(&ws, "replay", &output, "Lean BackendProofs.lean failed");
    assert!(report(&ws, "replay", "failed")["backend_theorem_axioms"].is_null());
}

const TRANSLATION_LAW: &str = r#"
schema = 1
[[law]]
id = "route"
source = "input.zeo"
function = "route"
parameters = [{name = "x", type = "i3"}, {name = "flag", type = "bool"}, {name = "mode", type = "u2"}]
result = "i3"
mode = "conditional"
requires = "True"
ensures = "True"
"#;

#[test]
fn exports_independent_coverage_and_binds_configuration() {
    let ws = fixture();
    ws.source(TRANSLATION_SOURCE);
    ws.write_file(
        "laws.toml",
        &format!(
            "{TRANSLATION_LAW}\n[[law]]\nid = \"wide\"\nsource = \"input.zeo\"\n\
            function = \"wide_caller\"\nparameters = []\nresult = \"u16\"\n\
            mode = \"conditional\"\nrequires = \"True\"\nensures = \"True\"\n"
        ),
    );
    run(&mut verify(&ws, "export", "input.zeo", "out"), 0);
    let first = report(&ws, "out", "exported");
    let coverage = &first["inputs"]["translation_validation"];
    assert!(first["translation_theorem_axioms"].is_null());
    assert_eq!(coverage["covered"].as_array().unwrap().len(), 8);
    assert_eq!(coverage["covered"][7]["input_bits"], 6);
    assert_eq!(coverage["uncovered"].as_array().unwrap().len(), 2);
    assert_eq!(
        coverage["uncovered"][0]["function"]["declaration"],
        "wide_input"
    );
    assert_eq!(
        coverage["uncovered"][0]["reason"],
        "input width 16 exceeds 8-bit domain"
    );
    assert_eq!(
        coverage["uncovered"][1]["reason"],
        "uncovered callee input.zeo#wide_input"
    );
    for (name, digest) in coverage["artifact_sha256"].as_object().unwrap() {
        assert_eq!(
            zeo_build::fingerprint::file(&ws.join("out").join(name)).unwrap(),
            digest.as_str().unwrap()
        );
    }
    let ir = fs::read_to_string(ws.join("out/CheckedIR.lean")).unwrap();
    assert!(ir.starts_with("import Zeo.CheckedIR\n"));
    assert!(ir.contains(&format!("(some ⟨{}, false⟩)", usize::BITS)));
    run(
        verify(&ws, "export", "input.zeo", "out").args([
            "--profile",
            "shipping",
            "--runtime-checks",
            "on",
        ]),
        0,
    );
    let second = report(&ws, "out", "exported");
    assert_eq!(
        second["inputs"]["model_sha256"],
        first["inputs"]["model_sha256"]
    );
    assert_eq!(
        second["inputs"]["translation_validation"]["artifact_sha256"],
        coverage["artifact_sha256"]
    );
    assert_ne!(second["manifest_sha256"], first["manifest_sha256"]);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn certifies_actual_exports_and_rejects_semantic_mutations() {
    let ws = fixture();
    ws.source(TRANSLATION_SOURCE);
    ws.write_file("laws.toml", TRANSLATION_LAW);
    ws.write_file(
        "proofs/law-route.lean",
        "by\n  intro args result allowed computed\n  exact True.intro\n",
    );
    ws.write_file(
        "proofs/law-route.witness.lean",
        "⟨⟨Word.ofInt (IntType.i 3) 0, false, Word.ofInt (IntType.u 2) 0⟩, True.intro⟩\n",
    );
    run(&mut verify(&ws, "check", "input.zeo", "out"), 0);
    let evidence = report(&ws, "out", "verified");
    let functions = evidence["inputs"]["functions"].as_array().unwrap();
    let named = |name: &str| {
        functions
            .iter()
            .find(|entry| entry["selector"]["declaration"] == name)
            .unwrap()
    };
    let lean_name = |name| named(name)["lean_name"].as_str().unwrap();
    let covered = evidence["inputs"]["translation_validation"]["covered"]
        .as_array()
        .unwrap();
    let audited = evidence["translation_theorem_axioms"].as_object().unwrap();
    assert_eq!(audited.len(), 8);
    assert!(
        covered
            .iter()
            .all(|entry| audited.contains_key(entry["theorem"].as_str().unwrap()))
    );

    // Replay the published proofs against each independently recompiled
    // mutation. In every case the modified model and proposition elaborate.
    let dir = ws.join("out");
    let compile = |module: &str, expected| {
        run(
            Command::new(format!("lean{}", std::env::consts::EXE_SUFFIX))
                .current_dir(&dir)
                .env("LEAN_PATH", ".")
                .args(["-o", &format!("{module}.olean"), &format!("{module}.lean")]),
            expected,
        )
    };
    let semantics = Path::new(env!("CARGO_MANIFEST_DIR")).join("verification/lean");
    fs::create_dir(dir.join("Zeo")).unwrap();
    for module in [
        "Zeo/Outcome",
        "Zeo/Eval",
        "Zeo/Integer",
        "Zeo/Law",
        "Zeo/Loop",
        "Zeo/Memory",
        "Zeo/Recursion",
        "Zeo/Sequence",
        "Zeo",
        "Zeo/CheckedIR",
    ] {
        let file = format!("{module}.lean");
        fs::copy(semantics.join(&file), dir.join(&file)).unwrap();
        compile(module, 0);
    }
    compile("CheckedIR", 0);
    let model = fs::read_to_string(dir.join("Model.lean")).unwrap();
    let proofs = fs::read_to_string(dir.join("EquivalenceProofs.lean")).unwrap();
    let replace = |from: &str, to: &str| {
        assert_eq!(model.matches(from).count(), 1, "mutation target {from}");
        model.replace(from, to)
    };
    let guarded = lean_name("guarded");
    let step = format!("{guarded}_step");
    let calls: Vec<_> = model
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with(&step))
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|args| args.len() >= 5)
        .collect();
    let mut updates = Vec::new();
    for write in calls.iter().filter(|args| args[4].starts_with("_value")) {
        for prior in calls.iter().filter(|args| args[4].starts_with("_slot")) {
            if write[0] == prior[0] && write[2..4] == prior[2..4] {
                let mut unchanged = write[..5].to_vec();
                unchanged[4] = prior[4];
                updates.push((write[..5].join(" "), unchanged.join(" ")));
            }
        }
    }
    let [(updated, unchanged)] = updates.as_slice() else {
        panic!("expected one guard continuation with and without a write");
    };
    let model_mutations = [
        (
            "route",
            "7 true 0",
            replace("Zeo.Word.lt ", "unsignedLt ").replacen(
                "import Zeo\n",
                "import Zeo\ndef unsignedLt {t : Zeo.IntType} (a b : Zeo.Word t) : Bool :=\n  a.bits.toNat < b.bits.toNat\n",
                1,
            ),
        ),
        (
            "choose",
            "0 true",
            // The first call appears in choose; ordered keeps its original callee.
            model.replacen(
                &format!("bind ({} ", lean_name("lower")),
                &format!("bind ({} ", lean_name("upper")),
                1,
            )
        ),
        (
            "guarded",
            "0 true",
            // Let the second guard win first when flag is true.
            replace(
                &format!("  {guarded}_step2 _arg0 _arg1\n"),
                &format!("  if _arg1 then .ok _arg0 else {guarded}_step2 _arg0 _arg1\n"),
            )
        ),
        (
            "guarded",
            "0 true",
            // Evaluate the checked update but pass the old local to the next arm.
            replace(updated, unchanged)
        ),
        (
            "ordered",
            "0",
            replace("Zeo.Word.binary .trap .div ", "wrongFailure ")
                .replacen(
                    "import Zeo\n",
                    "import Zeo\ndef wrongFailure {t : Zeo.IntType} (_ _ : Zeo.Word t) : Zeo.Outcome (Zeo.Word t) :=\n  .failed .integerOverflow\n",
                    1,
                )
        ),
    ];
    for (name, witness, mutated) in model_mutations {
        assert_ne!(
            zeo_build::fingerprint::bytes(mutated.as_bytes()),
            evidence["inputs"]["model_sha256"].as_str().unwrap()
        );
        ws.write_file("out/Model.lean", &mutated);
        compile("Model", 0);
        compile("Equivalence", 0);
        let index = named(name)["checked_index"].as_u64().unwrap();
        ws.write_file(
            "out/Counterexample.lean",
            &format!(
                "import Equivalence\nexample : ¬ ZeoEquivalence.f_{index} := by\n  \
                 intro agreement\n  exact (of_decide_eq_false rfl) (agreement {witness})\n"
            ),
        );
        compile("Counterexample", 0);
        let rejected = compile("EquivalenceProofs", 1);
        let stdout = String::from_utf8_lossy(&rejected.stdout);
        let line = proofs
            .lines()
            .position(|line| line.starts_with(&format!("theorem ZeoEquivalenceProofs.f_{index} :")))
            .unwrap()
            + 1;
        assert!(
            stdout.contains(&format!("EquivalenceProofs.lean:{line}:")),
            "{stdout}"
        );
    }
    ws.write_file("out/Model.lean", &model);
    compile("Model", 0);
    let ir = fs::read_to_string(dir.join("CheckedIR.lean")).unwrap();
    let host_shift = format!("(.binary .shl (some ⟨{}, false⟩)", usize::BITS);
    assert_eq!(ir.matches(&host_shift).count(), 1);
    let narrowed = ir.replace(&host_shift, "(.binary .shl (some ⟨31, false⟩)");
    assert_ne!(
        zeo_build::fingerprint::bytes(narrowed.as_bytes()),
        evidence["inputs"]["translation_validation"]["artifact_sha256"]["CheckedIR.lean"]
            .as_str()
            .unwrap()
    );
    ws.write_file("out/CheckedIR.lean", &narrowed);
    compile("CheckedIR", 0);
    compile("Equivalence", 0);
    let index = named("pointer_width")["checked_index"].as_u64().unwrap();
    ws.write_file(
        "out/Counterexample.lean",
        &format!(
            "import Equivalence\nexample : ¬ ZeoEquivalence.f_{index} := \
             by unfold ZeoEquivalence.f_{index}; decide +kernel\n"
        ),
    );
    compile("Counterexample", 0);
    let rejected = compile("EquivalenceProofs", 1);
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("EquivalenceProofs.lean:"));
}

#[test]
fn resolves_manifest_target_and_effective_checked_profile() {
    let ws = fixture();
    ws.write_file(
        "package.toml",
        r#"
manifest-version = 1
[package]
name = "verification-test"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[targets.wasm]
kind = "shared-library"
platform = "wasm32-freestanding"
root-module = "app"
[profiles.iteration]
runtime-checks = false
"#,
    );
    ws.write_file(
        "src/app/main.zeo",
        "use math; fn main() -> i32 { return 0; } fn bump(x: i8) -> i8 { return math.next(x); }",
    );
    ws.write_file(
        "src/math/increment.zeo",
        "pub fn next(x: i8) -> i8 { return x + 1; }",
    );
    let graph = run(
        zeo_bin().current_dir(&ws.0).args([
            "check",
            "package.toml",
            "--target",
            "app",
            "--emit-graph=json",
        ]),
        0,
    );
    let graph: Value = serde_json::from_slice(&graph.stdout).unwrap();
    let logical = format!(
        "{}/main.zeo",
        graph["targets"][0]["entry"].as_str().unwrap()
    );
    ws.write_file("laws.toml", &LAWS.replace("input.zeo", &logical));
    let result = run(&mut verify(&ws, "export", "package.toml", "out"), 1);
    failed(&ws, "out", &result, "requires runtime checks to be enabled");

    run(
        verify(&ws, "export", "package.toml", "out").args(["--runtime-checks", "on"]),
        0,
    );
    let data = report(&ws, "out", "exported");
    assert_eq!(data["inputs"]["target_name"], "app");
    assert_eq!(data["inputs"]["effective_profile"]["runtime_checks"], true);
    assert!(
        data["inputs"]["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|function| {
                function["selector"]["declaration"] == "next"
                    && function["selector"]["source"]
                        .as_str()
                        .unwrap()
                        .ends_with(":math/increment.zeo")
            })
    );

    let result = run(
        verify(&ws, "check", "package.toml", "out").args([
            "--profile",
            "shipping",
            "--runtime-checks",
            "off",
        ]),
        1,
    );
    failed(&ws, "out", &result, "requires runtime checks to be enabled");
    let result = run(
        verify(&ws, "export", "package.toml", "out").args([
            "--runtime-checks",
            "on",
            "--target",
            "wasm",
        ]),
        1,
    );
    failed(&ws, "out", &result, "requires the hosted native target");
    let foreign = if cfg!(target_os = "linux") {
        "x86_64-windows"
    } else {
        "x86_64-linux"
    };
    let result = run(
        verify(&ws, "export", "input.zeo", "out").args(["--native-target", foreign]),
        1,
    );
    failed(&ws, "out", &result, "requires the hosted native target");
}

// Use an actual executable so PATH discovery and child I/O behave identically across hosts.
const CHECKER_FIXTURE: &str = r##"
use std::{env, fs, io::{self, Write}, path::Path, process, thread, time::Duration};
fn main() {
    let exe = env::current_exe().unwrap();
    let root = exe.parent().unwrap().parent().unwrap();
    let control = Path::new(env!("ZEO_TEST_CHECKER_CONTROL"));
    let mode = fs::read_to_string(control.join("mode")).unwrap();
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["--version"] {
        match mode.as_str() {
            "wrong" => println!("Lean (version 4.23.0, fixture)"),
            "timeout" => thread::sleep(Duration::from_secs(30)),
            "output" => io::stdout().write_all(&vec![b'x'; 200_000]).unwrap(),
            _ => println!("Lean (version 4.24.0, fixture, commit 797c613eb9b6d4ec95db23e3e00af9ac6657f24b, Release)"),
        }
    } else if args == ["--print-libdir"] {
        println!("{}", root.join("lib/lean").display());
    } else if mode == "failure" {
        eprintln!("fixture checker error");
        process::exit(7);
    } else if mode != "no-artifact" {
        let index = args.iter().position(|arg| arg == "-o").unwrap();
        fs::write(&args[index + 1], "test checker artifact").unwrap();
        let audit = r#"ZEO_VERIFY_AUDIT [["ZeoProofs.law_bump.property",[]],["ZeoProofs.law_bump.hasInput",[]]]"#;
        if args.last().unwrap() == "Proofs.lean" && mode == "spoof-proof-output" {
            println!("{audit}");
        }
        if args.last().unwrap() == "EquivalenceAudit.lean" {
            let source = fs::read_to_string("EquivalenceAudit.lean").unwrap();
            let axioms = if mode == "translation-forbidden-axiom" { r#""sorryAx""# } else { "" };
            if mode == "alter-ir-import" {
                fs::write("CheckedIR.olean", "changed checked IR").unwrap();
            }
            if mode == "alter-model-import" {
                fs::write("Model.olean", "changed exported model").unwrap();
            }
            let rows: Vec<_> = source.lines().filter_map(|line| {
                let name = line.trim().strip_prefix("(`")?.split_once(',')?.0;
                Some(format!(r#"["{name}",[{axioms}]]"#))
            }).collect();
            println!("ZEO_VERIFY_AUDIT [{}]", rows.join(","));
            return;
        }
        if args.last().unwrap() != "Audit.lean" {
            return;
        }
        match mode.as_str() {
            "rename-law" => {
                let law = control.parent().unwrap().join("input_law.zeo");
                fs::rename(&law, law.with_file_name("moved_law.zeo")).unwrap();
                let source = fs::read_to_string("Audit.lean").unwrap();
                let rows: Vec<_> = source.lines().filter_map(|line| {
                    let name = line.trim().strip_prefix("(`")?.split_once(',')?.0;
                    Some(format!(r#"["{name}",[]]"#))
                }).collect();
                println!("ZEO_VERIFY_AUDIT [{}]", rows.join(","));
            }
            "suggest-audit-error" => {
                eprintln!("Audit.lean:1:1: error: zeo suggestion search exhausted");
                process::exit(1);
            }
            "partial" => println!(r#"ZEO_VERIFY_AUDIT [["ZeoProofs.law_bump.property",[]]]"#),
            "wrong-theorem" => println!(r#"ZEO_VERIFY_AUDIT [["ZeoLaws.law_bump.property",[]],["ZeoProofs.law_bump.hasInput",[]]]"#),
            "incomplete" | "spoof-proof-output" => {}
            "alter-semantic-import" => {
                fs::write("Zeo/Integer.olean", "changed semantics").unwrap();
                println!("{audit}");
            }
            "hold" => {
                fs::write(control.join("ready"), "").unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(15);
                while !control.join("release").is_file() && std::time::Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                assert!(control.join("release").is_file());
                println!("{audit}");
            }
            "mutate" => {
                let output = env::current_dir().unwrap();
                let report = fs::read_to_string(output.join("../../report.json")).unwrap();
                assert!(report.contains(r#""state": "in_progress""#), "{report}");
                let path = fs::read_to_string(control.join("mutate-path")).unwrap();
                let text = fs::read(control.join("mutate-text")).unwrap();
                fs::write(path, text).unwrap();
                println!("{audit}");
            }
            _ => println!("{audit}"),
        }
    }
}
"##;

fn mock_installation(ws: &Workspace) -> impl AsRef<Path> {
    let source = ws.write_file("checker.rs", CHECKER_FIXTURE);
    ws.write_file("tool/lib/lean/Init.olean", "test import");
    let bin = ws.join("tool/bin");
    fs::create_dir(&bin).unwrap();
    run(
        Command::new(option_env!("RUSTC").unwrap_or("rustc"))
            .env("ZEO_TEST_CHECKER_CONTROL", ws.join("tool"))
            .arg(source)
            .arg("-o")
            .arg(bin.join(format!("lean{}", std::env::consts::EXE_SUFFIX))),
        0,
    );
    bin
}

#[test]
fn paired_laws_recheck_standalone_discovery_before_publishing_success() {
    let ws = paired_law_fixture();
    let bin = mock_installation(&ws);
    ws.write_file("tool/mode", "rename-law");
    let output = run(
        inline_verify(&ws, "check", "input.zeo", "out").env("PATH", bin.as_ref()),
        1,
    );
    failed(&ws, "out", &output, "project inputs changed");
    assert!(ws.join("moved_law.zeo").is_file());
    run(
        inline_verify(&ws, "export", "input.zeo", "out").env("PATH", ""),
        0,
    );
    let current = report(&ws, "out", "exported");
    let laws = current["inputs"]["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 1);
    assert_eq!(laws[0]["selector"]["source"], "input.zeo");
}

#[test]
fn rejects_comptime_inputs_aliasing_verifier_outputs() {
    let ws = fixture();
    let bin = mock_installation(&ws);
    ws.write_file("tool/mode", "success");
    ws.write_file("meta.txt", "ordinary input");
    fs::create_dir(ws.join("alternate")).unwrap();
    for action in ["export", "check"] {
        let out = format!("{action}-out");
        let absent = format!("{action}-absent");
        let mut command = verify(&ws, action, "input.zeo", &absent);
        command.env("PATH", bin.as_ref()).args([
            "--comptime-input",
            &format!("meta=alternate/../{absent}/report.json"),
        ]);
        let result = run(&mut command, 1);
        assert!(String::from_utf8_lossy(&result.stderr).contains("aliases verification output"));
        assert!(!ws.join(&absent).exists());

        let attempt = |path: &str| {
            let mut command = verify(&ws, action, "input.zeo", &out);
            command
                .env("PATH", bin.as_ref())
                .args(["--comptime-input", path]);
            command
        };
        run(&mut attempt("meta=meta.txt"), 0);
        let report_path = ws.join(&out).join("report.json");
        let previous = fs::read(&report_path).unwrap();
        let staged_file = ws.write_file(format!("{out}/.zeo-verify/keep.txt"), "staged input");
        let report_alias = if cfg!(windows) {
            "REPORT.JSON"
        } else {
            "report.json"
        };
        for path in [
            format!("meta=alternate/../{out}/./{report_alias}"),
            format!("meta={out}/.zeo-verify/keep.txt"),
            format!("meta={out}/manifest.json"),
        ] {
            let result = run(&mut attempt(&path), 1);
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("aliases verification output")
            );
            assert_eq!(fs::read(&report_path).unwrap(), previous);
            assert_eq!(fs::read_to_string(&staged_file).unwrap(), "staged input");
        }
        run(&mut attempt("meta=meta.txt"), 0);
        assert!(!staged_file.exists());
    }
}

#[test]
fn rejects_other_inputs_aliasing_verifier_outputs() {
    let ws = fixture();
    run(&mut verify(&ws, "export", "input.zeo", "out"), 0);
    let report_path = ws.join("out/report.json");
    let previous = fs::read(&report_path).unwrap();
    for (action, args) in [
        ("export", vec!["out/report.json", "--laws", "laws.toml"]),
        ("export", vec!["input.zeo", "--laws", "out/./report.json"]),
        (
            "check",
            vec![
                "input.zeo",
                "--laws",
                "laws.toml",
                "--proofs",
                "out/.zeo-verify/proofs",
            ],
        ),
    ] {
        let output = run(
            zeo_bin()
                .current_dir(&ws.0)
                .args(["verify", action, "-o", "out"])
                .args(args),
            1,
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("aliases verification output"));
        assert_eq!(fs::read(&report_path).unwrap(), previous);
    }
    fs::hard_link(&report_path, ws.join("proofs/law-bump.lean.hardlink")).unwrap();
    fs::rename(
        ws.join("proofs/law-bump.lean.hardlink"),
        ws.join("proofs/law-bump.lean"),
    )
    .unwrap();
    let output = run(&mut verify(&ws, "check", "input.zeo", "out"), 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("aliases verification output"));
    assert_eq!(fs::read(&report_path).unwrap(), previous);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn rejects_file_reads_and_nested_elaboration_in_verification_terms() {
    let ws = fixture();
    ws.write_file("flag.txt", "allowed");
    ws.write_file(
        "LawInput.lean",
        include_str!("../verification/lean/Zeo/LawInput.lean"),
    );
    let lean = Command::new(format!("lean{}", std::env::consts::EXE_SUFFIX));
    let command = || {
        let mut cmd = Command::new(lean.get_program());
        cmd.current_dir(&ws.0).env("LEAN_PATH", ".");
        cmd
    };
    run(command().args(["-o", "LawInput.olean", "LawInput.lean"]), 0);
    ws.write_file("Terms.lean", r#"
import LawInput

example : 1 + 1 = 2 := zeo_law_term% "ordinary tactic" "by omega"
#check zeo_law_term% "./requires" "(include_str \"flag.txt\") = \"allowed\""
#check zeo_law_term% "./ensures" "(zeo_law_term% \"./nested\" \"include_str \\\"flag.txt\\\"\" : String) = \"allowed\""
example : True := zeo_law_term% "./proof" "by\n  let flag := include_str \"flag.txt\"\n  trivial"
example : True := zeo_law_term% "./witness" "zeo_law_term% \"./nested\" \"by trivial\""
example : True := zeo_law_term% "./certificate" "by bv_check \"flag.txt\""
example : True := zeo_law_term% "./certificate output" "by bv_decide?"
"#);
    let output = run(command().arg("./Terms.lean"), 1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    for label in [
        "./requires",
        "./ensures",
        "./proof",
        "./witness",
        "./certificate",
        "./certificate output",
    ] {
        let expected = format!(
            "{label}: verification terms cannot access external files or invoke nested verifier elaboration"
        );
        assert!(stdout.contains(&expected), "{stdout}");
    }
    assert!(!stdout.contains("ordinary tactic"), "{stdout}");
}

#[test]
fn bounds_checker_resources_and_fails_closed_on_process_errors() {
    let ws = fixture();
    let bin = mock_installation(&ws);
    for (mode, message) in [
        ("wrong", "expected Lean 4.24.0"),
        ("timeout", "timed out"),
        ("output", "checker output exceeded"),
        ("failure", "fixture checker error"),
        ("incomplete", "did not return exactly one theorem audit"),
        (
            "spoof-proof-output",
            "did not return exactly one theorem audit",
        ),
        ("partial", "did not include every expected theorem"),
        ("wrong-theorem", "did not include every expected theorem"),
        ("alter-semantic-import", "staged Lean import changed"),
        ("alter-ir-import", "staged Lean import changed"),
        ("alter-model-import", "staged Lean import changed"),
        (
            "translation-forbidden-axiom",
            "depends on forbidden axiom sorryAx",
        ),
        ("no-artifact", "without producing Zeo/Outcome.olean"),
    ] {
        ws.write_file("tool/mode", mode);
        let mut command = verify(&ws, "check", "input.zeo", "out");
        command.env("PATH", bin.as_ref());
        let started = Instant::now();
        if mode == "timeout" {
            command.env("ZEO_VERIFY_TIMEOUT_MS", "1000");
        }
        let result = run(&mut command, 1);
        failed(&ws, "out", &result, message);
        if mode == "timeout" {
            assert!(started.elapsed() < Duration::from_secs(15));
        }
    }
    ws.write_file("tool/mode", "timeout");
    let result = run(
        verify(&ws, "suggest", "input.zeo", "out")
            .env("PATH", bin.as_ref())
            .env("ZEO_VERIFY_TIMEOUT_MS", "1000"),
        1,
    );
    failed(&ws, "out", &result, "timed out");
    assert!(!ws.join("out/candidates").exists());

    ws.write_file("tool/mode", "suggest-audit-error");
    let result = run(
        verify(&ws, "suggest", "input.zeo", "out").env("PATH", bin.as_ref()),
        1,
    );
    failed(&ws, "out", &result, "Lean Audit.lean failed");
    assert_eq!(
        report(&ws, "out", "failed")["suggestions"]["remaining"][0]["reason"],
        "checker failed"
    );
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn suggests_bounded_proofs_and_reports_partial_progress() {
    let ws = fixture();
    let source = format!("{SOURCE}\n{ROUTE_SOURCE}\n");
    ws.source(&source);
    let laws = format!("{LAWS}\n{ROUTE_LAW}");
    ws.write_file("laws.toml", &laws);
    run(&mut verify(&ws, "suggest", "input.zeo", "out"), 0);
    let suggestions = report(&ws, "out", "candidates");
    assert_eq!(
        suggestions["suggestions"]["solved"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(
        suggestions["suggestions"]["remaining"],
        serde_json::json!([])
    );
    assert_eq!(
        fs::read_to_string(ws.join("proofs/law-bump.lean")).unwrap(),
        PROOF
    );

    let check = |proofs: &str, output: &str| {
        let mut command = zeo_bin();
        command.current_dir(&ws.0).args([
            "verify",
            "check",
            "input.zeo",
            "--laws",
            "laws.toml",
            "--proofs",
            proofs,
            "-o",
            output,
        ]);
        command
    };
    for file in fs::read_dir(ws.join("out/candidates")).unwrap() {
        let file = file.unwrap();
        let term = fs::read_to_string(file.path()).unwrap();
        ws.write_file(
            Path::new("copied").join(file.file_name()),
            &format!("\u{feff}\n/- reviewed copy -/\n\n{term}"),
        );
    }
    run(&mut check("copied", "checked"), 0);
    assert_eq!(
        report(&ws, "checked", "verified")["theorem_axioms"]
            .as_object()
            .unwrap()
            .len(),
        4
    );

    ws.source(&format!("{source}// edited\n"));
    let result = run(&mut check("out/candidates", "checked"), 1);
    failed(&ws, "checked", &result, "stale candidate");

    ws.source(&source);
    ws.write_file(
        "laws.toml",
        &laws.replacen("toInt x < 127", "toInt x < 126", 1),
    );
    let result = run(&mut check("copied", "checked"), 1);
    failed(&ws, "checked", &result, "stale candidate");

    let laws = laws.replace("toInt x < 127\"", "False\"").replace(
        "then toInt x + 1 else toInt x - 1",
        "then toInt x - 1 else toInt x + 1",
    );
    ws.write_file("laws.toml", &laws);
    run(&mut verify(&ws, "suggest", "input.zeo", "out"), 1);
    let partial = report(&ws, "out", "incomplete");
    assert_eq!(
        partial["suggestions"]["solved"].as_array().unwrap().len(),
        2
    );
    let remaining: Vec<_> = partial["suggestions"]["remaining"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["filename"].as_str().unwrap())
        .collect();
    assert_eq!(remaining, ["law-bump.witness.lean", "law-route.lean"]);
    assert!(!ws.join("out/candidates/law-bump.witness.lean").exists());
    assert!(!ws.join("out/candidates/law-route.lean").exists());

    ws.write_file("out/candidates/law-route.witness.lean", "sorry\n");
    let output = run(&mut verify(&ws, "suggest", "input.zeo", "out"), 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("edited or unrecognized files"));
    assert_eq!(
        fs::read_to_string(ws.join("out/candidates/law-route.witness.lean")).unwrap(),
        "sorry\n"
    );
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn conditional_search_failure_leaves_later_obligations_eligible() {
    let ws = fixture();
    ws.source(&format!("{SOURCE}\n{ROUTE_SOURCE}\n"));
    let conditional = LAWS
        .replace("mode = \"total\"", "mode = \"conditional\"")
        .replace("toInt x < 127", "True");
    ws.write_file("laws.toml", &format!("{conditional}\n{ROUTE_LAW}"));

    run(&mut verify(&ws, "suggest", "input.zeo", "out"), 1);
    let data = report(&ws, "out", "incomplete");
    assert_eq!(
        data["suggestions"]["remaining"],
        serde_json::json!([{
            "theorem": "ZeoProofs.law_bump.property",
            "filename": "law-bump.lean",
            "reason": "no proof found"
        }])
    );
    for proof in [
        "law-bump.witness.lean",
        "law-route.lean",
        "law-route.witness.lean",
    ] {
        assert!(
            ws.join("out/candidates").join(proof).is_file(),
            "missing {proof}"
        );
    }
    assert_eq!(data["suggestions"]["solved"].as_array().unwrap().len(), 3);
    assert!(!ws.join("out/candidates/law-bump.lean").exists());
}

#[test]
fn rejects_law_proof_comptime_and_installation_edits_during_validation() {
    let ws = fixture();
    let bin = mock_installation(&ws);
    ws.write_file("mode.txt", "original");
    let cases = [
        ("input.zeo", SOURCE, "project inputs changed"),
        ("laws.toml", LAWS, "law set changed"),
        (
            "proofs/law-bump.lean",
            PROOF,
            "proof input law-bump.lean changed",
        ),
        (
            "proofs/law-bump.witness.lean",
            WITNESS,
            "proof input law-bump.witness.lean changed",
        ),
        ("mode.txt", "original", "comptime inputs changed"),
        (
            "tool/lib/lean/Init.olean",
            "test import",
            "Lean installation changed",
        ),
    ];
    let check = || {
        let mut command = verify(&ws, "check", "input.zeo", "out");
        command
            .env("PATH", bin.as_ref())
            .args(["--comptime-input", "mode=mode.txt"]);
        command
    };
    ws.write_file("tool/mode", "success");
    run(&mut check(), 0);
    let previous = report(&ws, "out", "verified");
    assert_eq!(
        previous["lean"]["installation_files"]["lib/lean/Init.olean"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    ws.write_file("tool/mode", "mutate");
    for (path, original, message) in cases {
        ws.write_file("tool/mutate-path", ws.join(path).to_str().unwrap());
        ws.write_file("tool/mutate-text", &format!("{original}\n"));
        let result = run(&mut check(), 1);
        failed(&ws, "out", &result, message);
        ws.write_file(path, original);
    }
    ws.write_file(
        "tool/mutate-path",
        ws.join("tool/lib/lean/New.olean").to_str().unwrap(),
    );
    let result = run(&mut check(), 1);
    failed(&ws, "out", &result, "Lean installation changed");
    let executable = bin
        .as_ref()
        .join(format!("lean{}", std::env::consts::EXE_SUFFIX));
    let original = fs::read(&executable).unwrap();
    ws.write_file("tool/mutate-path", executable.to_str().unwrap());
    let result = run(&mut check(), 1);
    failed(&ws, "out", &result, "Lean installation changed");
    fs::write(executable, original).unwrap();

    // A restart can reclaim an abandoned staging area and recomputes all inputs.
    ws.write_file("out/.zeo-verify/abandoned", "interrupted attempt");
    ws.write_file("tool/mode", "success");
    ws.write_file("mode.txt", "changed");
    run(check().args(["--profile", "shipping"]), 0);
    let current = report(&ws, "out", "verified");
    assert_ne!(
        previous["inputs"]["comptime_input_sha256"],
        current["inputs"]["comptime_input_sha256"]
    );
    assert_ne!(
        previous["inputs"]["effective_profile"],
        current["inputs"]["effective_profile"]
    );
    assert_ne!(
        previous["lean"]["installation_files"],
        current["lean"]["installation_files"]
    );
}

#[test]
fn serializes_attempts_and_withholds_success_while_checking() {
    let ws = fixture();
    let bin = mock_installation(&ws);
    let check = || {
        let mut command = verify(&ws, "check", "input.zeo", "out");
        command.env("PATH", bin.as_ref());
        command
    };
    ws.write_file("tool/mode", "success");
    run(&mut check(), 0);
    report(&ws, "out", "verified");

    ws.write_file("tool/mode", "hold");
    let child = check()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ws.join("tool/ready").is_file() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ws.join("tool/ready").is_file());
    let data = report(&ws, "out", "in_progress");
    assert!(data["manifest_sha256"].is_null());
    assert!(data["used_axioms"].is_null());
    let out = run(&mut check(), 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot lock verification output"));
    report(&ws, "out", "in_progress");
    ws.write_file("tool/release", "");
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    report(&ws, "out", "verified");
}

#[test]
fn rechecks_package_resolution_and_module_membership_before_success() {
    let ws = fixture();
    let bin = mock_installation(&ws);
    let manifest = r#"
manifest-version = 1
[package]
name = "verify-app"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[dependencies.math]
path = "../math"
"#;
    let dependency = r#"
manifest-version = 1
[package]
name = "verify-math"
version = "0.1.0"
source-root = "src"
"#;
    let implementation = "pub fn next(x: i8) -> i8 { return x + 1; }";
    ws.write_file("app/package.toml", manifest);
    ws.write_file(
        "app/src/app/main.zeo",
        "use math; fn bump(x: i8) -> i8 { return math.next(x); } fn main() -> i32 { return 0; }",
    );
    ws.write_file("math/package.toml", dependency);
    ws.write_file("math/src/increment.zeo", implementation);
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["lock", "app/package.toml"]),
        0,
    );
    let graph = run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["check", "app/package.toml", "--emit-graph=json"]),
        0,
    );
    let graph: Value = serde_json::from_slice(&graph.stdout).unwrap();
    let entry = graph["targets"][0]["entry"].as_str().unwrap();
    ws.write_file(
        "laws.toml",
        &LAWS.replace("input.zeo", &format!("{entry}/main.zeo")),
    );
    let check = || {
        let mut command = verify(&ws, "check", "app/package.toml", "out");
        command.env("PATH", bin.as_ref()).arg("--locked");
        command
    };
    ws.write_file("tool/mode", "success");
    run(&mut check(), 0);
    let previous = report(&ws, "out", "verified");
    assert_eq!(
        previous["inputs"]["project"]["packages"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(previous["inputs"]["sources"].as_array().unwrap().len(), 2);
    assert_eq!(
        previous["inputs"]["project"]["lock_sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    let lock = fs::read_to_string(ws.join("app/package.lock")).unwrap();
    ws.write_file("tool/mode", "mutate");
    for (path, original, updated) in [
        (
            "app/package.toml",
            manifest,
            format!("{manifest}\n# edited"),
        ),
        (
            "app/package.lock",
            lock.as_str(),
            format!("{lock}\n# edited"),
        ),
        (
            "math/package.toml",
            dependency,
            format!("{dependency}\n# edited"),
        ),
        (
            "math/src/increment.zeo",
            implementation,
            implementation.replace("+ 1", "+ 2"),
        ),
    ] {
        ws.write_file("tool/mutate-path", ws.join(path).to_str().unwrap());
        ws.write_file("tool/mutate-text", &updated);
        let result = run(&mut check(), 1);
        failed(&ws, "out", &result, "project inputs changed");
        ws.write_file(path, original);
    }
    ws.write_file(
        "tool/mutate-path",
        ws.join("math/src/extra.zeo").to_str().unwrap(),
    );
    ws.write_file(
        "tool/mutate-text",
        "pub fn unused() -> bool { return true; }",
    );
    let result = run(&mut check(), 1);
    failed(&ws, "out", &result, "project inputs changed");

    ws.write_file("tool/mode", "success");
    run(&mut check(), 0);
    let current = report(&ws, "out", "verified");
    assert_eq!(current["inputs"]["sources"].as_array().unwrap().len(), 3);
    assert_ne!(
        previous["inputs"]["project"]["source_snapshot_sha256"],
        current["inputs"]["project"]["source_snapshot_sha256"]
    );
}

#[test]
fn ordinary_compiler_runs_without_a_lean_installation() {
    let ws = fixture();
    ws.source("fn main() -> i32 { return 0; }");
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .env("PATH", ws.join("empty-path"))
            .args(["check", "input.zeo"]),
        0,
    );
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .env("PATH", ws.join("empty-path"))
            .args(["emit-c", "input.zeo", "-o", "c"]),
        0,
    );
    let filtered = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|path| {
            !path
                .join(format!("lean{}", std::env::consts::EXE_SUFFIX))
                .is_file()
        })
        .collect::<Vec<_>>();
    let exe = ws.executable();
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .env("PATH", std::env::join_paths(filtered).unwrap())
            .args(["build", "input.zeo", "-o"])
            .arg(&exe),
        0,
    );
    run(&mut Command::new(exe), 0);
}

fn shared_library_fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify-shared");
    ws.write_file(
        "package.toml",
        include_str!("../verification/lean/tests/shared-library/package.toml"),
    );
    ws.write_file(
        "src/app/input.zeo",
        include_str!("../verification/lean/tests/shared-library/src/app/input.zeo"),
    );
    let checked = run(
        zeo_bin().current_dir(&ws.0).args([
            "check",
            "package.toml",
            "--target",
            "lib",
            "--emit-graph=json",
        ]),
        0,
    );
    let graph: Value = serde_json::from_slice(&checked.stdout).unwrap();
    let module = graph["targets"][0]["entry"].as_str().unwrap();
    ws.write_file(
        "laws.toml",
        &format!(
            r#"
schema = 1
[[law]]
id = "done"
source = "{module}/input.zeo"
function = "done"
parameters = []
result = "void"
mode = "total"
requires = "True"
ensures = "result = ()"
"#
        ),
    );
    ws.write_file(
        "proofs/law-done.lean",
        include_str!("../verification/lean/tests/shared-library/proofs/law-done.lean"),
    );
    ws.write_file(
        "proofs/law-done.witness.lean",
        include_str!("../verification/lean/tests/shared-library/proofs/law-done.witness.lean"),
    );
    fs::create_dir(ws.join("empty-path")).unwrap();
    ws
}

#[test]
fn exports_shared_library_targets_to_a_directory() {
    let ws = shared_library_fixture();
    if cfg!(windows) {
        let build = |output: &str| {
            let mut command = zeo_bin();
            command.current_dir(&ws.0).args([
                "build",
                "package.toml",
                "--target",
                "lib",
                "-o",
                output,
            ]);
            command
        };
        let result = run(&mut build("native"), 1);
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("Windows shared-library output must use .dll")
        );
        run(&mut build("native.dll"), 0);
        assert!(ws.join("native.dll").is_file());
        assert!(ws.join("native.lib").is_file());
    }
    run(
        verify(&ws, "export", "package.toml", "out")
            .args(["--target", "lib"])
            .env("PATH", ws.join("empty-path")),
        0,
    );
    let data = report(&ws, "out", "exported");
    assert_eq!(data["inputs"]["target_name"], "lib");
    assert!(ws.join("out/Model.lean").is_file());
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn checks_shared_library_targets_to_a_directory() {
    let ws = shared_library_fixture();
    run(
        verify(&ws, "check", "package.toml", "out").args(["--target", "lib"]),
        0,
    );
    let data = report(&ws, "out", "verified");
    assert_eq!(data["inputs"]["target_name"], "lib");
    assert_eq!(data["inputs"]["proofs"].as_array().unwrap().len(), 2);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn isolates_lean_imports_when_output_contains_a_path_list_separator() {
    let ws = fixture();
    let separator = if cfg!(windows) { ';' } else { ':' };
    let out = format!("neighbor{separator}work");
    let unrelated = ws.write_file("neighbor/Zeo/Outcome.olean", "unrelated file");
    run(&mut verify(&ws, "check", "input.zeo", &out), 0);
    report(&ws, &out, "verified");
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "unrelated file");
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn checks_real_proofs_and_rejects_invalid_laws_and_terms() {
    let ws = fixture();
    let out = "out with spaces";
    let mut cmd = verify(&ws, "check", "input.zeo", out);
    cmd.env("LEAN_PATH", ws.join("bogus search path"))
        .env("LEAN_SYSROOT", ws.join("bogus system root"));
    let output = run(&mut cmd, 0);
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("verified:"));
    let data = report(&ws, out, "verified");
    assert!(data["lean"]["version"].as_str().unwrap().contains("4.24.0"));
    assert_eq!(data["inputs"]["proofs"].as_array().unwrap().len(), 2);
    assert!(data["used_axioms"].is_array());
    assert_eq!(
        data["permitted_axioms"],
        serde_json::json!(["Classical.choice", "Quot.sound", "propext"])
    );
    assert_eq!(
        data["dependencies"]["embedded_modules"]["Zeo/Integer.lean"],
        zeo_build::fingerprint::bytes(include_bytes!("../verification/lean/Zeo/Integer.lean"))
    );
    assert_eq!(
        data["inputs"]["checker_modules"].as_object().unwrap().len(),
        2
    );

    let native_witness = WITNESS.replace("decide", "native_decide");
    for (laws, term, witness, message) in [
        (
            LAWS.replace("toInt x + 1", "toInt x + 2"),
            PROOF,
            WITNESS,
            "Proofs.lean failed",
        ),
        (
            LAWS.replace("toInt x < 127", "37"),
            PROOF,
            WITNESS,
            "Obligations.lean failed",
        ),
        (LAWS.into(), "sorry", WITNESS, "sorry"),
        (LAWS.into(), "by exact sorryAx _ false", WITNESS, "sorry"),
        (
            LAWS.into(),
            PROOF,
            native_witness.as_str(),
            "depends on forbidden axiom",
        ),
        (
            LAWS.into(),
            PROOF,
            "by fail \"witness rejected\"",
            "witness rejected",
        ),
        (
            LAWS.into(),
            "True.intro\naxiom injected : False",
            WITNESS,
            "expected end of input",
        ),
        (
            LAWS.into(),
            "True.intro\ntheorem ZeoProofs.law_bump.property : True := True.intro",
            WITNESS,
            "expected end of input",
        ),
        (
            LAWS.into(),
            "by\n  run_tac do\n    Lean.addDecl (.axiomDecl { name := `injected, levelParams := [], type := Lean.mkConst `False, isUnsafe := false })",
            WITNESS,
            "verification terms cannot run custom elaborators",
        ),
    ] {
        ws.write_file("laws.toml", &laws);
        ws.write_file("proofs/law-bump.lean", term);
        ws.write_file("proofs/law-bump.witness.lean", witness);
        let result = run(&mut verify(&ws, "check", "input.zeo", out), 1);
        failed(&ws, out, &result, message);
    }
    fs::remove_file(ws.join("proofs/law-bump.witness.lean")).unwrap();
    let result = run(&mut verify(&ws, "check", "input.zeo", out), 1);
    failed(&ws, out, &result, "cannot read proof law-bump.witness.lean");
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn rejects_axioms_reachable_only_through_theorem_types() {
    let ws = shared_library_fixture();
    let laws = fs::read_to_string(ws.join("laws.toml")).unwrap();
    ws.write_file(
        "laws.toml",
        &laws.replace(
            "result = ()",
            "let hidden : (2 : Nat) = 2 := (by native_decide); hidden = hidden",
        ),
    );
    let result = run(&mut verify(&ws, "check", "package.toml", "out"), 1);
    failed(&ws, "out", &result, "depends on forbidden axiom");
}

const PARITY: &str = include_str!("../examples/verified-recursion/parity.zeo");
const PARITY_LAWS: &str = include_str!("../examples/verified-recursion/laws.toml");
const PARITY_CERTIFICATE: &str =
    include_str!("../examples/verified-recursion/proofs/law-odd.recursion.lean");
const PARITY_PROPERTY: &str = include_str!("../examples/verified-recursion/proofs/law-odd.lean");
const PARITY_WITNESS: &str =
    include_str!("../examples/verified-recursion/proofs/law-odd.witness.lean");

fn recursion_fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify-recursion");
    ws.write_file("parity.zeo", PARITY);
    ws.write_file("laws.toml", PARITY_LAWS);
    ws.write_file("proofs/law-odd.recursion.lean", PARITY_CERTIFICATE);
    ws.write_file("proofs/law-odd.lean", PARITY_PROPERTY);
    ws.write_file("proofs/law-odd.witness.lean", PARITY_WITNESS);
    ws
}

#[test]
fn recursion_export_records_self_calls_and_rejects_missing_measure_or_unsupported_edges() {
    let ws = recursion_fixture();
    fs::create_dir(ws.join("empty-path")).unwrap();
    run(
        verify(&ws, "export", "parity.zeo", "out").env("PATH", ws.join("empty-path")),
        0,
    );
    let data = report(&ws, "out", "exported");
    let recursion = &data["inputs"]["functions"][0]["recursion"];
    assert_eq!(
        recursion["call_offsets"],
        serde_json::json!([PARITY.find("odd(n - 1)").unwrap()])
    );
    assert!(
        recursion["stack_assumption"]
            .as_str()
            .unwrap()
            .contains("stack")
    );
    assert_eq!(
        data["inputs"]["laws"][0]["recursion_proof"]["theorem"],
        "ZeoProofs.law_odd.recursionValid"
    );

    let no_measure = PARITY_LAWS.split("[law.recursion]").next().unwrap();
    ws.write_file("laws.toml", no_measure);
    let result = run(&mut verify(&ws, "export", "parity.zeo", "out"), 1);
    failed(
        &ws,
        "out",
        &result,
        "direct recursion requires a [law.recursion] measure",
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("parity.zeo:7:13:"));

    ws.write_file("laws.toml", PARITY_LAWS);
    ws.write_file(
        "parity.zeo",
        &format!(
            "{}\nfn hop(x: u8) -> bool {{ return odd(x); }}",
            PARITY.replace("!odd(n - 1)", "!hop(n - 1)")
        ),
    );
    let result = run(&mut verify(&ws, "export", "parity.zeo", "out"), 1);
    failed(
        &ws,
        "out",
        &result,
        "recursive call cycle parity.zeo#odd -> parity.zeo#hop -> parity.zeo#odd",
    );

    ws.write_file(
        "parity.zeo",
        &format!("{PARITY}\nfn hop(x: u8) -> bool {{ return odd(x); }}"),
    );
    ws.write_file(
        "laws.toml",
        &no_measure.replace("function = \"odd\"", "function = \"hop\""),
    );
    let result = run(&mut verify(&ws, "export", "parity.zeo", "out"), 1);
    failed(
        &ws,
        "out",
        &result,
        "calls into recursive functions are unsupported",
    );
}

#[test]
fn checked_native_parity_matches_the_proved_law_on_bounded_inputs() {
    let ws = recursion_fixture();
    let exe = ws.join(format!("parity{}", std::env::consts::EXE_SUFFIX));
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["build", "parity.zeo", "--runtime-checks", "on", "-o"])
            .arg(&exe),
        0,
    );
    run(&mut Command::new(exe), 0);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn audits_recursion_certificate_property_and_witness_and_rejects_missing_certificate() {
    let ws = recursion_fixture();
    run(&mut verify(&ws, "check", "parity.zeo", "out"), 0);
    let data = report(&ws, "out", "verified");
    let audit = data["theorem_axioms"].as_object().unwrap();
    assert_eq!(audit.len(), 3);
    for theorem in ["recursionValid", "property", "hasInput"] {
        assert!(audit[&format!("ZeoProofs.law_odd.{theorem}")].is_array());
    }
    let proof = &data["inputs"]["proofs"][0];
    assert_eq!(proof["filename"], "law-odd.recursion.lean");
    assert_eq!(
        proof["sha256"],
        zeo_build::fingerprint::bytes(PARITY_CERTIFICATE.as_bytes())
    );
    assert_eq!(
        data["dependencies"]["embedded_modules"]["Zeo/Recursion.lean"],
        zeo_build::fingerprint::bytes(include_bytes!("../verification/lean/Zeo/Recursion.lean"))
    );

    fs::remove_file(ws.join("proofs/law-odd.recursion.lean")).unwrap();
    let result = run(&mut verify(&ws, "check", "parity.zeo", "out"), 1);
    failed(
        &ws,
        "out",
        &result,
        "cannot read proof law-odd.recursion.lean",
    );
    assert!(report(&ws, "out", "failed")["manifest_sha256"].is_null());
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn rejects_a_nondecreasing_self_call_and_underflow_in_a_total_law() {
    let ws = recursion_fixture();
    ws.write_file("parity.zeo", &PARITY.replace("odd(n - 1)", "odd(n)"));
    ws.write_file(
        "laws.toml",
        &PARITY_LAWS
            .replace("mode = \"total\"", "mode = \"conditional\"")
            .replace("result = decide (toInt n % 2 = 1)", "True"),
    );
    ws.write_file("proofs/law-odd.lean", "by intro _ _ _ _; trivial");
    ws.write_file(
        "proofs/law-odd.recursion.lean",
        r"
by
  have refutation : ¬ZeoLaws.law_odd.recursionValid := by
    intro valid
    let one := Word.ofInt (IntType.u 8) 1
    have reached := valid one trivial
    change Recursion.Decreases _ _ _ one (.call _ one fun value => .ok (!value)) at reached
    cases reached with
    | call _ smaller _ => exact Nat.lt_irrefl _ smaller
  exact refutation
",
    );
    let result = run(&mut verify(&ws, "check", "parity.zeo", "out"), 1);
    failed(&ws, "out", &result, "Lean Proofs.lean failed");
    let diagnostic = report(&ws, "out", "failed")["failure"].to_string();
    assert!(
        diagnostic.contains("¬ZeoLaws.law_odd.recursionValid"),
        "{diagnostic}"
    );
    assert_eq!(diagnostic.matches("error:").count(), 1, "{diagnostic}");

    ws.write_file(
        "parity.zeo",
        "fn odd(n: u8) -> bool { if n <= 0 { return !odd(n - 1); } return true; }\n\
         fn main() -> i32 { return 0; }",
    );
    let laws = PARITY_LAWS.replace(
        "requires = \"True\"",
        "requires = \"n = Word.ofInt (IntType.u 8) 0\"",
    );
    ws.write_file("laws.toml", &laws);
    ws.write_file(
        "proofs/law-odd.witness.lean",
        "by exact ⟨Word.ofInt (IntType.u 8) 0, rfl⟩",
    );
    ws.write_file(
        "proofs/law-odd.recursion.lean",
        r"
by
  intro n allowed
  change n = Word.ofInt (IntType.u 8) 0 at allowed
  subst n
  exact .failed
",
    );
    ws.write_file(
        "proofs/law-odd.lean",
        r"
by
  have refutation : ¬ZeoLaws.law_odd.property := by
    intro law
    let zero := Word.ofInt (IntType.u 8) 0
    obtain ⟨result, evaluated, _⟩ := law zero rfl
    have failed : Recursion.Evaluates ZeoLaws.law_odd.body (ZeoLaws.law_odd.body zero)
        (.failed .integerOverflow) := .failed
    cases evaluated.deterministic failed
  exact refutation
",
    );
    let result = run(&mut verify(&ws, "check", "parity.zeo", "out"), 1);
    failed(&ws, "out", &result, "Lean Proofs.lean failed");
    let diagnostic = report(&ws, "out", "failed")["failure"].to_string();
    assert!(
        diagnostic.contains("¬ZeoLaws.law_odd.property"),
        "{diagnostic}"
    );
    assert_eq!(diagnostic.matches("error:").count(), 1, "{diagnostic}");

    ws.write_file(
        "laws.toml",
        &laws.replace("mode = \"total\"", "mode = \"conditional\""),
    );
    ws.write_file(
        "proofs/law-odd.lean",
        r"
by
  intro n result allowed evaluated
  change n = Word.ofInt (IntType.u 8) 0 at allowed
  subst n
  have failed : Recursion.Evaluates ZeoLaws.law_odd.body
      (ZeoLaws.law_odd.body (Word.ofInt (IntType.u 8) 0)) (.failed .integerOverflow) := .failed
  cases evaluated.deterministic failed
",
    );
    run(&mut verify(&ws, "check", "parity.zeo", "out"), 0);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn recursive_calls_preserve_argument_callee_and_continuation_failure_order() {
    let ws = Workspace::new("zeo-verify-recursion-order");
    let source = r"
fn route(n: u2, flag: bool) -> bool {
    const divisor: u2 = if flag { 1 } else { 0 };
    if n == 0 { return 1 / divisor == 1; }
    if n == 2 { return route(n - 3, 1 / divisor == 1); }
    const values: [bool; 2] = [route(n - 1, flag), n + 3 == 0];
    return values[0];
}
";
    ws.write_file(
        "ordered.zeo",
        &format!("{source}\nfn main() -> i32 {{ return 0; }}"),
    );
    ws.write_file("laws.toml", r#"
schema = 1
[[law]]
id = "route"
source = "ordered.zeo"
function = "route"
parameters = [{ name = "n", type = "u2" }, { name = "flag", type = "bool" }]
result = "bool"
mode = "conditional"
requires = "n = Word.ofInt (IntType.u 2) 0 ∨ n = Word.ofInt (IntType.u 2) 1 ∨ n = Word.ofInt (IntType.u 2) 2"
ensures = "result = true"
[law.recursion]
measure = "(toInt n).toNat"
"#);
    ws.write_file(
        "proofs/law-route.witness.lean",
        "by exact ⟨(Word.ofInt (IntType.u 2) 0, true), Or.inl rfl⟩",
    );
    ws.write_file("proofs/law-route.recursion.lean", r"
by
  let body := ZeoLaws.law_route.body
  let zero := Word.ofInt (IntType.u 2) 0
  rintro ⟨n, flag⟩ (rfl | rfl | rfl)
  · cases flag
    · exact .failed
    · exact .ok
  · cases flag
    · refine .call (Or.inl rfl) (by decide) ?_
      intro _ evaluated
      have failed : Recursion.Evaluates body (body (zero, false)) (.failed .divisionByZero) := .failed
      cases evaluated.deterministic failed
    · exact .call (Or.inl rfl) (by decide) (fun _ _ => .failed)
  · cases flag <;> exact .failed
");
    ws.write_file("proofs/law-route.lean", r"
by
  let body := ZeoLaws.law_route.body
  let zero := Word.ofInt (IntType.u 2) 0
  rintro ⟨n, flag⟩ result (rfl | rfl | rfl) evaluated
  · cases flag
    · have expected : Recursion.Evaluates body (body (zero, false)) (.failed .divisionByZero) := .failed
      cases evaluated.deterministic expected
    · have expected : Recursion.Evaluates body (body (zero, true)) (.ok true) := .ok
      cases Outcome.ok.inj (evaluated.deterministic expected)
      rfl
  · let one := Word.ofInt (IntType.u 2) 1
    cases flag
    · have expected : Recursion.Evaluates body (body (one, false)) (.failed .divisionByZero) :=
        .callFailed .failed
      cases evaluated.deterministic expected
    · have expected : Recursion.Evaluates body (body (one, true)) (.failed .integerOverflow) :=
        .callOk .ok .failed
      cases evaluated.deterministic expected
  · let two := Word.ofInt (IntType.u 2) 2
    cases flag
    · have expected : Recursion.Evaluates body (body (two, false)) (.failed .integerOverflow) := .failed
      cases evaluated.deterministic expected
    · have expected : Recursion.Evaluates body (body (two, true)) (.failed .integerOverflow) := .failed
      cases evaluated.deterministic expected
");
    run(&mut verify(&ws, "check", "ordered.zeo", "out"), 0);

    for (args, diagnostic) in [
        ("1, false", "division by zero"),
        ("1, true", "integer overflow"),
        ("2, false", "integer overflow"),
    ] {
        ws.write_file(
            "ordered.zeo",
            &format!("{source}\nfn main() -> i32 {{ _ = route({args}); return 0; }}"),
        );
        let exe = ws.join(format!("ordered{}", std::env::consts::EXE_SUFFIX));
        run(
            zeo_bin()
                .current_dir(&ws.0)
                .args(["build", "ordered.zeo", "--runtime-checks", "on", "-o"])
                .arg(&exe),
            0,
        );
        let failed = run(&mut Command::new(exe), 101);
        assert!(String::from_utf8_lossy(&failed.stderr).contains(diagnostic));
    }
}

const COUNT: &str = include_str!("../examples/verified-loops/count.zeo");
const COUNT_LAWS: &str = include_str!("../examples/verified-loops/laws.toml");
const COUNT_CERTIFICATE: &str =
    include_str!("../examples/verified-loops/proofs/law-count.loop.lean");
const COUNT_PROPERTY: &str = include_str!("../examples/verified-loops/proofs/law-count.lean");
const COUNT_WITNESS: &str =
    include_str!("../examples/verified-loops/proofs/law-count.witness.lean");

fn loop_fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify-loop");
    ws.write_file("count.zeo", COUNT);
    ws.write_file("laws.toml", COUNT_LAWS);
    ws.write_file("proofs/law-count.loop.lean", COUNT_CERTIFICATE);
    ws.write_file("proofs/law-count.lean", COUNT_PROPERTY);
    ws.write_file("proofs/law-count.witness.lean", COUNT_WITNESS);
    ws
}

#[test]
fn while_export_requires_evidence_and_rejects_unsupported_control_with_source_locations() {
    let ws = loop_fixture();
    let no_loop_clause = COUNT_LAWS.split("[law.loop]").next().unwrap();
    ws.write_file("laws.toml", no_loop_clause);
    let result = run(&mut verify(&ws, "export", "count.zeo", "out"), 1);
    failed(
        &ws,
        "out",
        &result,
        "requires a [law.loop] invariant and measure",
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("count.zeo:3:"));

    ws.write_file("laws.toml", COUNT_LAWS);
    run(&mut verify(&ws, "export", "count.zeo", "out"), 0);
    let data = report(&ws, "out", "exported");
    let model = &data["inputs"]["functions"][0]["while_loop"];
    assert_eq!(model["header_slots"][2]["lean_name"], "slot_2");
    assert_eq!(model["header_slots"][2]["ty"]["zeo"], "u8");
    assert_eq!(
        data["inputs"]["laws"][0]["loop_proof"]["theorem"],
        "ZeoProofs.law_count.loopValid"
    );
    for (jump, message) in [
        ("break;", "break and continue are unsupported"),
        ("continue;", "break and continue are unsupported"),
        ("while index < stop { index += 1; }", "one top-level while"),
    ] {
        ws.write_file("count.zeo", &COUNT.replace("index += 1;", jump));
        let result = run(&mut verify(&ws, "export", "count.zeo", "out"), 1);
        failed(&ws, "out", &result, message);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("count.zeo:7:"), "{stderr}");
    }
}

#[test]
fn loop_diagnostics_retain_declaration_fallback_and_complete_cycles() {
    let ws = loop_fixture();
    for (statement, message) in [
        ("for n in 0..2 { _ = n; }", "for loops are unsupported"),
        ("while false {}", "one top-level while"),
        ("unsafe {}", "unsafe blocks are unsupported"),
    ] {
        ws.write_file("count.zeo", &COUNT.replace("index += 1;", statement));
        let result = run(&mut verify(&ws, "export", "count.zeo", "out"), 1);
        failed(&ws, "out", &result, message);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("count.zeo:1:") || stderr.contains("count.zeo:7:"),
            "{stderr}"
        );
    }
    for (callee, body, message) in [
        (
            "count",
            "",
            "calls to functions with loops are unsupported: count.zeo#count",
        ),
        (
            "hop",
            "return count(x, y);",
            "recursive call cycle count.zeo#count -> count.zeo#hop -> count.zeo#count",
        ),
        (
            "hop",
            "while false {} return x;",
            "calls to functions with loops are unsupported: count.zeo#hop",
        ),
    ] {
        let mut source = COUNT.replace("index += 1;", &format!("return {callee}(limit, stop);"));
        if !body.is_empty() {
            use std::fmt::Write as _;
            writeln!(source, "\nfn hop(x: u8, y: u8) -> u8 {{ {body} }}").unwrap();
        }
        ws.write_file("count.zeo", &source);
        let result = run(&mut verify(&ws, "export", "count.zeo", "out"), 1);
        failed(&ws, "out", &result, message);
    }
}

#[test]
fn checked_native_count_matches_proved_boundary_results() {
    let ws = loop_fixture();
    let exe = ws.join(format!("count{}", std::env::consts::EXE_SUFFIX));
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["build", "count.zeo", "--runtime-checks", "on", "-o"])
            .arg(&exe),
        0,
    );
    run(&mut Command::new(exe), 0);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn audits_loop_certificate_property_and_witness_and_invalidates_stale_evidence() {
    let ws = loop_fixture();
    run(&mut verify(&ws, "check", "count.zeo", "out"), 0);
    let data = report(&ws, "out", "verified");
    let audit = data["theorem_axioms"].as_object().unwrap();
    let theorems = [
        "ZeoProofs.law_count.loopValid",
        "ZeoProofs.law_count.property",
        "ZeoProofs.law_count.hasInput",
    ];
    assert_eq!(audit.len(), theorems.len());
    for theorem in theorems {
        assert!(audit[theorem].is_array(), "{audit:?}");
    }
    let proof = &data["inputs"]["proofs"][0];
    assert_eq!(proof["filename"], "law-count.loop.lean");
    assert_eq!(
        proof["sha256"],
        zeo_build::fingerprint::bytes(COUNT_CERTIFICATE.as_bytes())
    );

    ws.write_file(
        "laws.toml",
        &COUNT_LAWS.replace(
            "(toInt limit - toInt state.slot_2).toNat",
            "(fun (_ : (2 : Nat) = 2) => (toInt limit - toInt state.slot_2).toNat) (by native_decide)",
        ),
    );
    let result = run(&mut verify(&ws, "check", "count.zeo", "out"), 1);
    failed(&ws, "out", &result, "depends on forbidden axiom");

    ws.write_file("laws.toml", COUNT_LAWS);
    fs::remove_file(ws.join("proofs/law-count.loop.lean")).unwrap();
    let result = run(&mut verify(&ws, "check", "count.zeo", "out"), 1);
    failed(&ws, "out", &result, "cannot read proof law-count.loop.lean");
    assert!(report(&ws, "out", "failed")["manifest_sha256"].is_null());
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn rejects_provably_broken_loop_invariant_and_nondecreasing_edge() {
    let ws = loop_fixture();
    let count = COUNT.split("fn main()").next().unwrap().replace("u8", "u2")
        + "fn main() -> i32 { return 0; }";
    let stuttering = count.replace("index += 1;", "index += 0;");
    let laws = COUNT_LAWS
        .replace("u8", "u2")
        .replace("total", "conditional")
        .replace("toInt result = min (toInt limit) (toInt stop)", "True");
    ws.write_file(
        "proofs/law-count.lean",
        "by rintro _ _ _ _; exact True.intro",
    );
    ws.write_file(
        "proofs/law-count.witness.lean",
        &COUNT_WITNESS.replace("u 8", "u 2"),
    );
    for (source, laws, successor, contradiction) in [
        (
            count.as_str(),
            laws.replace("toInt state.slot_2 ≤ toInt limit", "toInt state.slot_2 = 0"),
            "one",
            "have : (1 : Int) = 0 := preserved.2.2.1\n    omega",
        ),
        (
            stuttering.as_str(),
            laws.clone(),
            "zero",
            "exact Nat.lt_irrefl _ smaller",
        ),
    ] {
        ws.write_file("count.zeo", source);
        ws.write_file("laws.toml", &laws);
        ws.write_file(
            "proofs/law-count.loop.lean",
            &format!(
                r"
by
  have refutation : ¬ZeoLaws.law_count.loopValid := by
    intro valid
    let zero := Word.ofInt (IntType.u 2) 0
    let one := Word.ofInt (IntType.u 2) 1
    let two := Word.ofInt (IntType.u 2) 2
    have entered : ZeoLaws.law_count.invariant two two ⟨two, two, zero⟩ :=
      valid.entry (two, two) ⟨two, two, zero⟩ trivial rfl
    have edge : ZeoLaws.law_count.plan.advance ⟨two, two, zero⟩ = .inl ⟨two, two, {successor}⟩ := rfl
    obtain ⟨preserved, smaller⟩ := valid.backEdge (two, two) _ _ trivial entered edge
    {contradiction}
  exact refutation
"
            ),
        );
        let result = run(&mut verify(&ws, "check", "count.zeo", "out"), 1);
        failed(&ws, "out", &result, "Lean Proofs.lean failed");
        let diagnostic = report(&ws, "out", "failed")["failure"].to_string();
        assert!(
            diagnostic.contains("¬ZeoLaws.law_count.loopValid"),
            "{diagnostic}"
        );
        assert_eq!(diagnostic.matches("error:").count(), 1, "{diagnostic}");
    }
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn overflowing_loop_step_has_a_checked_failure_that_refutes_totality() {
    let ws = loop_fixture();
    ws.write_file(
        "count.zeo",
        r"
fn count(limit: u2, stop: u2) -> u2 {
    _ = stop;
    var index: u2 = 3;
    while index == limit { index += 1; }
    return index;
}

fn main() -> i32 {
    _ = count(3, 0);
    return 0;
}
",
    );
    ws.write_file(
        "laws.toml",
        r#"
schema = 1
[[law]]
id = "count"
source = "count.zeo"
function = "count"
parameters = [{ name = "limit", type = "u2" }, { name = "stop", type = "u2" }]
result = "u2"
mode = "total"
requires = "limit = Word.ofInt (IntType.u 2) 3 ∧ stop = Word.ofInt (IntType.u 2) 0"
ensures = "True"
[law.loop]
invariant = "state.slot_0 = limit ∧ state.slot_1 = stop ∧ state.slot_2 = Word.ofInt (IntType.u 2) 3"
measure = "0"
"#,
    );
    ws.write_file(
        "proofs/law-count.witness.lean",
        "⟨(Word.ofInt (IntType.u 2) 3, Word.ofInt (IntType.u 2) 0), rfl, rfl⟩",
    );
    ws.write_file(
        "proofs/law-count.loop.lean",
        r"
by
  constructor
  · rintro ⟨limit, stop⟩ state _ entered
    have start : ZeoLaws.law_count.plan.start (limit, stop) =
        .ok (.inr ⟨limit, stop, Word.ofInt (IntType.u 2) 3⟩) := rfl
    rw [start] at entered
    cases entered
    exact ⟨rfl, rfl, rfl⟩
  · rintro ⟨limit, stop⟩ ⟨bound, cutoff, index⟩ next allowed inv edge
    change limit = Word.ofInt (IntType.u 2) 3 ∧ stop = Word.ofInt (IntType.u 2) 0 at allowed
    change bound = limit ∧ cutoff = stop ∧ index = Word.ofInt (IntType.u 2) 3 at inv
    obtain ⟨rfl, rfl, rfl⟩ := inv
    obtain ⟨rfl, rfl⟩ := allowed
    change Sum.inr (Outcome.failed .integerOverflow) = Sum.inl next at edge
    cases edge
",
    );
    ws.write_file(
        "proofs/law-count.lean",
        r"
by
  have refutation : ¬ZeoLaws.law_count.property := by
    intro total
    let max := Word.ofInt (IntType.u 2) 3
    let zero := Word.ofInt (IntType.u 2) 0
    let plan := ZeoLaws.law_count.plan
    have step : plan.advance ⟨max, zero, max⟩ = .inr (.failed .integerOverflow) := rfl
    have failed : plan.runs (max, zero) (.failed .integerOverflow) := Loop.Evaluates.done step
    obtain ⟨result, ran, _⟩ := total (max, zero) ⟨rfl, rfl⟩
    cases plan.deterministic failed ran
  exact refutation
",
    );
    let result = run(&mut verify(&ws, "check", "count.zeo", "out"), 1);
    failed(&ws, "out", &result, "Lean Proofs.lean failed");
    let diagnostic = report(&ws, "out", "failed")["failure"].to_string();
    assert!(
        diagnostic.contains("¬ZeoLaws.law_count.property"),
        "{diagnostic}"
    );
    assert_eq!(diagnostic.matches("error:").count(), 1, "{diagnostic}");

    ws.write_file(
        "laws.toml",
        &fs::read_to_string(ws.join("laws.toml"))
            .unwrap()
            .replace("total", "conditional"),
    );
    ws.write_file(
        "proofs/law-count.lean",
        r"
by
  rintro ⟨limit, stop⟩ result ⟨rfl, rfl⟩ ran
  let plan := ZeoLaws.law_count.plan
  let max := Word.ofInt (IntType.u 2) 3
  let zero := Word.ofInt (IntType.u 2) 0
  have step : plan.advance ⟨max, zero, max⟩ = .inr (.failed .integerOverflow) := rfl
  have failed : plan.runs (max, zero) (.failed .integerOverflow) := Loop.Evaluates.done step
  cases plan.deterministic failed ran
",
    );
    run(&mut verify(&ws, "check", "count.zeo", "out"), 0);
    report(&ws, "out", "verified");

    let exe = ws.join(format!("count{}", std::env::consts::EXE_SUFFIX));
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["build", "count.zeo", "--runtime-checks", "on", "-o"])
            .arg(&exe),
        0,
    );
    let failed_native = run(&mut Command::new(exe), 101);
    assert!(String::from_utf8_lossy(&failed_native.stderr).contains("integer overflow"));
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn loop_guard_can_initialize_storage_used_after_a_false_test() {
    let ws = loop_fixture();
    ws.write_file(
        "count.zeo",
        r"
fn count() -> bool {
    var carried: bool;
    var flag: bool = false;
    while if true { carried = flag; !flag } else { carried = false; false } {
        flag = true;
    }
    return carried;
}
fn main() -> i32 { if count() { return 0; } return 1; }
",
    );
    ws.write_file(
        "laws.toml",
        r#"
schema = 1
[[law]]
id = "count"
source = "count.zeo"
function = "count"
parameters = []
result = "bool"
mode = "total"
requires = "True"
ensures = "result = true"
[law.loop]
invariant = "True"
measure = "if state.slot_1 then 0 else 1"
"#,
    );
    ws.write_file("proofs/law-count.witness.lean", "trivial");
    ws.write_file(
        "proofs/law-count.loop.lean",
        r"
by
  let plan := ZeoLaws.law_count.plan
  constructor
  · intros; trivial
  · rintro ⟨⟩ ⟨flag⟩ next _ _ edge
    cases flag
    · change Sum.inl ⟨true⟩ = Sum.inl next at edge
      cases edge
      exact ⟨trivial, by decide⟩
    · change Sum.inr (Outcome.ok true) = Sum.inl next at edge
      cases edge
",
    );
    ws.write_file(
        "proofs/law-count.lean",
        r"
by
  rintro ⟨⟩ _
  exact ⟨true, Loop.Evaluates.again rfl (Loop.Evaluates.done rfl), rfl⟩
",
    );
    run(&mut verify(&ws, "check", "count.zeo", "out"), 0);
    let data = report(&ws, "out", "verified");
    let model = &data["inputs"]["functions"][0]["while_loop"];
    assert_eq!(model["header_slots"].as_array().unwrap().len(), 1);
    assert_eq!(model["exit_slots"].as_array().unwrap().len(), 2);

    let exe = ws.join(format!("count{}", std::env::consts::EXE_SUFFIX));
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["build", "count.zeo", "--runtime-checks", "on", "-o"])
            .arg(&exe),
        0,
    );
    run(&mut Command::new(exe), 0);
}

const SEARCH: &str = include_str!("../examples/verified-sequences/search.zeo");
const SEARCH_LAWS: &str = include_str!("../examples/verified-sequences/laws.toml");
const BORROW_UPDATE: &str = include_str!("../examples/verified-borrows/update.zeo");
const BORROW_LAWS: &str = include_str!("../examples/verified-borrows/laws.toml");

#[test]
fn borrowed_update_exports_without_lean_and_runs_with_checks() {
    let ws = Workspace::new("zeo-verify-borrow");
    ws.write_file("update.zeo", BORROW_UPDATE);
    ws.write_file("laws.toml", BORROW_LAWS);
    fs::create_dir(ws.join("empty-path")).unwrap();
    run(
        verify(&ws, "export", "update.zeo", "out").env("PATH", ws.join("empty-path")),
        0,
    );
    let data = report(&ws, "out", "exported");
    let loans = data["inputs"]["functions"][0]["local_borrows"]
        .as_array()
        .unwrap();
    assert_eq!(loans.len(), 4);
    assert!(loans.iter().all(|loan| loan["owner"] == loans[0]["owner"]));
    assert_eq!(loans[0]["exclusive"], true);
    assert_eq!(loans[1]["exclusive"], true);
    assert_eq!(loans[1]["from"], loans[0]["binding"]);
    assert_eq!(loans[2]["exclusive"], false);
    assert_eq!(loans[3]["exclusive"], false);
    assert_eq!(loans[3]["from"], loans[2]["binding"]);
    let translation = &data["inputs"]["translation_validation"];
    assert_eq!(translation["covered"], serde_json::json!([]));
    assert!(
        translation["uncovered"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("local borrow")
    );
    sequence_native(&ws, "update.zeo", 0);

    let implementation = BORROW_UPDATE.split_once("\nfn main()").unwrap().0;
    for (index, expected) in [(2, "array index out of bounds"), (0, "integer overflow")] {
        ws.write_file(
            "update.zeo",
            &format!("{implementation}\nfn main() -> i32 {{ _ = update([255, 42], {index}, 1, 7); return 0; }}"),
        );
        let result = sequence_native(&ws, "update.zeo", 101);
        assert!(String::from_utf8_lossy(&result.stderr).contains(expected));
    }
}

#[test]
fn borrowed_verification_rejects_invalid_loans_and_unmodeled_effects() {
    let ws = Workspace::new("zeo-verify-borrow-reject");
    ws.write_file(
        "laws.toml",
        r#"
schema = 1
[[law]]
id = "borrow"
source = "input.zeo"
function = "borrow"
parameters = []
result = "u8"
mode = "total"
requires = "True"
ensures = "True"
"#,
    );
    for (body, reason) in [
        (
            "var cell: u8 = 0; const a = &mut cell; const b = &cell; *a = 1; return *b;",
            "live borrow",
        ),
        (
            "var cell: u8 = 0; const a = &mut cell; const b = move a; *a = 1; return *b;",
            "moved value",
        ),
        (
            "var cell: u8 = 0; var loan = &cell; { var inner: u8 = 1; loan = &inner; } return *loan;",
            "outlive",
        ),
        (
            "var heap = intrinsic.mem.heap(); intrinsic.mem.end(move heap); intrinsic.mem.end(move heap); return 0;",
            "moved value",
        ),
    ] {
        ws.source(&format!(
            "use intrinsic; fn borrow() -> u8 {{ {body} }} fn main() -> i32 {{ return 0; }}"
        ));
        let diagnosis = run(zeo_bin().current_dir(&ws.0).args(["check", "input.zeo"]), 1);
        let stderr = String::from_utf8_lossy(&diagnosis.stderr);
        assert!(stderr.contains(reason), "expected {reason:?}: {stderr}");
        let result = run(&mut verify(&ws, "export", "input.zeo", "out"), 1);
        failed(&ws, "out", &result, reason);
    }
    for (source, reason) in [
        (
            "use intrinsic; fn borrow() -> u8 { unsafe { _ = intrinsic.mem.raw_ptr_null(u8); } return 0; }",
            "unsafe blocks",
        ),
        ("extern C fn borrow() -> u8;", "foreign function boundaries"),
        (
            "fn borrow() -> u8 { var cell: u8 = 0; const a = &mut cell; const b = &mut *a; *b = 1; return cell; }",
            "named owned binding",
        ),
    ] {
        ws.source(&format!("{source} fn main() -> i32 {{ return 0; }}"));
        run(zeo_bin().current_dir(&ws.0).args(["check", "input.zeo"]), 0);
        let result = run(&mut verify(&ws, "export", "input.zeo", "out"), 1);
        failed(&ws, "out", &result, reason);
    }
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn audits_borrowed_frame_law_and_checked_failures() {
    let ws = Workspace::new("zeo-verify-borrow-proof");
    let mut source = BORROW_UPDATE.to_owned();
    let mut laws = BORROW_LAWS.to_owned();
    for (name, index, failure) in [
        ("bounds", 2, "arrayIndexOutOfBounds"),
        ("overflow", 0, "integerOverflow"),
    ] {
        writeln!(
            source,
            "fn {name}() -> Snapshot {{ return update([255, 42], {index}, 1, 7); }}"
        )
        .unwrap();
        write!(
            laws,
            r#"
[[law]]
id = "{name}"
source = "update.zeo"
function = "{name}"
parameters = []
result = "update.zeo#Snapshot"
mode = "conditional"
requires = "True"
ensures = "False"
"#
        )
        .unwrap();
        ws.write_file(format!("proofs/law-{name}.witness.lean"), "True.intro");
        ws.write_file(
            format!("proofs/law-{name}.lean"),
            &format!(
                "by
  rintro ⟨⟩ out _ completed
  change ZeoLaws.law_{name}.run () = .ok out at completed
  have trapped : ZeoLaws.law_{name}.run () = .failed .{failure} := rfl
  rw [trapped] at completed
  cases completed"
            ),
        );
    }
    ws.write_file("update.zeo", &source);
    ws.write_file("laws.toml", &laws);
    ws.write_file(
        "proofs/law-update.lean",
        include_str!("../examples/verified-borrows/proofs/law-update.lean"),
    );
    ws.write_file(
        "proofs/law-update.witness.lean",
        include_str!("../examples/verified-borrows/proofs/law-update.witness.lean"),
    );
    run(&mut verify(&ws, "check", "update.zeo", "out"), 0);
    let evidence = report(&ws, "out", "verified");
    assert_eq!(
        evidence["dependencies"]["embedded_modules"]["Zeo/Memory.lean"],
        zeo_build::fingerprint::bytes(include_bytes!("../verification/lean/Zeo/Memory.lean"))
    );
    assert_eq!(
        evidence["translation_theorem_axioms"],
        serde_json::json!({})
    );
    for law in ["update", "bounds", "overflow"] {
        for theorem in ["property", "hasInput"] {
            assert!(
                evidence["theorem_axioms"][format!("ZeoProofs.law_{law}.{theorem}")].is_array()
            );
        }
    }
}

fn sequence_native(ws: &Workspace, filename: &str, expected: i32) -> Output {
    let exe = ws.join(format!("sequence{}", std::env::consts::EXE_SUFFIX));
    run(
        zeo_bin()
            .current_dir(&ws.0)
            .args(["build", filename, "--runtime-checks", "on", "-o"])
            .arg(&exe),
        0,
    );
    run(&mut Command::new(exe), expected)
}

#[test]
fn sequence_search_native_and_export_agree_on_the_signature() {
    let ws = Workspace::new("zeo-verify-search");
    ws.write_file("search.zeo", SEARCH);
    ws.write_file("laws.toml", SEARCH_LAWS);
    run(&mut verify(&ws, "export", "search.zeo", "out"), 0);
    let data = report(&ws, "out", "exported");
    let function = &data["inputs"]["functions"][0];
    assert_eq!(function["parameters"][0]["ty"]["zeo"], "Slice<u8>");
    assert_eq!(function["result"]["zeo"], "Option<usize>");
    let types = data["inputs"]["types"].as_array().unwrap();
    let shape = &types
        .iter()
        .find(|ty| ty["ty"]["zeo"] == "Slice<u8>")
        .unwrap()["shape"];
    assert_eq!(shape["kind"], "read_only_slice");
    assert!(
        shape["input_assumption"]
            .as_str()
            .unwrap()
            .contains("live and unchanged")
    );
    assert_eq!(
        function["while_loop"]["header_slots"][3]["ty"]["zeo"],
        "usize"
    );
    ws.write_file("laws.toml", &SEARCH_LAWS.replace("Slice<u8>", "Slice<u16>"));
    let wrong = run(&mut verify(&ws, "export", "search.zeo", "out"), 1);
    failed(&ws, "out", &wrong, "has checked type");
    sequence_native(&ws, "search.zeo", 0);
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn verifies_total_first_match_and_audits_sequence_inputs() {
    let ws = Workspace::new("zeo-verify-search");
    ws.write_file("search.zeo", SEARCH);
    ws.write_file("laws.toml", SEARCH_LAWS);
    for (name, proof) in [
        (
            "law-search.lean",
            include_str!("../examples/verified-sequences/proofs/law-search.lean"),
        ),
        (
            "law-search.loop.lean",
            include_str!("../examples/verified-sequences/proofs/law-search.loop.lean"),
        ),
        (
            "law-search.witness.lean",
            include_str!("../examples/verified-sequences/proofs/law-search.witness.lean"),
        ),
    ] {
        ws.write_file(format!("proofs/{name}"), proof);
    }
    run(&mut verify(&ws, "check", "search.zeo", "out"), 0);
    let data = report(&ws, "out", "verified");
    assert_eq!(
        data["dependencies"]["embedded_modules"]["Zeo/Sequence.lean"],
        zeo_build::fingerprint::bytes(include_bytes!("../verification/lean/Zeo/Sequence.lean"))
    );
    for theorem in ["property", "hasInput", "loopValid"] {
        assert!(data["theorem_axioms"][format!("ZeoProofs.law_search.{theorem}")].is_array());
    }
}

const SEQUENCE_LAW: &str = r#"
schema = 1
[[law]]
id = "sequence"
source = "input.zeo"
function = "sequence"
parameters = []
result = "u8"
mode = "total"
requires = "True"
ensures = "toInt result = 17"
"#;

#[test]
fn rejects_unmodeled_slice_provenance_and_mutation() {
    let ws = Workspace::new("zeo-verify-sequence-reject");
    ws.write_file("laws.toml", SEQUENCE_LAW);
    for (body, reason) in [
        (
            "const view = intrinsic.mem.slice_from_array(&STATIC_VALUES); return view[0];",
            "direct shared borrow",
        ),
        (
            "var values: [u8; 2] = [1; 2]; const view = intrinsic.mem.slice_mut_from_array(&mut values); return view[0];",
            "unsupported type",
        ),
        (
            "var values: [u8; 2] = [1; 2]; { const view = intrinsic.mem.slice_from_array(&values); _ = view[0]; } values[0] = 2; return values[0];",
            "backing array must remain unchanged",
        ),
        (
            "const values: [u8; 2] = [1; 2]; const alias = &values; const view = intrinsic.mem.slice_from_array(alias); return view[0];",
            "direct shared borrow",
        ),
    ] {
        ws.source(&format!(
            "use intrinsic; static STATIC_VALUES: [u8; 2] = [1, 2]; fn sequence() -> u8 {{ {body} }} fn main() -> i32 {{ return 0; }}"
        ));
        run(zeo_bin().current_dir(&ws.0).args(["check", "input.zeo"]), 0);
        let result = run(&mut verify(&ws, "export", "input.zeo", "out"), 1);
        failed(&ws, "out", &result, reason);
        assert!(String::from_utf8_lossy(&result.stderr).contains("input.zeo:1:"));
    }
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn verifies_owned_updates_and_refutes_out_of_range_total_laws() {
    let ws = Workspace::new("zeo-verify-sequence-bounds");
    ws.write_file("laws.toml", SEQUENCE_LAW);
    ws.write_file("proofs/law-sequence.witness.lean", "True.intro");
    let source = |body, main| {
        format!("use intrinsic; fn sequence() -> u8 {{ {body} }} fn main() -> i32 {{ {main} }}")
    };
    ws.source(&source(
        "const initial: [u8; 3] = [8, 10, 12]; var copy = initial; copy[1] += 7; const view = intrinsic.mem.slice_from_array(&initial); const middle = intrinsic.mem.subslice(view, 1, 2); return copy[1] + middle[0] - 10;",
        "if sequence() == 17 { return 0; } return 2;",
    ));
    ws.write_file(
        "proofs/law-sequence.lean",
        "by rintro ⟨⟩ _; exact ⟨Word.ofInt _ 17, rfl, rfl⟩",
    );
    run(&mut verify(&ws, "check", "input.zeo", "out"), 0);
    report(&ws, "out", "verified");
    sequence_native(&ws, "input.zeo", 0);

    ws.source("fn rewrite(a: [u8; 3]) -> [u8; 3] { var copy = a; copy[1] = 17; return copy; } fn main() -> i32 { return 0; }");
    ws.write_file(
        "laws.toml",
        r#"
schema = 1
[[law]]
id = "sequence"
source = "input.zeo"
function = "rewrite"
parameters = [{ name = "a", type = "[u8; 3]" }]
result = "[u8; 3]"
mode = "total"
requires = "True"
ensures = "result.items = a.items.set 1 (Word.ofInt _ 17)"
"#,
    );
    ws.write_file(
        "proofs/law-sequence.witness.lean",
        "⟨FixedArray.replicate (Word.ofInt _ 0) 3, trivial⟩",
    );
    ws.write_file(
        "proofs/law-sequence.lean",
        "by intro a _; exact ⟨⟨a.items.set 1 (Word.ofInt _ 17), by simp [a.size_eq]⟩, rfl, rfl⟩",
    );
    run(&mut verify(&ws, "check", "input.zeo", "out"), 0);
    let data = report(&ws, "out", "verified");
    assert_eq!(data["inputs"]["functions"][0]["result"]["zeo"], "[u8; 3]");

    ws.write_file("laws.toml", SEQUENCE_LAW);
    ws.write_file("proofs/law-sequence.witness.lean", "True.intro");

    for (body, failure, panic) in [
        (
            "var values: [u8; 2] = [1; 2]; const index: i16 = -1; values[index] = 17; return values[0];",
            "arrayIndexOutOfBounds",
            "array index out of bounds",
        ),
        (
            "const values: [u8; 0] = []; const index: u128 = 0; return values[index];",
            "arrayIndexOutOfBounds",
            "array index out of bounds",
        ),
        (
            "const values: [u8; 2] = [1; 2]; const view = intrinsic.mem.slice_from_array(&values); return intrinsic.mem.subslice(view, 2, 0)[0];",
            "sliceIndexOutOfBounds",
            "slice index out of bounds",
        ),
        (
            "const values: [u8; 2] = [1; 2]; const view = intrinsic.mem.slice_from_array(&values); return intrinsic.mem.subslice(view, 1, 2)[0];",
            "subsliceOutOfBounds",
            "subslice out of bounds",
        ),
    ] {
        ws.source(&source(body, "_ = sequence(); return 0;"));
        ws.write_file(
            "proofs/law-sequence.lean",
            &format!(
                r"
by
  have refutation : ¬ZeoLaws.law_sequence.property := by
    intro total
    obtain ⟨result, returned, _⟩ := total () trivial
    change Outcome.failed .{failure} = .ok result at returned
    cases returned
  exact refutation
"
            ),
        );
        let result = run(&mut verify(&ws, "check", "input.zeo", "out"), 1);
        failed(&ws, "out", &result, "Lean Proofs.lean failed");
        let diagnostic = report(&ws, "out", "failed")["failure"].to_string();
        assert!(
            diagnostic.contains("¬ZeoLaws.law_sequence.property"),
            "{diagnostic}"
        );
        assert_eq!(diagnostic.matches("error:").count(), 1, "{diagnostic}");
        let native = sequence_native(&ws, "input.zeo", 101);
        assert!(String::from_utf8_lossy(&native.stderr).contains(panic));
    }
}

fn large_array_fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify-large-array");
    let mut source = String::new();
    for length in [256, 2048] {
        let items = vec!["17"; length].join(", ");
        writeln!(
            source,
            "fn literal_{length}() -> u8 {{ const a: [u8; {length}] = [{items}]; return a[0]; }}"
        )
        .unwrap();
    }
    source.push_str(
        "struct Record { a: [u8; 2], }\n\
         fn make() -> Record { return Record { a: [17, 18] }; }\n\
         fn read_field() -> u8 { return make().a[0]; }\n",
    );
    let mut items = ["0"; 32];
    items[15] = "if true { n = 17; n } else { 0 }";
    items[16] = "if true { n += 1; n } else { 0 }";
    writeln!(
        source,
        "fn ordered() -> u8 {{\n\
         var n: u8 = 0; const a: [u8; 32] = [{}];\n\
         if a[15] == 17 && a[16] == 18 && n == 18 {{ return 17; }} return 0;\n}}",
        items.join(", ")
    )
    .unwrap();
    items[15] = "if true { i += 1; 0 } else { 0 }";
    items[16] = "backing[i]";
    items[17] = "if true { return 17; } else { 0 }";
    writeln!(
        source,
        "fn first_failure() -> u8 {{\n\
         var i: usize = 0; const backing: [u8; 1] = [7];\n\
         const a: [u8; 32] = [{}]; return a[0];\n}}",
        items.join(", ")
    )
    .unwrap();
    source.push_str(
        "fn main() -> i32 {\n\
         if literal_256() == 17 && literal_2048() == 17 && read_field() == 17 && ordered() == 17 {\n\
         return 0; } return 1;\n}\n",
    );
    write_array_fixture(
        &ws,
        &source,
        &[
            "literal_256",
            "literal_2048",
            "read_field",
            "ordered",
            "first_failure",
        ],
    );
    ws
}

fn write_array_fixture(ws: &Workspace, source: &str, roots: &[&str]) {
    ws.source(source);
    let failure_source = format!(
        "{}fn main() -> i32 {{ _ = first_failure(); return 0; }}",
        source.split("fn main()").next().unwrap()
    );
    ws.write_file("failure.zeo", &failure_source);

    let mut laws = String::from("schema = 1\n");
    for &name in roots {
        let failure = name == "first_failure";
        let mode = if failure { "conditional" } else { "total" };
        writeln!(
            laws,
            r#"
[[law]]
id = "{name}"
source = "input.zeo"
function = "{name}"
parameters = []
result = "u8"
mode = "{mode}"
requires = "True"
ensures = "toInt result = 17"
"#
        )
        .unwrap();
        let property = if failure {
            "by\n  rintro ⟨⟩ result _ returned\n  change Outcome.failed .arrayIndexOutOfBounds = .ok result at returned\n  cases returned"
        } else {
            "by rintro ⟨⟩ _; exact ⟨Word.ofInt _ 17, rfl, rfl⟩"
        };
        ws.write_file(format!("proofs/law-{name}.lean"), property);
        ws.write_file(format!("proofs/law-{name}.witness.lean"), "True.intro");
    }
    ws.write_file("laws.toml", &laws);
}

#[test]
fn exports_large_array_literals_with_checked_native_parity() {
    let ws = large_array_fixture();
    run(&mut verify(&ws, "export", "input.zeo", "out"), 0);
    assert_eq!(
        report(&ws, "out", "exported")["inputs"]["laws"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    sequence_native(&ws, "input.zeo", 0);
    let failure = sequence_native(&ws, "failure.zeo", 101);
    assert!(String::from_utf8_lossy(&failure.stderr).contains("array index out of bounds"));
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn checks_large_array_literals_with_pinned_lean() {
    let ws = large_array_fixture();
    run(&mut verify(&ws, "check", "input.zeo", "out"), 0);
    assert_eq!(
        report(&ws, "out", "verified")["theorem_axioms"]
            .as_object()
            .unwrap()
            .len(),
        10
    );
}

fn nested_array_fixture() -> Workspace {
    let ws = Workspace::new("zeo-verify-nested-array");
    let row = format!("[{}]", ["17"; 16].join(", "));
    let plane = format!("[{}]", [row.as_str(); 16].join(", "));
    let mut source = String::new();
    for depth in [2, 8] {
        let cube = vec![plane.as_str(); depth].join(", ");
        writeln!(
            source,
            "fn cube_{depth}() -> u8 {{\n\
             const a: [[[u8; 16]; 16]; {depth}] = [{cube}];\n\
             const plane = a[0]; const row = plane[0]; return row[0];\n}}"
        )
        .unwrap();
    }
    let call_row = format!("[{}]", ["get()"; 16].join(", "));
    writeln!(
        source,
        "fn get() -> u8 {{ return 17; }}\n\
         fn grid() -> u8 {{ const a: [[u8; 16]; 16] = [{}];\n\
         const row = a[0]; return row[0]; }}",
        [call_row.as_str(); 16].join(", ")
    )
    .unwrap();
    source.push_str(
        r"
fn keep(row: [u8; 2]) -> [u8; 2] { return row; }

fn ordered() -> u8 {
    var n: u8 = 0;
    const a: [[u8; 2]; 2] = [keep([if true { n = 16; n } else { 0 }, n]),
                             [if true { n += 1; n } else { 0 }, n]];
    const left = a[0];
    const right = a[1];
    if left[1] == 16 && right[1] == 17 && n == 17 { return 17; }
    return 0;
}

fn early_return() -> u8 {
    const i: usize = 1;
    const backing: [u8; 1] = [7];
    const a: [[u8; 2]; 2] = [keep([0, if true { return 17; } else { 0 }]),
                             [backing[i], 0]];
    const row = a[0];
    return row[0];
}

fn first_failure() -> u8 {
    var i: usize = 0;
    const backing: [u8; 1] = [7];
    const a: [[u8; 2]; 2] = [keep([if true { i += 1; 0 } else { 0 }, 0]),
                             [backing[i], if true { return 17; } else { 0 }]];
    const row = a[0];
    return row[0];
}

fn main() -> i32 {
    if cube_2() == 17 && cube_8() == 17 && grid() == 17 &&
        ordered() == 17 && early_return() == 17 { return 0; }
    return 1;
}
",
    );
    write_array_fixture(
        &ws,
        &source,
        &[
            "cube_2",
            "cube_8",
            "grid",
            "ordered",
            "early_return",
            "first_failure",
        ],
    );
    ws
}

#[test]
fn exports_nested_array_literals_with_checked_native_parity() {
    let ws = nested_array_fixture();
    run(&mut verify(&ws, "export", "input.zeo", "out"), 0);
    report(&ws, "out", "exported");
    sequence_native(&ws, "input.zeo", 0);
    let failure = sequence_native(&ws, "failure.zeo", 101);
    assert!(String::from_utf8_lossy(&failure.stderr).contains("array index out of bounds"));
}

#[test]
#[ignore = "requires the pinned Lean installation on PATH, run with mise run test:verify-lean"]
fn checks_nested_array_literals_with_pinned_lean() {
    let ws = nested_array_fixture();
    run(&mut verify(&ws, "check", "input.zeo", "out"), 0);
    assert_eq!(
        report(&ws, "out", "verified")["theorem_axioms"]
            .as_object()
            .unwrap()
            .len(),
        12
    );
}
