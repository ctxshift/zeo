mod common;

use common::{Workspace, zeo_bin};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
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
        6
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
const CHECKER_FIXTURE: &str = r#"
use std::{env, fs, io::{self, Write}, process, thread, time::Duration};
fn main() {
    let exe = env::current_exe().unwrap();
    let root = exe.parent().unwrap().parent().unwrap();
    let mode = fs::read_to_string(root.join("mode")).unwrap();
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
    } else if mode == "incomplete" {
        let index = args.iter().position(|arg| arg == "-o").unwrap();
        fs::write(&args[index + 1], []).unwrap();
    }
}
"#;

fn mock_installation(ws: &Workspace) -> impl AsRef<Path> {
    let source = ws.write_file("checker.rs", CHECKER_FIXTURE);
    ws.write_file("tool/lib/lean/Init.olean", "");
    let bin = ws.join("tool/bin");
    fs::create_dir(&bin).unwrap();
    run(
        Command::new(option_env!("RUSTC").unwrap_or("rustc"))
            .arg(source)
            .arg("-o")
            .arg(bin.join(format!("lean{}", std::env::consts::EXE_SUFFIX))),
        0,
    );
    bin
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
        r#"
manifest-version = 1
[package]
name = "verify-shared"
version = "0.1.0"
source-root = "src"
[targets.lib]
kind = "shared-library"
root-module = "app"
"#,
    );
    ws.write_file(
        "src/app/input.zeo",
        "fn done() -> void {}\nexport C fn answer() -> i32 { return 42; }",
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
        "by\n  intro _ _\n  exact ⟨(), rfl, rfl⟩",
    );
    ws.write_file("proofs/law-done.witness.lean", "trivial");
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
