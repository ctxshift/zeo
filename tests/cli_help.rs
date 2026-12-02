mod common;

fn run(args: &[&str]) -> std::process::Output {
    common::zeo_bin().args(args).output().unwrap()
}

#[test]
fn lists_current_commands_and_version() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    for command in [
        "init", "check", "lint", "fmt", "test", "run", "env", "setup", "doctor", "build", "emit-c",
        "lock",
    ] {
        assert!(text.contains(command), "{text}");
    }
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
        ("lint", "--deny-warnings"),
        ("fmt", "--check"),
        ("test", "test_*"),
        ("run", "PROGRAM_ARGS"),
        ("env", "Invoke-Expression"),
        ("setup", "--sdk-dir"),
        ("doctor", "receipt"),
        ("build", "--profile"),
        ("emit-c", "native C compiler"),
        ("lock", "--package-cache"),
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
        .args(["doctor", "wasm"])
        .env("ZEO_WASM_TOOLCHAIN_DIR", missing)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("zeo setup wasm"), "{error}");
}
