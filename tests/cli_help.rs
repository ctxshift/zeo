use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_zeo"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn lists_current_commands_and_version() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    for command in [
        "init", "check", "lint", "fmt", "test", "run", "env", "build", "emit-c", "lock",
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
    let server = Command::new(env!("CARGO_BIN_EXE_zeo-lsp"))
        .arg("--build-info")
        .output()
        .unwrap();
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
