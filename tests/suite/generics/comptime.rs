use super::GenericsExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn evaluates_typed_functions_at_compile_time() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r"
fn sum(n: i32) -> i32 {
    var total = 0;
    var i = 0;
    while i < n { total = total + i; i = i + 1; }
    return total;
}
fn main() -> i32 { return intrinsic.comptime.eval(sum(7)) + 21; }
",
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn tracks_comptime_inputs_targets_and_execution_limits() {
    let workspace = Workspace::new("zeo-generics");
    let source = workspace.0.join("main.zeo");
    let input = workspace.0.join("answer.txt");
    common::write_source(&input, "10").unwrap();
    common::write_source(&source, "fn calculate() -> i32 { return intrinsic.comptime.input.answer() + intrinsic.comptime.pointer_bits(); } fn main() -> i32 { return intrinsic.comptime.eval(calculate()); }").unwrap();
    let build = |bits: &str, options: &[&str]| {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .args(["--target-pointer-bits", bits, "--comptime-input"])
            .arg(format!("answer={}", input.display()))
            .args(options)
            .output()
            .unwrap()
    };
    for (bits, contents, expected) in [("32", "10", 42), ("64", "10", 74), ("64", "11", 75)] {
        common::write_source(&input, contents).unwrap();
        let output = build(bits, &[]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(expected)
        );
    }
    for (option, expected) in [
        ("--comptime-steps", "step limit"),
        ("--comptime-memory", "memory limit"),
        ("--comptime-ms", "time limit"),
    ] {
        let output = build("64", &[option, "0"]);
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(75)
        );
    }
    assert!(build("64", &[]).status.success());
}

#[test]
fn comptime_architecture_follows_the_effective_target() {
    let workspace = Workspace::new("zeo-comptime-target");
    common::write_source(
        workspace.0.join("package.toml"),
        r#"
manifest-version = 1
[package]
name = "target-probe"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[targets.wasm]
kind = "executable"
root-module = "app"
platform = "wasm32-freestanding"
[targets.wasm64]
kind = "executable"
root-module = "app"
platform = "wasm64-freestanding"
"#,
    )
    .unwrap();
    let source = workspace.0.join("src/app/main.zeo");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    common::write_source(
        &source,
        r"
use intrinsic;

const X86_64: bool = intrinsic.comptime.is_x86_64();
const AARCH64: bool = intrinsic.comptime.is_aarch64();

fn main() -> i32 {
    const bits = intrinsic.comptime.pointer_bits();
    const linux = intrinsic.comptime.is_linux() && intrinsic.comptime.is_unix();
    return comptime if linux && X86_64 && !AARCH64 && bits == 64 {
        4201
    } else comptime if linux && AARCH64 && !X86_64 && bits == 64 {
        4202
    } else comptime if intrinsic.comptime.is_windows() && X86_64 && !AARCH64 && !intrinsic.comptime.is_unix() {
        4203
    } else comptime if !X86_64 && !AARCH64 && intrinsic.comptime.is_wasm() && !linux && bits == 32 {
        4204
    } else comptime if linux && !X86_64 && !AARCH64 {
        4205
    } else comptime if !X86_64 && !AARCH64 && intrinsic.comptime.is_wasm() && !linux && bits == 64 {
        4207
    } else {
        4206
    };
}
",
    )
    .unwrap();

    let invoke = |args: &[&str]| {
        common::zeo_bin()
            .current_dir(&workspace.0)
            .args(args)
            .output()
            .unwrap()
    };
    let succeed = |args: &[&str]| {
        let output = invoke(args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {stderr}");
        stderr.into_owned()
    };
    let emit = |out: &str, options: &[&str], branch: i32| {
        let mut args = vec![
            "emit-c",
            "package.toml",
            "-o",
            out,
            "--cache-dir",
            "cache",
            "--explain",
        ];
        args.extend_from_slice(options);
        let trace = succeed(&args);
        let c = std::fs::read_dir(workspace.0.join(out))
            .unwrap()
            .map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
            .collect::<String>();
        assert_eq!(
            c.contains("C target architecture disagrees"),
            options.contains(&"--native-target"),
            "{options:?}"
        );
        for candidate in 4201..=4207 {
            assert_eq!(
                c.contains(&candidate.to_string()),
                candidate == branch,
                "{options:?}, branch {candidate}"
            );
        }
        trace
    };

    let host_branch = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => 4201,
        ("aarch64", "linux") => 4202,
        ("x86_64", "windows") => 4203,
        (_, "linux") => 4205,
        _ => 4206,
    };
    succeed(&["check", "package.toml", "--target", "app"]);
    emit("c-host", &["--target", "app"], host_branch);
    succeed(&[
        "build",
        "--target",
        "app",
        "-o",
        "host.exe",
        "--cache-dir",
        "cache",
    ]);
    assert_eq!(
        Command::new(workspace.0.join("host.exe"))
            .status()
            .unwrap()
            .code(),
        Some(if cfg!(windows) {
            host_branch
        } else {
            host_branch % 256
        })
    );

    for (directory, arch, branch, cache_status) in [
        ("c-x86", "x86_64-linux", 4201, "check: checked;"),
        ("c-arm", "aarch64-linux", 4202, "check: checked;"),
        ("c-x86-again", "x86_64-linux", 4201, "check: reused;"),
        ("c-windows", "x86_64-windows", 4203, "check: checked;"),
        ("c-unknown", "riscv64-linux", 4205, "check: checked;"),
    ] {
        let options = ["--target", "app", "--native-target", arch];
        let diagnostics = emit(directory, &options, branch);
        assert!(diagnostics.contains(cache_status), "{diagnostics}");
        succeed(&[
            "check",
            "package.toml",
            "--target",
            "app",
            "--native-target",
            arch,
        ]);
    }
    emit("c-wasm", &["--target", "wasm"], 4204);
    succeed(&["check", "--target", "wasm"]);
    emit("c-wasm64", &["--target", "wasm64"], 4207);
    succeed(&["check", "--target", "wasm64"]);
    succeed(&[
        "check",
        "src/app/main.zeo",
        "--platform",
        "wasm32-freestanding",
    ]);

    let foreign = if cfg!(target_arch = "aarch64") {
        "x86_64-linux"
    } else {
        "aarch64-linux"
    };
    let fail = |args: &[&str], expected: &str| {
        let output = common::zeo_bin()
            .current_dir(&workspace.0)
            .env_remove("CC")
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(expected),
            "{args:?}: {stderr}"
        );
    };
    fail(
        &[
            "build",
            "--target",
            "app",
            "-o",
            "foreign.exe",
            "--native-target",
            foreign,
        ],
        "cannot build native target",
    );
    assert!(!workspace.0.join("foreign.exe").exists());
    fail(
        &["run", "--target", "app", "--native-target", foreign],
        "cannot run native target",
    );
    fail(
        &[
            "build",
            "--target",
            "app",
            "--native-target",
            "riscv64-linux",
        ],
        "supported cross targets",
    );
    for (command, options) in [
        ("check", &["package.toml", "--target", "app"][..]),
        (
            "emit-c",
            &["package.toml", "-o", "bad-c", "--target", "app"][..],
        ),
        (
            "build",
            &["package.toml", "-o", "bad.exe", "--target", "app"][..],
        ),
    ] {
        let mut args = vec![command];
        args.extend_from_slice(options);
        args.extend(["--native-target", "x86_64--linux"]);
        fail(&args, "invalid native target");
    }
    fail(
        &[
            "check",
            "--target",
            "wasm",
            "--native-target",
            "x86_64-linux",
        ],
        "conflicts with the selected WASM platform",
    );
    fail(
        &["check", "src/app/main.zeo", "--target", "x86_64-linux"],
        "require a TOML manifest",
    );
}

#[test]
fn comptime_default_native_build_guards_a_single_c_unit() {
    let workspace = Workspace::new("zeo-native-target-guard");
    let source = workspace.source(
        "fn main() -> i32 { return comptime if intrinsic.comptime.is_x86_64() { 45 } else { 19 }; }",
    );
    let executable = workspace.executable();
    let cache = workspace.join("cache");
    for _ in 0..2 {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .arg("--cache-dir")
            .arg(&cache)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let units: Vec<_> = std::fs::read_dir(cache.join("generated"))
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(units.len(), 1);
        assert!(units[0].contains("C target architecture disagrees"));
        let branch = if cfg!(target_arch = "x86_64") { 45 } else { 19 };
        assert_eq!(workspace.run_exe().code(), Some(branch));
    }
}

#[test]
fn comptime_cross_native_targets_reject_header_imports() {
    let workspace = Workspace::new("zeo-cross-native-imports");
    let manifest = r#"
manifest-version = 1
[package]
name = "cross-import"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
"#;
    workspace.write_file("package.toml", manifest);
    workspace.write_file(
        "src/app/marker.h",
        "#if defined(__aarch64__) || defined(_M_ARM64)\n#define MARKER 47101\n#else\n#define MARKER 47102\n#endif\n",
    );
    let foreign = if cfg!(target_arch = "aarch64") {
        "x86_64-windows"
    } else {
        "aarch64-windows"
    };

    let invoke = |args: &[&str]| {
        common::zeo_bin()
            .current_dir(&workspace.0)
            .args(args)
            .output()
            .unwrap()
    };
    for (language, host_c, foreign_c) in [
        ("c", "host-c", "foreign-c"),
        ("cpp", "host-cpp", "foreign-cpp"),
    ] {
        workspace.write_file(
            "src/app/main.zeo",
            &format!(
                "{language} import native from \"marker.h\" {{ macro MARKER; }}\nfn main() -> i32 {{ if native.MARKER == 47101 {{ return 1; }} return 2; }}\n"
            ),
        );
        let host = invoke(&[
            "emit-c",
            "package.toml",
            "-o",
            host_c,
            "--cache-dir",
            "cache",
        ]);
        assert!(
            host.status.success(),
            "{}",
            String::from_utf8_lossy(&host.stderr)
        );

        for mut args in [
            vec!["check", "package.toml"],
            vec!["check", "src/app/main.zeo"],
            vec!["emit-c", "src/app/main.zeo", "-o", "standalone.c"],
            vec![
                "emit-c",
                "package.toml",
                "-o",
                foreign_c,
                "--cache-dir",
                "cache",
            ],
            vec![
                "emit-c",
                "package.toml",
                "-o",
                foreign_c,
                "--cache-dir",
                "cache",
            ],
        ] {
            args.extend(["--native-target", foreign]);
            let result = invoke(&args);
            let diagnostic = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success()
                    && diagnostic
                        .contains("header imports are unsupported for cross native target")
                    && diagnostic.contains(foreign)
                    && diagnostic.contains("main.zeo"),
                "{language} {args:?}: {diagnostic}"
            );
        }
        assert!(!workspace.join(foreign_c).exists());
        assert!(!workspace.join("standalone.c").exists());
    }
}

#[test]
fn comptime_arm64ec_uses_the_portable_branch_and_its_own_c_target_guard() {
    let workspace = Workspace::new("zeo-arm64ec-target");
    let source = workspace.source(
        "fn main() -> i32 { return comptime if intrinsic.comptime.is_x86_64() { 47001 } else comptime if intrinsic.comptime.is_aarch64() { 47002 } else { 47003 }; }",
    );
    let compiler = common::c_compiler();
    for (native_target, branch, accepted) in [
        ("arm64ec-windows", "47003", true),
        ("x86_64-windows", "47001", false),
        ("aarch64-windows", "47002", false),
    ] {
        let generated = workspace.join("target.c");
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&generated)
            .args(["--native-target", native_target])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        assert!(
            std::fs::read_to_string(&generated)
                .unwrap()
                .contains(branch)
        );

        // Apply ARM64EC's compatibility macros after the real C headers.
        // Preprocessing tests the generated guard without a cross SDK.
        let input = workspace.write_file(
            "arm64ec.c",
            r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <limits.h>
#include <string.h>
#undef __aarch64__
#undef _M_ARM64
#ifndef __x86_64__
#define __x86_64__ 1
#endif
#ifndef _M_X64
#define _M_X64 100
#endif
#define _M_ARM64EC 1
#ifndef _WIN32
#define _WIN32 1
#endif
#include "target.c"
"#,
        );
        let mut preprocess = Command::new(&compiler);
        if common::is_msvc_driver(&compiler) {
            preprocess.args(["/nologo", "/std:c11", "/EP"]);
        } else {
            preprocess.args(["-std=c11", "-E"]);
        }
        let result = preprocess.arg(input).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert_eq!(
            result.status.success(),
            accepted,
            "{native_target}: {diagnostic}"
        );
        if !accepted {
            assert!(
                diagnostic.contains("C target architecture disagrees"),
                "{diagnostic}"
            );
        }
    }
}

#[test]
fn rejects_invalid_comptime_arithmetic_and_runtime_effects() {
    for (source, expected) in [
        (
            "fn bad(x: u8) -> u8 { return x + 1; } fn main() -> i32 { const value = intrinsic.comptime.eval(bad(255)); return 0; }",
            "overflow",
        ),
        (
            "fn bad(x: i32) -> i32 { return 1 / x; } fn main() -> i32 { return intrinsic.comptime.eval(bad(0)); }",
            "division by zero",
        ),
        (
            "fn bad() -> i32 { return bad(); } fn main() -> i32 { return intrinsic.comptime.eval(bad()); }",
            "call depth limit",
        ),
        (
            "fn bad() -> i32 { while true {} return 0; } fn main() -> i32 { return intrinsic.comptime.eval(bad()); }",
            "limit exceeded",
        ),
        (
            "fn main() -> i32 { const x = 42; return intrinsic.comptime.eval(x); }",
            "runtime locals",
        ),
        (
            "fn main() -> i32 { return intrinsic.comptime.input.secret(); }",
            "undeclared comptime input",
        ),
        (
            "fn non_scalar() -> i32 { var pair = (41, 1); return pair.0 + pair.1; } fn main() -> i32 { return intrinsic.comptime.eval(non_scalar()); }",
            "not eligible",
        ),
        (
            "fn main() -> i32 { return intrinsic.comptime.eval(intrinsic.num.wrapping_div(1, 0)); }",
            "division by zero",
        ),
        (
            "fn bad_shift(x: u8) -> u8 { return intrinsic.num.wrapping_shl(x, 8); } fn main() -> i32 { const x = intrinsic.comptime.eval(bad_shift(1)); return 0; }",
            "shift count",
        ),
        (
            "fn bad_conv(v: i32) -> u8 { return intrinsic.num.assert_exact(u8, v); } fn main() -> i32 { const x = intrinsic.comptime.eval(bad_conv(-1)); return 0; }",
            "conversion failed",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let output = workspace.compile(source, "emit-c");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn preserves_comptime_integer_widths_and_short_circuiting() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
fn inverse(x: u8) -> u8 { return ~x; }
fn remainder(x: i8) -> i8 { return x % -1; }
fn safe(x: i32) -> bool { return x == 0 || 1 / x == 1; }
fn main() -> i32 {
    if intrinsic.comptime.eval(inverse(0)) != 255 { return 1; }
    if intrinsic.comptime.eval(remainder(-128)) != 0 { return 2; }
    if !intrinsic.comptime.eval(safe(0)) { return 3; }
    return 42;
}
",
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    let bad = workspace.compile("fn shift(x: u8, n: i32) -> u8 { return x >> n; } fn main() -> i32 { const x = intrinsic.comptime.eval(shift(1, 8)); return 0; }", "emit-c");
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("shift count"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
}

#[test]
fn runs_the_combined_generics_and_comptime_example() {
    let workspace = Workspace::new("zeo-generics");
    let source = include_str!("../../../examples/generics_comptime.zeo");
    let output = workspace.compile(source, "build");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    let shipping = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("main.zeo"))
        .arg("-o")
        .arg(workspace.0.join("shipping.exe"))
        .args(["--profile", "shipping", "--runtime-checks", "off"])
        .output()
        .unwrap();
    assert!(
        shipping.status.success(),
        "{}",
        String::from_utf8_lossy(&shipping.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("shipping.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn evaluates_deterministic_numeric_primitives_in_comptime() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
fn num_ops(a: u8, b: i8) -> i32 {
    var zero_u8: u8 = 0;
    var ten_u8: u8 = 10;
    var one_i32: i32 = 1;
    var neg_one_i32: i32 = -1;
    var twelve_i32: i32 = 12;
    var s16: i16 = 258;
    var w1 = intrinsic.num.wrapping_add(a, 1);
    var w2 = intrinsic.num.wrapping_sub(zero_u8, 1);
    var w3 = intrinsic.num.wrapping_div(b, -1);
    var s1 = intrinsic.num.saturating_add(a, 10);
    var s2 = intrinsic.num.saturating_sub(zero_u8, 5);
    var s3 = intrinsic.num.saturating_neg(b);
    var c1 = intrinsic.num.checked_add(a, 1);
    var c2 = intrinsic.num.checked_mul(ten_u8, 20);
    var c3 = intrinsic.num.checked_div(one_i32, 0);
    if intrinsic.num.is_ok(c1) || !intrinsic.num.is_ok(c2) || intrinsic.num.is_ok(c3) {
        return 1;
    }
    var ok_sum = intrinsic.num.value_or(c2, 0);
    var bad_sum = intrinsic.num.value_or(c1, 7);
    var t1 = intrinsic.num.truncate(u8, s16);
    var e1 = intrinsic.num.exact(u8, neg_one_i32);
    var e2 = intrinsic.num.exact(u8, twelve_i32);
    if intrinsic.num.is_ok(e1) || !intrinsic.num.is_ok(e2) {
        return 2;
    }
    var e2_val = intrinsic.num.value_or(e2, 0);
    var neg_zero: f64 = -0.0;
    if !intrinsic.num.signbit(neg_zero) || intrinsic.num.is_nan(neg_zero) || intrinsic.num.is_inf(neg_zero) {
        return 3;
    }
    var f_round: f64 = 3.75;
    var r1 = intrinsic.num.value_or(intrinsic.num.round(i32, f_round, intrinsic.num.toward_zero), 0);
    var fma_val = intrinsic.num.fma(2.0, 3.0, 4.0);
    var fma_int = intrinsic.num.value_or(intrinsic.num.exact(i32, fma_val), 0);
    if w1 != 0 || w2 != 255 || w3 != -128 || s1 != 255 || s2 != 0 || s3 != 127 {
        return 4;
    }
    if ok_sum != 200 || bad_sum != 7 || t1 != 2 || e2_val != 12 || r1 != 3 || fma_int != 10 {
        return 5;
    }
    return 42;
}
fn main() -> i32 {
    return intrinsic.comptime.eval(num_ops(255, -128));
}
",
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn unifies_checked_numeric_results_with_option_and_float_comptime() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
static OPT_OK: Option<i32> = intrinsic.num.checked_add(10, 5);
static OPT_OVERFLOW: Option<u8> = intrinsic.num.checked_add(255, 1);

fn scale_f64(x: f64, y: f64) -> f64 {
    return intrinsic.num.fma(x, y, 0.25);
}

fn scale_f32(x: f32) -> f32 {
    return x * 2.0 + 0.5;
}

fn match_opt(opt: Option<i32>) -> i32 {
    match opt {
        Option.Some(v) => { return v; }
        Option.None => { return -1; }
    }
}

fn comptime_match(a: u8, b: u8) -> i32 {
    var sum: Option<u8> = intrinsic.num.checked_add(a, b);
    match sum {
        Option.Some(v) => { return intrinsic.num.assert_exact(i32, v); }
        Option.None => { return 9; }
    }
}

fn main() -> i32 {
    const cf64: f64 = intrinsic.comptime.eval(scale_f64(1.5, 2.5));
    const cf32: f32 = intrinsic.comptime.eval(scale_f32(1.25));
    const cmatch: i32 = intrinsic.comptime.eval(comptime_match(250, 10) + comptime_match(3, 4));
    if cf64 != 4.0 || cf32 != 3.0 || cmatch != 16 {
        return 1;
    }

    if !intrinsic.num.is_ok(OPT_OK) || intrinsic.num.is_ok(OPT_OVERFLOW) {
        return 2;
    }
    if match_opt(OPT_OK) != 15 || intrinsic.num.value_or(OPT_OK, 0) != 15 {
        return 3;
    }

    var x: i32 = 20;
    var y: i32 = 0;
    var ok_add: Option<i32> = intrinsic.num.checked_add(x, 7);
    if match_opt(ok_add) != 27 || match_opt(intrinsic.num.checked_div(x, y)) != -1 {
        return 4;
    }

    var explicit_some: Option<i32> = Option.Some(8);
    var explicit_none: Option<i32> = Option.None;
    if !intrinsic.num.is_ok(explicit_some) || intrinsic.num.is_ok(explicit_none) {
        return 5;
    }
    if intrinsic.num.value_or(explicit_some, 0) != 8 || intrinsic.num.value_or(explicit_none, 6) != 6 {
        return 6;
    }

    var conv_ok: Option<f64> = intrinsic.num.exact(f64, x);
    var conv_bad: Option<u8> = intrinsic.num.exact(u8, -1);
    var rounded: Option<i32> = intrinsic.num.round(i32, 3.75, intrinsic.num.toward_zero);
    var conv_sum: i32 = 0;
    match conv_ok {
        Option.Some(f) => {
            if f != 20.0 {
                return 7;
            }
        }
        Option.None => { return 8; }
    }
    match conv_bad {
        Option.Some(_) => { return 9; }
        Option.None => { conv_sum = conv_sum + 1; }
    }
    match rounded {
        Option.Some(n) => { conv_sum = conv_sum + n; }
        Option.None => { return 10; }
    }
    if conv_sum != 4 {
        return 11;
    }

    return 42;
}
",
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );

    let rejected = workspace.compile(
        "fn main() -> i32 { const bad = intrinsic.comptime.eval(intrinsic.num.checked_add(1, 2)); return 0; }",
        "emit-c",
    );
    assert!(
        !rejected.status.success()
            && String::from_utf8_lossy(&rejected.stderr)
                .contains("comptime currently returns an integer, float, boolean, raw pointer, callback, or fixed-size array"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
}

#[test]
fn supports_comptime_if_and_target_queries() {
    let workspace = Workspace::new("zeo-comptime-if");
    let source = r#"
const IS_HOST: bool = intrinsic.comptime.is_host();
const IS_WASM: bool = intrinsic.comptime.is_wasm();
const IS_WASI: bool = intrinsic.comptime.is_wasi();
const IS_FREESTANDING: bool = intrinsic.comptime.is_freestanding();
const IS_WINDOWS: bool = intrinsic.comptime.is_windows();
const IS_UNIX: bool = intrinsic.comptime.is_unix();
const IS_LINUX: bool = intrinsic.comptime.is_linux();
const IS_MACOS: bool = intrinsic.comptime.is_macos();
const SINGLE_THREADED: bool = intrinsic.comptime.single_threaded();
const HAS_ATOMICS: bool = intrinsic.comptime.has_atomics();
const PTR_IS_64: bool = intrinsic.comptime.pointer_bits() == 64;
const COMPTIME_VAL: i32 = comptime if IS_HOST && !IS_WASM { 11 } else { nonexistent_const_branch };
const ARCH_NAME: Text = comptime if PTR_IS_64 { "64bit" } else { "32bit" };

fn select_val<comptime FLAG: bool>(x: i32) -> i32 {
    comptime if FLAG {
        return x + 10;
    } else {
        return x + 20;
    }
}

fn select_expr<comptime FLAG: bool>() -> i32 {
    return comptime if FLAG { 7 } else { 9 };
}

fn eval_atomics_probe() -> i32 {
    if intrinsic.comptime.has_atomics() || !intrinsic.comptime.has_atomics() {
        return 2;
    }
    return 0;
}

fn with_block_defer() -> i32 {
    var acc: i32 = 0;
    const bonus = comptime if IS_HOST {
        var tmp: i32 = 4;
        defer { acc = acc + 1; }
        tmp = tmp + 2;
        tmp
    } else {
        nonexistent_dead_call()
    };
    return bonus + acc;
}

fn main() -> i32 {
    if !IS_HOST || IS_WASM || IS_WASI || IS_FREESTANDING || SINGLE_THREADED {
        return 1;
    }
    if IS_WINDOWS == IS_UNIX {
        return 2;
    }
    if IS_LINUX && IS_MACOS {
        return 3;
    }
    const local_flag = intrinsic.comptime.is_host() && !intrinsic.comptime.is_wasm();
    var sum: i32 = COMPTIME_VAL;
    comptime if local_flag {
        sum = sum + 3;
    } else if false {
        sum = nonexistent_else_if();
    } else comptime if false {
        sum = nonexistent_else_comptime_if();
    } else {
        sum = nonexistent_else();
    }
    comptime if false {
        dead_no_else_stmt();
    }
    const os_bonus = comptime if IS_WINDOWS {
        1
    } else if IS_LINUX || IS_MACOS || IS_UNIX {
        1
    } else {
        bad_dead_branch()
    };
    const a_true = select_val::<comptime true>(5);
    const a_false = select_val::<comptime false>(5);
    const e_true = select_expr::<comptime true>();
    const e_false = select_expr::<comptime false>();
    const b = with_block_defer();
    const expected_bits = intrinsic.comptime.eval(eval_atomics_probe());
    if intrinsic.text.len(ARCH_NAME) != 5 {
        return 4;
    }
    // sum = 11 + 3 = 14; a_true = 15; a_false = 25; e_true = 7; e_false = 9; b = 7; os_bonus = 1; expected_bits = 2
    // 14 + 15 + 25 + 7 + 9 + 7 + 1 + 2 = 80
    if HAS_ATOMICS != intrinsic.comptime.has_atomics() || sum + a_true + a_false + e_true + e_false + b + os_bonus + expected_bits != 80 {
        return 5;
    }
    return 42;
}
"#;
    let output = workspace.compile(source, "build");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );

    let bad_cond = workspace.compile(
        "fn check(flag: bool) -> i32 { comptime if flag { return 1; } else { return 2; } } fn main() -> i32 { return check(true); }",
        "emit-c",
    );
    assert!(
        !bad_cond.status.success()
            && String::from_utf8_lossy(&bad_cond.stderr)
                .contains("comptime if requires a compile-time boolean condition"),
        "{}",
        String::from_utf8_lossy(&bad_cond.stderr)
    );

    let bad_bare = workspace.compile(
        "fn main() -> i32 { if comptime.is_wasm() { return 1; } return 0; }",
        "emit-c",
    );
    assert!(
        !bad_bare.status.success()
            && String::from_utf8_lossy(&bad_bare.stderr)
                .contains("unqualified intrinsic namespace 'comptime'"),
        "{}",
        String::from_utf8_lossy(&bad_bare.stderr)
    );

    let bad_args = workspace.compile(
        "fn main() -> i32 { if intrinsic.comptime.is_wasm(1) { return 1; } return 0; }",
        "emit-c",
    );
    assert!(
        !bad_args.status.success()
            && String::from_utf8_lossy(&bad_args.stderr)
                .contains("comptime property expects no arguments"),
        "{}",
        String::from_utf8_lossy(&bad_args.stderr)
    );
}

#[test]
fn unsigned_bit_operations_match_at_runtime_and_comptime() {
    use std::fmt::Write as _;
    let mut source = String::from("use intrinsic; ");
    let mut main = String::from(
        "fn main() -> i32 { const rotated: u8 = intrinsic.num.rotate_left(1, 2); if rotated != 4 { return 1; }",
    );
    for (name, width) in [
        ("u8", 8),
        ("u16", 16),
        ("u32", 32),
        ("u64", 64),
        ("usize", usize::BITS),
    ] {
        let high = 1_u64 << (width - 1);
        let swap = 1_u64 << (width - 8);
        write!(
            source,
            "fn check_{name}(one: {name}, zero: {name}) -> bool {{
            return intrinsic.num.leading_zeros(zero) == {width} && intrinsic.num.trailing_zeros(zero) == {width}
                && intrinsic.num.leading_zeros(one) == {width} - 1 && intrinsic.num.count_ones(one) == 1
                && intrinsic.num.rotate_right(one, {width} + 1) == {high}
                && intrinsic.num.trailing_zeros(intrinsic.num.rotate_right(one, 1)) == {width} - 1
                && intrinsic.num.rotate_left(one, {width}) == one
                && intrinsic.num.rotate_left(one, 4294967295) == {high}
                && intrinsic.num.byte_swap(one) == {swap}; }}"
        )
        .unwrap();
        write!(
            main,
            "if !check_{name}(1, 0) || !intrinsic.comptime.eval(check_{name}(1, 0)) {{ return 1; }}"
        )
        .unwrap();
    }
    main.push_str("return 42; }");
    source.push_str(&main);
    Workspace::new("zeo-bitops").run_program(&source);
}
