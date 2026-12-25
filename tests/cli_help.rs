mod common;

fn run(args: &[&str]) -> std::process::Output {
    common::zeo_bin()
        .env_remove("ZEO_OUTPUT")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn lists_current_commands_in_order() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    let names: Vec<_> = common::command_summary_rows(&text)
        .map(|row| row.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(names, common::CLI_COMMAND_NAMES);
}

#[test]
fn reports_version_and_build_identity() {
    let version = run(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        format!("zeo {}", env!("CARGO_PKG_VERSION"))
    );
    let compiler = run(&["--build-info"]);
    assert!(compiler.status.success());
    let server = common::zeo_lsp_bin().arg("--build-info").output().unwrap();
    assert!(server.status.success());
    let compiler = String::from_utf8(compiler.stdout).unwrap();
    let server = String::from_utf8(server.stdout).unwrap();
    let parser = compiler
        .lines()
        .find(|line| line.starts_with("manifest parser: "))
        .unwrap();
    assert_eq!(
        server
            .lines()
            .find(|line| line.starts_with("manifest parser: ")),
        Some(parser)
    );
    let surface = compiler
        .lines()
        .find_map(|line| line.strip_prefix("language surface: "))
        .unwrap();
    assert_eq!(surface.len(), 12);
    assert!(surface.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        server
            .lines()
            .find_map(|line| line.strip_prefix("language surface: ")),
        Some(surface)
    );
    assert!(compiler.contains("executable: "));
    assert!(server.contains("executable: "));
}

#[test]
fn gives_command_options_and_identifies_unknown_commands() {
    for (command, expected) in [
        ("init", "empty"),
        ("check", "native C compiler"),
        ("map", "zeo map [SOURCE_OR_MANIFEST] [OPTIONS]"),
        ("show", "zeo show [SOURCE_OR_MANIFEST] <SYMBOL> [OPTIONS]"),
        ("lint", "--deny-warnings"),
        ("fmt", "--check"),
        ("test", "test_*"),
        ("run", "PROGRAM_ARGS"),
        ("serve", "--shutdown-addr"),
        ("guide", "zeo guide [TOPIC] [--format=human|json]"),
        ("explain", "zeo explain CODE|--list [--format=human|json]"),
        ("env", "Invoke-Expression"),
        ("setup", "--sdk-dir"),
        ("doctor", "receipt"),
        ("component", "WIT_WORLD"),
        ("build", "--profile"),
        ("emit-c", "native C compiler"),
        ("verify", "--proofs"),
        ("lock", "--package-cache"),
        ("fetch", "--package-cache"),
    ] {
        let output = run(&[command, "--help"]);
        assert!(output.status.success(), "{command}");
        assert!(String::from_utf8(output.stdout).unwrap().contains(expected));
    }
    let unknown = run(&["frobnicate"]);
    assert!(!unknown.status.success());
    let error = String::from_utf8(unknown.stderr).unwrap();
    assert!(error.contains("unknown command 'frobnicate'"), "{error}");
    assert!(error.contains("zeo --help"), "{error}");
}

#[test]
fn explain_help_accepts_both_spellings_and_rejects_diagnostic_format() {
    let help = run(&["explain", "--help"]);
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    let short = run(&["explain", "-h"]);
    assert_eq!(short.status, help.status);
    assert_eq!(short.stdout, help.stdout);
    assert!(short.stderr.is_empty());
    for args in [
        &["explain", "--help", "--diagnostic-format=json"][..],
        &["explain", "--diagnostic-format=compact", "-h"],
        &["explain", "-h", "--diagnostic-format", "human"],
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn code_query_help_rejects_explicit_diagnostic_formats() {
    for command in ["map", "show"] {
        let long = run(&[command, "--help"]);
        let short = run(&[command, "-h"]);
        assert!(long.status.success(), "{command}: {long:?}");
        assert_eq!(short.status, long.status);
        assert_eq!(short.stdout, long.stdout);
        assert!(
            long.stderr.is_empty() && short.stderr.is_empty(),
            "{command}"
        );
        for args in [
            &[command, "--help", "--diagnostic-format=json"][..],
            &[command, "--diagnostic-format=compact", "-h"],
            &[command, "-h", "--diagnostic-format", "human"],
        ] {
            let output = run(args);
            assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
            assert!(output.stdout.is_empty(), "{args:?}");
            let error = String::from_utf8(output.stderr).unwrap();
            assert!(
                error.contains("--diagnostic-format is not supported with help"),
                "{error}"
            );
        }
    }
}

#[test]
fn verification_subcommand_help_matches_command_help() {
    let help = run(&["verify", "--help"]);
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    for action in ["export", "check", "suggest"] {
        for flag in ["--help", "-h"] {
            let output = run(&["verify", action, flag]);
            assert!(
                output.status.success(),
                "{action} {flag}: {:?}",
                output.stderr
            );
            assert_eq!(output.stdout, help.stdout, "{action} {flag}");
            assert!(output.stderr.is_empty(), "{action} {flag}");
        }
    }
}

#[test]
fn verification_help_rejects_diagnostic_format_options() {
    for args in [
        &["verify", "export", "--help", "--diagnostic-format=json"][..],
        &["verify", "--diagnostic-format=json", "check", "-h"][..],
        &[
            "verify",
            "suggest",
            "--diagnostic-format",
            "human",
            "--help",
        ][..],
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn verification_help_only_advertises_supported_options() {
    let output = run(&["verify", "--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    let ws = common::Workspace::new("zeo-verify-help-options");
    ws.write_file(
        "input.zeo",
        "fn id(x: i32) -> i32 ensures(result == x) { return x; }\nfn main() -> i32 { return id(0); }\n",
    );
    for (index, (help_token, flag, value)) in [
        ("--platform PLATFORM", "--platform", "host"),
        ("--comptime-steps N", "--comptime-steps", "10"),
        ("--comptime-memory N", "--comptime-memory", "1048576"),
        ("--comptime-ms N", "--comptime-ms", "1000"),
    ]
    .into_iter()
    .enumerate()
    {
        let out_dir = format!("out-{index}");
        let probe = common::zeo_bin()
            .env_remove("ZEO_OUTPUT")
            .current_dir(&ws.0)
            .args([
                "verify",
                "export",
                "input.zeo",
                "--contracts",
                "-o",
                &out_dir,
                flag,
                value,
            ])
            .output()
            .unwrap();
        if help.contains(help_token) {
            assert!(
                probe.status.success(),
                "{help_token} advertised but failed: {}",
                String::from_utf8_lossy(&probe.stderr)
            );
        } else {
            assert_eq!(
                probe.status.code(),
                Some(2),
                "{help_token} omitted from help should be rejected as usage error: {}",
                String::from_utf8_lossy(&probe.stderr)
            );
        }
    }
}

#[test]
fn wasm_subcommand_help_matches_command_help() {
    for command in ["setup", "doctor"] {
        let help = run(&[command, "--help"]);
        for flag in ["--help", "-h"] {
            let output = run(&[command, "wasm", flag]);
            assert!(output.status.success());
            assert_eq!(output.stdout, help.stdout);
            assert!(output.stderr.is_empty());
        }
    }
}

#[test]
fn wasm_doctor_explains_a_missing_explicit_installation() {
    let missing = std::env::temp_dir().join(format!("zeo-missing-wasm-{}", std::process::id()));
    let output = common::zeo_bin()
        .env_remove("ZEO_OUTPUT")
        .args(["doctor", "wasm"])
        .env("ZEO_WASM_TOOLCHAIN_DIR", missing)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("zeo setup wasm"), "{error}");
}
