use crate::common::{self, Workspace};
use crate::success;
use std::path::Path;
use std::process::{Command, Output};

fn zig_cc(zig: &str) -> String {
    if cfg!(windows) && !zig.contains(char::is_whitespace) {
        format!("{zig} cc")
    } else {
        format!("\"{zig}\" cc")
    }
}

fn assert_preserved(result: &Output, output: &Path, before: &[u8], diagnostic: &str) {
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains(diagnostic), "{stderr}");
    assert_eq!(std::fs::read(output).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn native_cross_build_does_not_publish_wrong_linker_output() {
    use std::os::unix::fs::PermissionsExt as _;

    let work = Workspace::new("zeo cross linker");
    let source = work.source("fn main() -> i32 { return 42; }");
    let driver = work.write_file(
        "zig",
        r#"#!/bin/sh
set -eu
test "$1" = "cc"
while [ "$#" -gt 0 ]; do
    if [ "$1" = "-o" ]; then
        cp "$ZEO_TEST_HOST_IMAGE" "$2"
        exit
    fi
    shift
done
exit 1
"#,
    );
    std::fs::set_permissions(&driver, std::fs::Permissions::from_mode(0o700)).unwrap();
    let host_image = work.join("host-image");
    let mut elf = [0u8; 32];
    elf[..8].copy_from_slice(b"\x7fELF\x02\x01\x01\x00");
    elf[16] = 2;
    elf[18] = 62;
    std::fs::write(&host_image, elf).unwrap();
    let target = if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
        "aarch64-macos"
    } else {
        "aarch64-linux"
    };
    let output = work.write_file("program", "existing output");
    let result = common::zeo_bin()
        .env("CC", format!("\"{}\" cc", driver.display()))
        .env("ZEO_TEST_HOST_IMAGE", &host_image)
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(&output)
        .args(["--native-target", target])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("does not match native target"), "{stderr}");
    assert_eq!(std::fs::read_to_string(output).unwrap(), "existing output");
}

#[test]
#[ignore = "requires ZEO_TEST_ZIG to name the Zig executable"]
fn zig_builds_package_c_and_links_target_assets() {
    let zig = std::env::var("ZEO_TEST_ZIG").expect("set ZEO_TEST_ZIG to the Zig executable");
    let cc = zig_cc(&zig);
    let work = Workspace::new("zeo-cross-native");
    let app = work.write_file(
        "app/package.toml",
        "
manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
native = { path = '../native' }
[targets.app]
kind = 'executable'
root-module = 'app'
",
    );
    work.write_file(
        "app/src/app/main.zeo",
        "
extern C fn config_value() -> i32;
extern C fn from_archive() -> i32;
extern C fn from_object() -> i32;
fn main() -> i32 {
    const arch = comptime if intrinsic.comptime.is_x86_64() { 1 } else { 2 };
    unsafe { return arch + config_value() + from_archive() + from_object(); }
}

",
    );
    work.write_file(
        "native/package.toml",
        "
manifest-version = 1
[package]
name = 'native'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/config.c']
[c.linux-x64]
defines = { EXPECTED = '1' }
include-dirs = ['src/linux-x64']
[c.linux-arm64]
defines = { EXPECTED = '2' }
include-dirs = ['src/linux-arm64']
[c.macos-arm64]
defines = { EXPECTED = '3' }
include-dirs = ['src/macos-arm64']
[native-assets.linux-x64]
link-inputs = ['src/linux-x64/libanswer.a']
[native-assets.linux-arm64]
link-inputs = ['src/linux-arm64/libanswer.a']
[native-assets.macos-arm64]
link-inputs = ['src/macos-arm64/libanswer.a']
",
    );
    work.write_file(
        "native/src/config.c",
        "
#include <value.h>
#if EXPECTED != VALUE
#error incorrect target overlay
#endif
#if (VALUE == 1 && !(defined(__x86_64__) && defined(__linux__))) || \
    (VALUE == 2 && !(defined(__aarch64__) && defined(__linux__))) || \
    (VALUE == 3 && !(defined(__aarch64__) && defined(__APPLE__)))
#error wrong target for package C
#endif
int config_value(void) { return VALUE; }
",
    );
    let external = work.write_file("asset.c", "int from_archive(void) { return 30; }");
    let explicit = work.write_file("explicit.c", "int from_object(void) { return 10; }");
    let cases = [
        ("x86_64-linux", "linux-x64", "x86_64-linux-gnu", 1, 42),
        ("aarch64-linux", "linux-arm64", "aarch64-linux-gnu", 2, 44),
        ("aarch64-macos", "macos-arm64", "aarch64-macos", 3, 45),
    ];
    for (_, package_target, triple, value, _) in cases {
        let dir = format!("native/src/{package_target}");
        work.write_file(format!("{dir}/value.h"), &format!("#define VALUE {value}"));
        for (source, path) in [
            (&external, format!("{dir}/archive.o")),
            (&explicit, format!("{dir}/explicit.o")),
        ] {
            success(
                &Command::new(&zig)
                    .args(["cc", "-target", triple, "-c"])
                    .arg(source)
                    .arg("-o")
                    .arg(work.join(path))
                    .output()
                    .unwrap(),
            );
        }
        success(
            &Command::new(&zig)
                .args(["ar", "rcs"])
                .arg(work.join(format!("{dir}/libanswer.a")))
                .arg(work.join(format!("{dir}/archive.o")))
                .output()
                .unwrap(),
        );
    }
    success(&common::zeo_bin().arg("lock").arg(&app).output().unwrap());
    let cache = work.join("shared-cache");
    for (target, package_target, _, _, expected) in cases {
        let output = work.join(target);
        let native = target == format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
        let object = work.join(format!("native/src/{package_target}/explicit.o"));
        let build = |input: &std::path::Path| {
            common::zeo_bin()
                .env("CC", &cc)
                .arg("build")
                .arg(&app)
                .arg("-o")
                .arg(&output)
                .arg("--cache-dir")
                .arg(&cache)
                .args([
                    "--native-target",
                    target,
                    "--profile",
                    "shipping",
                    "--explain",
                    "--link-input",
                ])
                .arg(input)
                .output()
                .unwrap()
        };
        success(&build(&object));
        let image = std::fs::read(&output).unwrap();
        if target == "aarch64-macos" {
            assert_eq!(&image[..8], &[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]);
        } else {
            assert_eq!(&image[..4], b"\x7fELF");
            assert_eq!(image[18], if target == "x86_64-linux" { 62 } else { 183 });
        }
        let warm = build(&object);
        success(&warm);
        let trace = String::from_utf8_lossy(&warm.stderr);
        assert!(trace.contains("native reuse disabled"), "{trace}");
        assert!(trace.contains("objects 0 reused"), "{trace}");
        if native {
            assert_eq!(
                Command::new(&output).status().unwrap().code(),
                Some(expected)
            );
        } else {
            assert!(
                cache
                    .join("targets")
                    .join(target)
                    .join("generated")
                    .is_dir()
            );
            let wrong = cases.iter().find(|case| case.0 != target).unwrap().1;
            let before = std::fs::read(&output).unwrap();
            let invalid = build(&work.join(format!("native/src/{wrong}/explicit.o")));
            assert!(!invalid.status.success());
            assert!(
                String::from_utf8_lossy(&invalid.stderr).contains("target-matching native object")
            );
            assert_eq!(std::fs::read(&output).unwrap(), before);
        }
    }
    work.source("fn main() -> i32 { return 42; }");
    success(
        &common::zeo_bin()
            .current_dir(&work.0)
            .env("CC", &cc)
            .args([
                "build",
                "input.zeo",
                "--native-target",
                "aarch64-linux",
                "--no-cache",
                "-o",
                "uncached/program",
            ])
            .output()
            .unwrap(),
    );
    let uncached = std::fs::read(work.join("uncached/program")).unwrap();
    assert_eq!(&uncached[..4], b"\x7fELF");
    assert_eq!(uncached[18], 183);
    assert!(!work.join("uncached/.zeo-cache").exists());
}

#[test]
#[ignore = "requires ZEO_TEST_ZIG to name the Zig executable"]
fn zig_keeps_executables_when_linker_flags_produce_a_shared_library() {
    let zig = std::env::var("ZEO_TEST_ZIG").expect("set ZEO_TEST_ZIG to the Zig executable");
    let cc = zig_cc(&zig);
    let work = Workspace::new("zeo native image kind");
    let source = work.source("fn main() -> i32 { return 42; }");
    let library = work.write_file("lib.zeo", "export C fn answer() -> i32 { return 42; }");
    let elf = work.join("linux");
    let build = |driver: &str, input: &Path, output: &Path, abi: &[&str]| {
        common::zeo_bin()
            .env("CC", driver)
            .arg("build")
            .arg(input)
            .arg("-o")
            .arg(output)
            .args(abi)
            .output()
            .unwrap()
    };

    let linux = ["--native-target", "x86_64-linux"];
    success(&build(&format!("{cc} -pie"), &source, &elf, &linux));
    let before = std::fs::read(&elf).unwrap();
    assert_eq!(&before[16..18], &[3, 0]); // ET_DYN
    let wrong = build(&format!("{cc} -shared"), &source, &elf, &linux);
    assert_preserved(&wrong, &elf, &before, "found an ELF shared library");
    success(&build(
        &cc,
        &library,
        &work.join("libanswer.so"),
        &[
            "--native-target",
            "x86_64-linux",
            "--kind",
            "shared-library",
        ],
    ));
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        assert_eq!(Command::new(&elf).status().unwrap().code(), Some(42));
    }
    if cfg!(any(
        windows,
        all(target_os = "macos", target_arch = "aarch64")
    )) {
        let host_output = work.executable();
        success(&build(&cc, &source, &host_output, &[]));
        let before = std::fs::read(&host_output).unwrap();
        let wrong = build(&format!("{cc} -shared"), &source, &host_output, &[]);
        assert_preserved(&wrong, &host_output, &before, "requested Executable kind");
        assert_eq!(
            Command::new(&host_output).status().unwrap().code(),
            Some(42)
        );
        let shared = if cfg!(windows) {
            "answer.dll"
        } else {
            "libanswer.dylib"
        };
        success(&build(
            &cc,
            &library,
            &work.join(shared),
            &["--kind", "shared-library"],
        ));
    }
}

#[test]
#[ignore = "requires ZEO_TEST_ZIG to name the Zig executable"]
fn zig_rejects_ios_inputs_and_builds_a_consumable_macos_archive() {
    let zig = std::env::var("ZEO_TEST_ZIG").expect("set ZEO_TEST_ZIG to the Zig executable");
    let cc = zig_cc(&zig);
    let work = Workspace::new("zeo-macos-archive");
    let native = work.write_file("unit.c", "int native_answer(void) { return 42; }");
    let ios = work.join("ios.o");
    let macos = work.join("macos.o");
    for (target, output) in [("aarch64-ios", &ios), ("aarch64-macos", &macos)] {
        success(
            &Command::new(&zig)
                .args(["cc", "-target", target, "-c"])
                .arg(&native)
                .arg("-o")
                .arg(output)
                .output()
                .unwrap(),
        );
    }
    let ios_archive = work.join("libios.a");
    success(
        &Command::new(&zig)
            .args(["ar", "rcs"])
            .arg(&ios_archive)
            .arg(&ios)
            .output()
            .unwrap(),
    );
    let source = work.write_file("lib.zeo", "export C fn marker() -> i32 { return 1; }");
    let archive = work.join("libanswer.a");
    let library = |object: &Path| {
        common::zeo_bin()
            .env("CC", &cc)
            .arg("build")
            .arg(&source)
            .args([
                "--native-target",
                "aarch64-macos",
                "--kind",
                "static-library",
                "--profile",
                "shipping",
            ])
            .arg("--link-input")
            .arg(object)
            .arg("-o")
            .arg(&archive)
            .output()
            .unwrap()
    };
    success(&library(&macos));
    let before = std::fs::read(&archive).unwrap();
    assert_preserved(
        &library(&ios),
        &archive,
        &before,
        "expected macOS Mach-O platform",
    );

    let source = work.source("extern C fn native_answer() -> i32; fn main() -> i32 { unsafe { return native_answer(); } }");
    let executable = work.join("program");
    let consumer = |extra: Option<&Path>| {
        let mut command = common::zeo_bin();
        command
            .env("CC", &cc)
            .arg("build")
            .arg(&source)
            .args(["--native-target", "aarch64-macos"])
            .arg("--link-input")
            .arg(&archive)
            .arg("-o")
            .arg(&executable);
        if let Some(extra) = extra {
            command.arg("--link-input").arg(extra);
        }
        command.output().unwrap()
    };
    success(&consumer(None));
    let before = std::fs::read(&executable).unwrap();
    assert_preserved(
        &consumer(Some(&ios_archive)),
        &executable,
        &before,
        "archive member 'ios.o",
    );
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires ZEO_TEST_ZIG and the installed macOS SDK"]
fn zig_matching_macos_target_uses_the_host_sdk() {
    let zig = std::env::var("ZEO_TEST_ZIG").expect("set ZEO_TEST_ZIG to the Zig executable");
    let cc = zig_cc(&zig);
    let sdk = Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .unwrap();
    assert!(sdk.status.success());
    let sdk = String::from_utf8(sdk.stdout).unwrap();
    let work = Workspace::new("zeo-macos-sdk");
    let manifest = work.write_file(
        "package.toml",
        "
manifest-version = 1
[package]
name = 'sdk-proof'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/sdk.c']
[targets.app]
kind = 'executable'
root-module = 'app'
",
    );
    work.write_file("src/sdk.c", "#include <CoreFoundation/CoreFoundation.h>\nint sdk_size(void) { return (int)sizeof(CFIndex); }");
    work.write_file(
        "src/app/main.zeo",
        "extern C fn sdk_size() -> i32; fn main() -> i32 { unsafe { return sdk_size(); } }",
    );
    for explicit in [false, true] {
        for sdkroot in [None, Some(sdk.trim())] {
            let executable = work.executable();
            let mut build = common::zeo_bin();
            build
                .env("CC", &cc)
                .arg("build")
                .arg(&manifest)
                .arg("-o")
                .arg(&executable);
            if explicit {
                build.args(["--native-target", "aarch64-macos"]);
            }
            if let Some(path) = sdkroot {
                build.env("SDKROOT", path);
            } else {
                build.env_remove("SDKROOT");
            }
            success(&build.output().unwrap());
            assert_eq!(Command::new(&executable).status().unwrap().code(), Some(8));
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires ZEO_TEST_ZIG, clang, and vtool"]
fn zig_macos_retry_preserves_the_deployment_target_and_existing_image() {
    fn minimum(path: &Path) -> [u32; 3] {
        let result = Command::new("xcrun")
            .args(["vtool", "-show-build"])
            .arg(path)
            .output()
            .unwrap();
        success(&result);
        let text = String::from_utf8(result.stdout).unwrap();
        let value = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("minos "))
            .unwrap();
        let mut parts = value.split('.');
        std::array::from_fn(|_| parts.next().unwrap_or("0").parse().unwrap())
    }

    let zig = std::env::var("ZEO_TEST_ZIG").expect("set ZEO_TEST_ZIG to the Zig executable");
    let cc = zig_cc(&zig);
    let work = Workspace::new("zeo-macos-deployment");
    let c_source = work.write_file(
        "deployment.c",
        "#include <stdio.h>\nint answer(void) { fputs(\"deployment\\n\", stderr); return 42; }",
    );
    let macos15 = work.join("macos15.o");
    let native = work.join("native.o");
    success(
        &Command::new("xcrun")
            .args(["clang", "-mmacosx-version-min=15.0", "-c"])
            .arg(&c_source)
            .arg("-o")
            .arg(&macos15)
            .output()
            .unwrap(),
    );
    success(
        &Command::new(&zig)
            .args(["cc", "-c"])
            .env_remove("SDKROOT")
            .env_remove("MACOSX_DEPLOYMENT_TARGET")
            .arg(&c_source)
            .arg("-o")
            .arg(&native)
            .output()
            .unwrap(),
    );
    assert_eq!(minimum(&macos15), [15, 0, 0]);
    let floor = minimum(&macos15).max(minimum(&native));

    let archive = work.join("libdeployment.a");
    success(
        &Command::new(&zig)
            .args(["ar", "rcs"])
            .arg(&archive)
            .arg(&macos15)
            .output()
            .unwrap(),
    );
    let source = work
        .source("extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }");
    let image = work.executable();
    let build = |input: &Path, deployment: Option<&str>| {
        let mut command = common::zeo_bin();
        command
            .env("CC", &cc)
            .env_remove("SDKROOT")
            .env_remove("MACOSX_DEPLOYMENT_TARGET")
            .arg("build")
            .arg(&source)
            .args(["--native-target", "aarch64-macos", "--link-input"])
            .arg(input)
            .arg("-o")
            .arg(&image);
        if let Some(deployment) = deployment {
            command.env("MACOSX_DEPLOYMENT_TARGET", deployment);
        }
        command.output().unwrap()
    };

    success(&build(&archive, None));
    assert!(minimum(&image) >= floor);
    if minimum(&image) == minimum(&native) {
        assert_eq!(Command::new(&image).status().unwrap().code(), Some(42));
    }
    let before = std::fs::read(&image).unwrap();
    assert_preserved(
        &build(&macos15, Some("11.0")),
        &image,
        &before,
        "below the macOS",
    );
    let reported = build(&macos15, Some("15.0"));
    if floor > [15, 0, 0] {
        assert_preserved(&reported, &image, &before, "below the macOS");
    } else {
        success(&reported);
        assert_eq!(minimum(&image), [15, 0, 0]);
    }
    let [major, minor, patch] = floor;
    let requested = format!("{major}.{minor}.{}", patch + 1);
    success(&build(&archive, Some(&requested)));
    assert_eq!(minimum(&image), [major, minor, patch + 1]);
}
