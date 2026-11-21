use crate::common;
use common::wasi::{Trial, installed_tools};
use std::process::Command;

#[test]
fn named_wasi_tests_run_in_separate_components_with_source_diagnostics() {
    let Some(_) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    std::fs::create_dir_all(trial.0.join("src/testing")).unwrap();
    std::fs::write(
        trial.0.join("src/testing/testing.zeo"),
        "pub fn expect(value: bool) -> Result<void, i32> { if !value { return Result.Err(1); } return Result.Ok; }\n",
    ).unwrap();
    trial.source(
        "use testing;\nfn secret() -> i32 { return 42; }\nfn zero() -> i32 { return 0; }\ntest \"passes\" { try testing.expect(secret() == 42); }\ntest \"fails\" { try testing.expect(false); }\ntest \"trap\" { const value = 1 / zero(); try testing.expect(value == 0); }\n",
    );
    let list = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--list"])
        .output()
        .unwrap();
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let listed = String::from_utf8_lossy(&list.stdout);
    assert!(listed.contains("app::main::passes"), "{listed}");
    assert!(listed.contains("app::main::fails"), "{listed}");

    let pass = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--filter", "passes"])
        .output()
        .unwrap();
    assert!(
        pass.status.success(),
        "{}{}",
        String::from_utf8_lossy(&pass.stdout),
        String::from_utf8_lossy(&pass.stderr)
    );
    assert!(String::from_utf8_lossy(&pass.stdout).contains("1 passed; 0 failed"));
    assert!(
        std::fs::read_dir(trial.0.join("build/tests"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|extension| extension == "wasm"))
    );

    let failure = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--filter", "fails"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    let report = String::from_utf8_lossy(&failure.stdout);
    assert!(
        report.contains("FAIL app::main::fails: propagated Result error"),
        "{report}"
    );
    assert!(report.contains("main.zeo:5:"), "{report}");
    assert!(report.contains("try testing.expect(false)"), "{report}");

    let trap = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["test", "--target", "app", "--filter", "trap"])
        .output()
        .unwrap();
    assert!(!trap.status.success());
    let report = String::from_utf8_lossy(&trap.stdout);
    assert!(
        report.contains("FAIL app::main::trap: runtime trap; exit"),
        "{report}"
    );
    assert!(report.contains("main.zeo:6:"), "{report}");

    let mut manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    manifest.push_str("\n[targets.guest_checks]\nkind = 'component'\nroot-module = 'tests.guest'\nworld = 'wasi:cli/command@0.3.0'\nintegration-test = true\n");
    std::fs::write(trial.0.join("package.toml"), manifest).unwrap();
    std::fs::create_dir_all(trial.0.join("src/tests/guest")).unwrap();
    std::fs::write(
        trial.0.join("src/tests/guest/main.zeo"),
        "use testing;\ntest \"integration\" { try testing.expect(true); }\n",
    )
    .unwrap();
    let integration = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["test", "--target", "guest_checks", "--allow-dir"])
        .arg(format!("{}::/fixture", trial.0.display()))
        .args(["--allow-env", "GUEST_CHECK=1"])
        .output()
        .unwrap();
    assert!(
        integration.status.success(),
        "{}{}",
        String::from_utf8_lossy(&integration.stdout),
        String::from_utf8_lossy(&integration.stderr)
    );
    assert!(
        String::from_utf8_lossy(&integration.stdout).contains("PASS guest_checks::integration")
    );

    let invalid_net = common::zeo_bin()
        .current_dir(&trial.0)
        .args([
            "test",
            "--target",
            "guest_checks",
            "--allow-net",
            "example.com",
        ])
        .output()
        .unwrap();
    assert!(!invalid_net.status.success());
    assert!(String::from_utf8_lossy(&invalid_net.stderr).contains("--allow-net all"));
}

#[test]
fn component_packages_select_only_wasi_c_sources() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    std::fs::create_dir_all(trial.0.join("src/native")).unwrap();
    std::fs::write(
        trial.0.join("src/native/host.c"),
        "#error host source selected for WASI\n",
    )
    .unwrap();
    std::fs::write(
        trial.0.join("src/native/guest.c"),
        "int fixture_wasi_package_backend(void) { return 3; }\n",
    )
    .unwrap();
    std::fs::write(
        trial.0.join("src/native/common.c"),
        "int fixture_common_package_helper(void) { return 4; }\n",
    )
    .unwrap();
    for (host, archive) in [("windows-x64", "fake.lib"), ("linux-x64", "fake.a")] {
        let directory = trial.0.join("src/native/assets").join(host);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(archive), b"not a real host archive").unwrap();
    }
    trial.source("extern C fn fixture_wasi_package_backend() -> i32;\nextern C fn fixture_common_package_helper() -> i32;\nfn main() -> i32 { unsafe { const value = fixture_wasi_package_backend() + fixture_common_package_helper(); if value != 7 { return 1; } } return 0; }\n");
    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        format!("common-sources = ['src/native/common.c']\nnative-sources = ['src/native/host.c']\nwasi-sources = ['src/native/guest.c']\n{manifest}\n[native-assets.windows-x64]\nlink-inputs = ['src/native/assets/windows-x64/fake.lib']\n[native-assets.linux-x64]\nlink-inputs = ['src/native/assets/linux-x64/fake.a']\n"),
    ).unwrap();
    let artifact = trial.build("iteration");
    let ran = Command::new(&tools.runtime)
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );

    let manifest = std::fs::read_to_string(trial.0.join("package.toml")).unwrap();
    std::fs::write(
        trial.0.join("package.toml"),
        manifest.replace("wasi-sources = ['src/native/guest.c']\n", ""),
    )
    .unwrap();
    let missing = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["build", "--profile", "iteration"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no wasi-sources backend"));
    let inspection = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(!inspection.status.success());
    let message = String::from_utf8_lossy(&inspection.stderr);
    assert!(message.contains("no wasi-sources backend"), "{message}");
    assert!(message.contains("add a wasi-sources backend"), "{message}");
}

#[test]
fn builds_and_runs_a_preview_three_command_component() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    for _ in 0..2 {
        trial.build("iteration");
    }
    let lock = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["lock", "package.toml"])
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let locked = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["build", "--locked", "-o", "build/locked.wasm"])
        .output()
        .unwrap();
    assert!(
        locked.status.success(),
        "{}",
        String::from_utf8_lossy(&locked.stderr)
    );
    let artifact = trial.0.join("build/iteration.wasm");
    let binary = std::fs::read(&artifact).unwrap();
    assert!(binary.starts_with(b"\0asm\x0d\0\x01\0"));
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let wit = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(wit.status.success());
    assert!(
        String::from_utf8(wit.stdout)
            .unwrap()
            .contains("export wasi:cli/run@0.3.0;")
    );
}

#[test]
fn wasi_component_cache_reuses_valid_output_and_rebuilds_changed_or_damaged_inputs() {
    if installed_tools().is_none() {
        return;
    }
    let trial = Trial::new();
    let build = |profile: &str| {
        let output = common::zeo_bin()
            .current_dir(&trial.0)
            .args(["build", "--profile", profile, "--explain", "--timings"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(build("iteration").contains("link: linked"));
    let reused = build("iteration");
    assert!(reused.contains("link: reused"), "{reused}");
    assert!(reused.contains("\"wasm_backend\""), "{reused}");
    assert!(
        reused.contains("objects 0 reused, 0 compiled; link reused"),
        "{reused}"
    );

    trial.source("fn main() -> i32 { return 7; }\n");
    assert!(build("iteration").contains("link: linked"));
    assert!(build("shipping").contains("link: linked"));

    let directory = trial.0.join("build/.zeo-cache/wasm-components");
    for entry in std::fs::read_dir(directory).unwrap() {
        std::fs::write(entry.unwrap().path(), b"damaged cache entry").unwrap();
    }
    assert!(build("iteration").contains("link: linked"));
}

#[test]
fn zeo_run_requires_explicit_filesystem_environment_and_network_grants() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let command = common::zeo_bin()
        .current_dir(&trial.0)
        .arg("run")
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );

    let data = trial.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("hello.txt"), "hello").unwrap();
    let filesystem = trial.0.join("filesystem.c");
    std::fs::write(&filesystem, r#"#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(void) {
    FILE *file = fopen("/data/hello.txt", "rb");
    if (!file) return 7;
    char data[6] = {0};
    size_t count = fread(data, 1, 5, file);
    fclose(file);
    const char *value = getenv("ZEO_PROBE");
    return count == 5 && memcmp(data, "hello", 5) == 0 && value && strcmp(value, "yes") == 0 ? 0 : 8;
}"#).unwrap();
    let filesystem_component = trial.0.join("filesystem.wasm");
    let compile = Command::new(&tools.sdk)
        .arg("--target=wasm32-wasip3")
        .arg(&filesystem)
        .arg("-o")
        .arg(&filesystem_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let allowed = common::zeo_bin()
        .args(["run"])
        .arg(&filesystem_component)
        .arg("--allow-dir")
        .arg(&data)
        .args(["--allow-env", "ZEO_PROBE=yes"])
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let denied = common::zeo_bin()
        .args(["run"])
        .arg(&filesystem_component)
        .args(["--allow-env", "ZEO_PROBE=yes"])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!String::from_utf8_lossy(&denied.stderr).contains("WASI host grants"));
    let denied = common::zeo_bin()
        .args(["run"])
        .arg(&filesystem_component)
        .arg("--allow-dir")
        .arg(&data)
        .output()
        .unwrap();
    assert!(!denied.status.success());

    let application = trial.0.join("application_error.c");
    std::fs::write(
        &application,
        "#include <stdio.h>\nint main(void) { fputs(\"ordinary app error\\n\", stderr); return 17; }\n",
    )
    .unwrap();
    let application_component = trial.0.join("application_error.wasm");
    let compile = Command::new(&tools.sdk)
        .arg("--target=wasm32-wasip3")
        .arg(&application)
        .arg("-o")
        .arg(&application_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let failed = common::zeo_bin()
        .arg("run")
        .arg(&application_component)
        .arg("--allow-dir")
        .arg(&data)
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        String::from_utf8_lossy(&failed.stderr),
        "ordinary app error\n"
    );

    let network = trial.0.join("network.c");
    std::fs::write(
        &network,
        r#"#include <wasi/__generated_wasip3.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <errno.h>
#include <unistd.h>
int main(void) {
    wasip3_string_t name = {(uint8_t *)"localhost", 9};
    ip_name_lookup_list_ip_address_t addresses = {0};
    ip_name_lookup_error_code_t lookup_error = {0};
    if (!ip_name_lookup_resolve_addresses(&name, &addresses, &lookup_error)) return 4;
    if (!addresses.len) return 5;
    ip_name_lookup_list_ip_address_free(&addresses);
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return 2;
    struct sockaddr_in address = {0};
    address.sin_family = AF_INET;
    address.sin_port = htons(1);
    address.sin_addr.s_addr = htonl(0x7f000001);
    int result = connect(fd, (struct sockaddr *)&address, sizeof(address));
    int failure = errno;
    close(fd);
    return result == 0 || failure == ECONNREFUSED ? 0 : 3;
}"#,
    )
    .unwrap();
    let network_component = trial.0.join("network.wasm");
    let compile = Command::new(&tools.sdk)
        .arg("--target=wasm32-wasip3")
        .arg(&network)
        .arg("-o")
        .arg(&network_component)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let denied = common::zeo_bin()
        .arg("run")
        .arg(&network_component)
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(!String::from_utf8_lossy(&denied.stderr).contains("WASI host grants"));
    let allowed = common::zeo_bin()
        .arg("run")
        .arg(&network_component)
        .args(["--allow-net", "all"])
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let domain = common::zeo_bin()
        .arg("run")
        .arg(&network_component)
        .args(["--allow-net", "example.com"])
        .output()
        .unwrap();
    assert!(!domain.status.success());
    assert!(String::from_utf8_lossy(&domain.stderr).contains("full network inheritance"));
}

#[test]
fn wasm_guest_preserves_numeric_ownership_and_checked_failure_semantics() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    trial.source(
        r#"use intrinsic;
fn main() -> i32 {
    const valid: [u8; 4] = [240, 159, 152, 128];
    match intrinsic.text.parse_i64("-9223372036854775808") {
        Option.Some(n) => { if n != -9223372036854775807 - 1 { return 14; } }
        Option.None => return 15,
    }
    match intrinsic.text.parse_u64("18446744073709551616") {
        Option.Some(_) => return 16,
        Option.None => {}
    }
    const truncated: [u8; 3] = [240, 159, 152];
    match intrinsic.text.validate(&valid) {
        Result.Ok(text) => { if intrinsic.text.len(text) != 4 { return 11; } }
        Result.Err(_) => return 12,
    }
    match intrinsic.text.validate(&truncated) {
        Result.Ok(_) => return 13,
        Result.Err(_) => {}
    }
    const tiny: f32 = 1.401298464324817e-45;
    const zero: f32 = 0.0;
    const a: f32 = 1.00000011920928955078125;
    const b: f32 = 0.99999988079071044921875;
    const tiny64: f64 = 4.9406564584124654e-324;
    const max64: f64 = 1.7976931348623157e308;
    const c: f64 = 1.0000000000000002220446049250313080847263336181640625;
    const d: f64 = 0.9999999999999997779553950749686919152736663818359375;
    const wide: u128 = 18446744073709551616;
    if tiny <= zero || tiny * 0.5 != zero { return 1; }
    if !intrinsic.num.signbit(-zero) || intrinsic.num.signbit(zero) { return 2; }
    if intrinsic.num.to_bits(intrinsic.num.from_bits(f32, 0x80000000)) != 0x80000000 { return 9; }
    if intrinsic.num.to_bits(intrinsic.num.from_bits(f64, 0x7ff8000000001234)) != 0x7ff8000000001234 { return 10; }
    if intrinsic.num.fma(a, b, -1.0) != -1.4210854715202004e-14 { return 3; }
    if tiny64 <= 0.0 || tiny64 * 0.5 != 0.0 { return 6; }
    if !intrinsic.num.is_inf(max64 * 2.0) || !intrinsic.num.is_nan(0.0 / 0.0) { return 7; }
    if intrinsic.num.fma(c, d, -1.0) != -4.930380657631324e-32 { return 8; }
    if wide / 2 != 9223372036854775808 { return 4; }
    if !intrinsic.num.is_ok(intrinsic.num.exact(u8, 255)) { return 5; }
    return 0;
}"#,
    );
    for profile in ["debug", "iteration", "shipping"] {
        let artifact = trial.build(profile);
        let run = Command::new(&tools.runtime)
            .arg("run")
            .arg(&artifact)
            .output()
            .unwrap();
        assert_eq!(
            run.status.code(),
            Some(0),
            "{profile}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    trial.source(
        r"use intrinsic;
resource struct Handle { id: i32 }
fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } }
fn compute() -> Result<i32, i32> {
    const handle = Handle { id: 42 };
    const answer = handle.id;
    release(move handle);
    return Result.Ok(answer);
}
fn main() -> i32 {
    match compute() {
        Result.Ok(value) => { return value - 42; }
        Result.Err(_) => { return 1; }
    }
}",
    );
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    trial.source("fn divide(a: i32, b: i32) -> i32 { return a / b; } fn main() -> i32 { return divide(1, 0); }");
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(101));
    assert!(String::from_utf8_lossy(&run.stderr).contains("Zeo panic: division by zero"));

    trial.source("fn at(index: usize) -> i32 { const values = [1, 2]; return values[index]; } fn main() -> i32 { return at(2); }");
    let artifact = trial.build("iteration");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(101));
    assert!(String::from_utf8_lossy(&run.stderr).contains("Zeo panic: array index out of bounds"));
}

#[test]
fn wasm_target_rejects_host_ffi_and_shared_atomics_before_linking() {
    let trial = Trial::new();
    for (source, expected) in [
        (
            "extern C fn answer() -> i32; fn main() -> i32 { return 0; }",
            "C declarations on this target require package-local common-sources or wasi-sources",
        ),
        (
            "use intrinsic; static VALUE: AtomicI32 = intrinsic.atomic.i32(42); fn main() -> i32 { return intrinsic.atomic.load(&VALUE); }",
            "target does not provide declared lock-free 32-bit atomics",
        ),
    ] {
        trial.source(source);
        let check = common::zeo_bin()
            .current_dir(&trial.0)
            .args(["check", "package.toml", "--target", "app"])
            .output()
            .unwrap();
        assert!(!check.status.success());
        assert!(
            String::from_utf8_lossy(&check.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn dependency_c_backend_does_not_authorize_root_c_declarations() {
    let trial = Trial::new();
    let support = trial.0.join("support");
    std::fs::create_dir_all(support.join("src/native")).unwrap();
    std::fs::create_dir_all(support.join("src/api")).unwrap();
    std::fs::write(
        support.join("package.toml"),
        "manifest-version = 1\nwasi-sources = ['src/native/support.c']\n[package]\nname = 'support'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'support'\n",
    )
    .unwrap();
    std::fs::write(
        support.join("src/native/support.c"),
        "int support_answer(void) { return 42; }\n",
    )
    .unwrap();
    std::fs::write(
        support.join("src/api/api.zeo"),
        "extern C fn support_answer() -> i32;\npub fn answer() -> i32 { unsafe { return support_answer(); } }\n",
    )
    .unwrap();
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        format!("{text}\n[dependencies]\nsupport = {{ path = 'support' }}\n"),
    )
    .unwrap();
    trial.source("use support.api as api;\nextern C fn unauthorized() -> i32;\nfn main() -> i32 { return api.answer(); }\n");
    let lock = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["lock", "package.toml"])
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let check = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let message = String::from_utf8_lossy(&check.stderr);
    assert!(
        message.contains("C declarations on this target require package-local"),
        "{message}"
    );
    assert!(message.contains("unauthorized"), "{message}");

    trial.source("use support.api as api;\nexport C fn callback() -> i32 { return api.answer(); }\nfn main() -> i32 { return callback() - 42; }\n");
    let check = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}

#[test]
fn component_inspection_reports_host_imports_and_world_mismatches() {
    let Some(_) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let built = common::zeo_bin()
        .current_dir(&trial.0)
        .arg("build")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let inspected = common::zeo_bin()
        .current_dir(&trial.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let report = String::from_utf8(inspected.stdout).unwrap();
    assert!(report.contains("world: wasi:cli/command@0.3.0"), "{report}");
    assert!(report.contains("sha256: "), "{report}");
    assert!(report.contains("imports (host requirements):"), "{report}");
    assert!(report.contains("wasi:cli/run@0.3.0"), "{report}");
    let artifact = trial.0.join("build/app.wasm");
    let mismatch = common::zeo_bin()
        .args(["component", "inspect"])
        .arg(&artifact)
        .args(["--world", "wasi:cli/command@0.3.1"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("does not export wasi:cli/run@0.3.1")
    );
    let prerelease = common::zeo_bin()
        .args(["component", "inspect"])
        .arg(&artifact)
        .args(["--world", "wasi:cli/command@0.3.0-rc.1"])
        .output()
        .unwrap();
    assert!(!prerelease.status.success());
    assert!(String::from_utf8_lossy(&prerelease.stderr).contains("prerelease WIT version"));

    let custom = Trial::new();
    let manifest = custom.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("wasi:cli/command@0.3.0", "demo:inspect/app@0.1.0"),
    )
    .unwrap();
    std::fs::create_dir_all(custom.0.join("wit")).unwrap();
    std::fs::write(custom.0.join("wit/api.wit"), "package demo:inspect@0.1.0; world app { export answer: func() -> s32; } world other { export different: func() -> s32; }").unwrap();
    custom.source("pub fn answer() -> i32 { return 42; }");
    let built = common::zeo_bin()
        .current_dir(&custom.0)
        .arg("build")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let inspected = common::zeo_bin()
        .current_dir(&custom.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    assert!(String::from_utf8_lossy(&inspected.stdout).contains("answer:"));
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("demo:inspect/app@0.1.0", "demo:inspect/other@0.1.0"),
    )
    .unwrap();
    let wrong_world = common::zeo_bin()
        .current_dir(&custom.0)
        .args(["component", "inspect"])
        .output()
        .unwrap();
    assert!(!wrong_world.status.success());
    assert!(String::from_utf8_lossy(&wrong_world.stderr).contains("missing WIT export different:"));
}

#[test]
fn wasi_031_command_builds_with_patched_startup() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let trial = Trial::new();
    let manifest = trial.0.join("package.toml");
    let source = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, source.replace("command@0.3.0", "command@0.3.1")).unwrap();
    let checked = common::zeo_bin()
        .current_dir(&trial.0)
        .arg("check")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let artifact = trial.build("iteration");
    let wit = Command::new(&tools.validator)
        .args(["component", "wit"])
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        wit.status.success(),
        "{}",
        String::from_utf8_lossy(&wit.stderr)
    );
    let wit = String::from_utf8(wit.stdout).unwrap();
    assert!(wit.contains("export wasi:cli/run@0.3.1;"), "{wit}");
    assert!(!wit.contains("export wasi:cli/run@0.3.0;"), "{wit}");
    let run = Command::new(&tools.runtime)
        .arg("run")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
