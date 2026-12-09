use crate::common::{self, Workspace};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
#[cfg(windows)]
fn rejects_ambient_msvc_compile_and_link_options() {
    if Path::new(&common::c_compiler())
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase()
        != "cl"
    {
        return;
    }
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 { return 42; }");
    for variable in ["CL", "_CL_", "LINK", "_LINK_"] {
        let output = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .env(variable, "/NOLOGO")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{variable} was accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(&format!("unset {variable}")), "{stderr}");
    }
}

#[test]
fn builds_and_runs_a_minimal_program() {
    let workspace = Workspace::new("zeo-programs");
    let build = workspace.build_program(Path::new("tests/fixtures/minimal.zeo"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = workspace.run_exe();
    assert_eq!(run.code(), Some(42));
}

#[cfg(windows)]
#[test]
fn discovers_and_reuses_msvc_from_an_ordinary_shell() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 { return 42; }");
    let system = std::env::var_os("SystemRoot").expect("SystemRoot");
    let system = PathBuf::from(system);
    let path = std::env::join_paths([
        system.join("System32"),
        system.join("System32/WindowsPowerShell/v1.0"),
    ])
    .unwrap();
    let cache = workspace.0.join("toolchain-cache");
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .env("PATH", &path)
            .env("ZEO_TOOLCHAIN_CACHE_DIR", &cache)
            .env_remove("CC")
            .env_remove("INCLUDE")
            .env_remove("LIB")
            .output()
            .unwrap()
    };
    let first = build();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    let cache_file = cache.join(if cfg!(target_arch = "aarch64") {
        "msvc-arm64.json"
    } else {
        "msvc-x64.json"
    });
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cache_file).unwrap()).unwrap();
    assert!(build().status.success(), "warm cached build failed");
    saved["compiler"] = "C:\\missing\\cl.exe".into();
    std::fs::write(&cache_file, serde_json::to_vec(&saved).unwrap()).unwrap();
    let recovered = build();
    assert!(
        recovered.status.success(),
        "{}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cache_file).unwrap()).unwrap();
    assert_ne!(saved["compiler"], "C:\\missing\\cl.exe");

    let override_build = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(workspace.0.join("override.exe"))
        .env("PATH", &path)
        .env("ZEO_TOOLCHAIN_CACHE_DIR", &cache)
        .env("CC", "missing-zeo-compiler")
        .output()
        .unwrap();
    assert!(!override_build.status.success());
    assert!(
        String::from_utf8_lossy(&override_build.stderr).contains("missing-zeo-compiler"),
        "{}",
        String::from_utf8_lossy(&override_build.stderr)
    );
}

#[test]
fn runs_typed_calls_bindings_and_control_flow() {
    let workspace = Workspace::new("zeo-programs");
    let build = workspace.build_program(Path::new("tests/fixtures/control_flow.zeo"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = workspace.run_exe();
    assert_eq!(run.code(), Some(42));
}

#[test]
fn rejects_typed_and_malformed_counterparts_with_source_locations() {
    for (fixture, expected) in [
        (
            "tests/fixtures/incorrect_type.zeo",
            ":2:12: error: expected i32, found bool",
        ),
        ("tests/fixtures/malformed.zeo", ":3:1: error: expected ';'"),
    ] {
        let workspace = Workspace::new("zeo-programs");
        let build = workspace.build_program(Path::new(fixture));
        assert!(!build.status.success());
        let diagnostic = String::from_utf8_lossy(&build.stderr);
        assert!(
            diagnostic.contains(&format!("{fixture}{expected}")),
            "{diagnostic}"
        );
        assert!(!workspace.executable().exists());
    }
}

#[test]
fn rejects_invalid_programs_before_invoking_the_c_toolchain() {
    let cases = [
        ("fn main() -> bool { return true; }", "entry point must be"),
        ("fn other() -> i32 { return 0; }", "missing entry point"),
        (
            "fn main() -> i32 { if true { return 0; } }",
            "without returning i32",
        ),
        ("fn main() -> i32 { return missing; }", "unknown binding"),
        ("fn main() -> i32 { return missing(); }", "unknown function"),
        (
            "fn main() -> i32 { if 1 { return 0; } return 1; }",
            "expected bool, found i32",
        ),
        (
            "fn main() -> i32 { const x = true; x = false; return 0; }",
            "cannot assign to a const",
        ),
        (
            "fn main() -> i32 { var x = true; x = 1; return 0; }",
            "expected bool, found i32",
        ),
        (
            "fn main() -> i32 { const x = true; const x = false; return 0; }",
            "duplicate binding",
        ),
        (
            "fn main() -> i32 { { const x = 1; } return x; }",
            "unknown binding",
        ),
        (
            "fn main() -> i32 { const x = x; return 0; }",
            "unknown binding",
        ),
        (
            "fn main() -> i32 { break; return 0; }",
            "loop control outside a loop",
        ),
        (
            "fn main() -> i32 { continue; return 0; }",
            "loop control outside a loop",
        ),
        (
            "fn main() -> i32 { return main(true); }",
            "expected 0 arguments, found 1",
        ),
        (
            "fn f(x: bool) -> i32 { return 0; } fn main() -> i32 { return f(1); }",
            "expected bool, found i32",
        ),
        (
            "fn f(x: bool) -> void { x = false; } fn main() -> i32 { return 0; }",
            "cannot assign to a const",
        ),
        (
            "fn main() -> i32 { const main = true; return main(); }",
            "expected a function or callback",
        ),
        (
            "fn main() -> i32 { return 0; } fn main() -> i32 { return 1; }",
            "duplicate function",
        ),
        (
            "fn f(x: bool, x: bool) -> void {} fn main() -> i32 { return 0; }",
            "duplicate binding",
        ),
        (
            "fn main() -> i32 { return 2147483648; }",
            "outside i32 range",
        ),
        (
            "fn main() -> i32 { return -2147483649; }",
            "outside i32 range",
        ),
        (
            "fn main() -> i32 { return 0x_FF; }",
            "malformed integer literal",
        ),
        (
            "fn main() -> i32 { return 1__0; }",
            "malformed integer literal",
        ),
        (
            "fn main() -> i32 { const x = true == false == true; return 0; }",
            "comparisons cannot chain",
        ),
        (
            "fn main() -> i32 { const x = () == (); return 0; }",
            "cannot compare void",
        ),
        (
            "fn main() -> i32 { var x = true; if x = false { return 0; } return 1; }",
            "expected bool, found void",
        ),
        ("fn main() -> i32 { return; }", "expected i32, found void"),
        ("fn main() -> i32 { return 0; /*", "unterminated comment"),
        ("fn main() -> i32 { return 0;", "expected '}'"),
        (
            "fn main() -> i32 { const return = 0; return 0; }",
            "expected identifier",
        ),
        (
            "fn main() -> i32 { var x: i32; return x; }",
            "uninitialized",
        ),
        (
            "fn main() -> i32 { const x: u129 = 1; return 0; }",
            "unsupported type",
        ),
        (
            "fn main() -> i32 { return true + 2; }",
            "integer operands required",
        ),
    ];
    for (source, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(source);
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .env("CC", workspace.0.join("missing-compiler"))
            .env("PATH", "")
            .output()
            .unwrap();
        assert!(!build.status.success());
        let diagnostic = String::from_utf8_lossy(&build.stderr);
        assert!(diagnostic.contains(expected), "{source:?}: {diagnostic}");
        assert!(diagnostic.contains(":1:"), "{diagnostic}");
        assert!(!workspace.executable().exists());
    }
}

#[test]
fn preserves_scopes_literals_and_recursive_calls() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "\u{feff}\n/* café */\nfn main() -> i32 {\n\
        const value = 1;\n\
        { const value = 0x2a; if value != 0b10_1010 { return 2; } }\n\
        if value != 1 || -2147483648 >= 2147483647 { return 3; }\n\
        if 0o52 <= 41 || 43 < 42 || 41 > 42 { return 4; }\n\
        var pending = true; while pending && again(false) { pending = false; }\n\
        finish(); return 42; }\n\
        fn again(stop: bool) -> bool { if stop { return true; } return again(true); }\n\
        fn finish() -> void { () ; return (); }",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn build_failure_preserves_existing_output() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 { return 0; }");
    crate::common::write_source(workspace.executable(), "existing output").unwrap();
    let build = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", workspace.0.join("missing-compiler"))
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(!build.status.success());
    let diagnostic = String::from_utf8_lossy(&build.stderr);
    assert!(diagnostic.contains("cannot run C compiler"), "{diagnostic}");
    assert!(diagnostic.contains("CC"), "{diagnostic}");
    assert_eq!(
        std::fs::read_to_string(workspace.executable()).unwrap(),
        "existing output"
    );
}

#[test]
fn refuses_to_overwrite_the_source_file() {
    for command in ["build", "emit-c"] {
        let workspace = Workspace::new("zeo-programs");
        let text = "fn main() -> i32 { return 0; }";
        let source = workspace.source(text);
        let result = common::zeo_bin()
            .arg(command)
            .arg(&source)
            .arg("-o")
            .arg(&source)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("output must differ"));
        assert_eq!(std::fs::read_to_string(&source).unwrap(), text);
    }
}

#[test]
fn emitted_c_can_be_compiled_independently_as_c17() {
    let workspace = Workspace::new("zeo-programs");
    let c_file = workspace.0.join("program.c");
    let emit = common::zeo_bin()
        .args(["emit-c", "tests/fixtures/control_flow.zeo", "-o"])
        .arg(&c_file)
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let compiler = common::c_compiler();
    let mut command = Command::new(&compiler);
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args(["/nologo", "/std:c17", "/TC", "/O2"])
            .arg(format!("/Fo{}", workspace.0.join("program.obj").display()))
            .arg(format!("/Fe{}", workspace.executable().display()));
    } else {
        command
            .args(["-std=c17", "-pedantic-errors", "-O2"])
            .arg("-o")
            .arg(workspace.executable());
    }
    let build = command.arg(c_file).output().unwrap();
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn builds_with_an_explicit_c_compiler_path() {
    let workspace = Workspace::new("zeo-programs");
    let compiler = PathBuf::from(common::c_compiler());
    let compiler = if compiler.is_file() {
        compiler.canonicalize().unwrap()
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|directory| directory.join(&compiler))
            .flat_map(|path| {
                [
                    path.clone(),
                    path.with_extension(std::env::consts::EXE_EXTENSION),
                ]
            })
            .find(|path| path.is_file())
            .expect("configured C compiler must be installed")
    };
    let source = workspace.source("fn main() -> i32 { return 42; }");
    let build = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", compiler)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_empty_cc_without_affecting_emit_c() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("fn main() -> i32 { return 0; }");
    let build = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", "")
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("CC must name a C compiler executable")
    );
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(workspace.0.join("program.c"))
        .env("CC", "")
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
}

#[test]
fn reports_both_compiler_output_streams_and_preserves_existing_output() {
    let workspace = Workspace::new("zeo-programs");
    // This external-tool stub models a compiler rejecting a build after writing
    // diagnostics. No parser, typechecker, or code generator is mocked.
    let compiler = workspace.0.join(if cfg!(windows) {
        "failing-cc.cmd"
    } else {
        "failing-cc"
    });
    crate::common::write_source(&compiler, if cfg!(windows) {
        "@echo off\r\necho compiler stdout diagnostic\r\necho compiler stderr diagnostic 1>&2\r\nexit /b 17\r\n"
    } else {
        "#!/bin/sh\necho compiler stdout diagnostic\necho compiler stderr diagnostic >&2\nexit 17\n"
    }).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&compiler, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let source = workspace.source("fn main() -> i32 { return 0; }");
    crate::common::write_source(workspace.executable(), "existing output").unwrap();
    let build = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .env("CC", &compiler)
        .output()
        .unwrap();
    assert!(!build.status.success());
    let diagnostic = String::from_utf8_lossy(&build.stderr);
    for expected in [
        "C compiler",
        "failed",
        "17",
        "compiler stdout diagnostic",
        "compiler stderr diagnostic",
    ] {
        assert!(diagnostic.contains(expected), "{diagnostic}");
    }
    assert_eq!(
        std::fs::read_to_string(workspace.executable()).unwrap(),
        "existing output"
    );
    assert!(!std::fs::read_dir(&workspace.0).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".zeo-publish-")
    }));
}

#[test]
fn diagnostic_ranges_cover_eof_multiline_and_unicode() {
    let workspace = Workspace::new("zeo-programs");
    for (text, start, end) in [
        ("fn main() -> i32 { return 42;", 29, 29),
        ("/* café\r\nunfinished", 0, "/* café\r\nunfinished".len()),
        ("fn main() -> i32 { return é; }", 26, 28),
    ] {
        let source = workspace.source(text);
        let output = common::zeo_bin()
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(!output.status.success());
        let primary = &report["diagnostics"][0]["primary"];
        assert_eq!(primary["byte_start"], start, "{report}");
        assert_eq!(primary["byte_end"], end, "{report}");
        if text.starts_with("/*") {
            assert_eq!(primary["end_line"], 2);
            assert_eq!(primary["snippet"].as_array().unwrap().len(), 2);
        }
    }
}

#[test]
fn recovers_at_function_boundaries_without_type_cascades() {
    let workspace = Workspace::new("zeo-programs");
    let diagnose = |text: &str| {
        let source = workspace.source(text);
        let result = common::zeo_bin()
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--diagnostic-format=json", "--explain"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        serde_json::from_slice::<serde_json::Value>(&result.stderr).unwrap()
    };
    let syntax = diagnose("fn first() -> i32 { return true } fn main() -> i32 { return missing }");
    assert_eq!(syntax["diagnostics"].as_array().unwrap().len(), 2);
    assert!(
        syntax["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["code"] == "E0001")
    );
    let independent = diagnose(
        "fn main() -> i32 { const bad = missing; return bad; } fn second() -> i32 { return true; }",
    );
    assert_eq!(
        independent["diagnostics"].as_array().unwrap().len(),
        2,
        "{independent}"
    );
    assert_eq!(independent["diagnostics"][0]["code"], "E0201");
    assert_eq!(independent["diagnostics"][1]["code"], "E0301");
    let duplicates =
        diagnose("fn main() -> i32 { return 42; } fn main() -> i32 { return missing; }");
    assert_eq!(duplicates["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(duplicates["diagnostics"][0]["related"][0]["byte_start"], 3);
    let mut many = String::from("fn main() -> i32 { return 42; }");
    for index in 0..30 {
        let _ = write!(many, "fn f{index}() -> i32 {{ return missing; }}");
    }
    let bounded = diagnose(&many);
    assert_eq!(bounded["diagnostics"].as_array().unwrap().len(), 20);
    assert!(
        bounded["diagnostics"][19]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains("Stopped after 20"))
    );
    workspace.write_file("app/a.zeo", "fn broken() -> i32 { return 42 }");
    workspace.write_file(
        "app/b.zeo",
        "use math as m; use math as m; fn main() -> i32 { return 42; }",
    );
    let mixed = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("app"))
        .arg("-o")
        .arg(workspace.executable())
        .arg("--diagnostic-format=json")
        .output()
        .unwrap();
    let mixed: serde_json::Value = serde_json::from_slice(&mixed.stderr).unwrap();
    assert_eq!(mixed["diagnostics"].as_array().unwrap().len(), 2, "{mixed}");
    assert_eq!(mixed["diagnostics"][0]["code"], "E0001");
    assert_eq!(mixed["diagnostics"][1]["code"], "E0202");
}

#[test]
fn diagnoses_cross_file_types_and_tentative_name_repairs() {
    let workspace = Workspace::new("zeo-programs");
    let main = "use math; fn main() -> i32 { return math.take(true); }";
    let library = "/* café */\r\npub fn take(value: i32) -> i32 { return value; }";
    workspace.write_file("app/main.zeo", main);
    let library_path = workspace.write_file("app/math/math.zeo", library);
    let diagnose = || {
        let result = common::zeo_bin()
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        assert!(!result.status.success());
        serde_json::from_slice::<serde_json::Value>(&result.stderr).unwrap()
    };
    let report = diagnose();
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(
        diagnostic["primary"]["byte_start"],
        main.find("true").unwrap()
    );
    assert_eq!(
        Path::new(diagnostic["related"][0]["path"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        library_path.canonicalize().unwrap()
    );
    assert_eq!(
        diagnostic["related"][0]["byte_start"],
        library.find("i32").unwrap()
    );
    let typo = "use math; fn main() -> i32 { return math . /* π */ tak(42); }";
    workspace.write_file("app/main.zeo", typo);
    let report = diagnose();
    let diagnostic = &report["diagnostics"][0];
    let suggestion = &diagnostic["suggestions"][0];
    assert_eq!(suggestion["applicability"], "maybe-incorrect");
    assert_eq!(suggestion["replacement"], "math.take");
    assert_eq!(suggestion["byte_start"], typo.find("math .").unwrap());
    assert_eq!(suggestion["byte_end"], typo.find("tak(42)").unwrap() + 3);
    let hidden = "use math; fn main() -> i32 { return math . /* π */ take(42); }";
    workspace.write_file("app/main.zeo", hidden);
    workspace.write_file("app/math/math.zeo", &library.replace("pub fn", "fn"));
    let visibility = diagnose();
    assert_eq!(visibility["diagnostics"][0]["code"], "E0203");
    assert_eq!(
        visibility["diagnostics"][0]["primary"]["byte_start"],
        hidden.find("math .").unwrap()
    );
    assert_eq!(
        visibility["diagnostics"][0]["primary"]["byte_end"],
        hidden.find("take(42)").unwrap() + 4
    );
    workspace.write_file("app/math/math.zeo", library);
    workspace.write_file("app/main.zeo", &main.replace("true", "42"));
    let result = workspace.build_program(&workspace.0.join("app"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    // Successful cache entries must not supply stale diagnostic snippets later.
    workspace.write_file("app/main.zeo", &format!("// changed\r\n{main}"));
    let changed = diagnose();
    assert_eq!(changed["diagnostics"][0]["primary"]["line"], 2);
    assert_eq!(
        changed["diagnostics"][0]["primary"]["byte_start"],
        main.find("true").unwrap() + 12
    );
}
