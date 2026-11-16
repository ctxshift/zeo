mod common;

use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn erlc_available() -> bool {
    Command::new("erlc")
        .arg("-help")
        .output()
        .is_ok_and(|out| out.status.success())
}

#[test]
fn beam_spike_package_tests_and_erlc_end_to_end() {
    let root = repo_root();
    let manifest = root
        .join("examples")
        .join("beam_spike")
        .join("package.toml");

    let zeo_test = common::zeo_bin()
        .arg("test")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        zeo_test.status.success(),
        "zeo test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&zeo_test.stdout),
        String::from_utf8_lossy(&zeo_test.stderr)
    );
    let test_stdout = String::from_utf8_lossy(&zeo_test.stdout);
    assert!(test_stdout.contains("8 passed; 0 failed"), "{test_stdout}");

    if !erlc_available() {
        return;
    }

    let tmp = common::next_temp_dir("zeo-beam-spike");
    let fixtures_dir = root.join("examples").join("beam_spike").join("fixtures");
    let compile = Command::new("erlc")
        .arg("-o")
        .arg(&tmp)
        .arg(fixtures_dir.join("hello.erl"))
        .arg(fixtures_dir.join("fib.erl"))
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "erlc failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let hello_run = common::zeo_bin()
        .arg("run")
        .arg(&manifest)
        .arg("--")
        .arg(tmp.join("hello.beam"))
        .arg("answer")
        .output()
        .unwrap();
    assert!(
        hello_run.status.success(),
        "hello:answer/0 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&hello_run.stdout),
        String::from_utf8_lossy(&hello_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&hello_run.stdout).trim(), "42");

    let fib_run = common::zeo_bin()
        .arg("run")
        .arg(&manifest)
        .arg("--")
        .arg(tmp.join("fib.beam"))
        .arg("fib")
        .arg("20")
        .output()
        .unwrap();
    assert!(
        fib_run.status.success(),
        "fib:fib(20) failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&fib_run.stdout),
        String::from_utf8_lossy(&fib_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&fib_run.stdout).trim(), "6765");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn beam_spike_vm_emits_c_for_wasm32_freestanding() {
    let root = repo_root();
    let vm_src = root
        .join("examples")
        .join("beam_spike")
        .join("src")
        .join("vm")
        .join("mod.zeo");
    let tmp = common::next_temp_dir("zeo-beam-spike-wasm32");
    let out_c = tmp.join("vm_wasm32.c");

    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&vm_src)
        .arg("-o")
        .arg(&out_c)
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ])
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "emit-c failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&emit.stdout),
        String::from_utf8_lossy(&emit.stderr)
    );

    let emitted = std::fs::read_to_string(&out_c).unwrap();
    assert!(
        emitted.contains("ZEO_EXPORT int32_t beam_vm_run("),
        "{emitted}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
