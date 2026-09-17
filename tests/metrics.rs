use std::process::Command;

#[test]
fn reports_success_and_failure_without_changing_artifacts() {
    let root = std::env::temp_dir().join(format!("zeo metrics {}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("main.zeo");
    std::fs::write(&source, "fn main() -> i32 { return 42; }").unwrap();
    for timed in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_zeo"));
        command
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(root.join(format!("{timed}.c")));
        if timed {
            command.arg("--timings");
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        if timed {
            let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
            assert_eq!(report["kind"], "zeo.timings.v1");
            assert_eq!(report["success"], true);
            assert_eq!(report["counts"]["source_files"], 1);
            assert!(report["phases_seconds"]["check"].as_f64().unwrap() >= 0.0);
        } else {
            assert!(output.stderr.is_empty());
        }
    }
    assert_eq!(
        std::fs::read(root.join("false.c")).unwrap(),
        std::fs::read(root.join("true.c")).unwrap()
    );
    std::fs::write(&source, "fn main() -> i32 { return false; }").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(root.join("bad.c"))
        .arg("--timings")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    let report: serde_json::Value = serde_json::from_str(stderr.lines().next().unwrap()).unwrap();
    assert_eq!(report["success"], false);
    assert!(!root.join("bad.c").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reports_warm_cache_traversal_without_changing_the_image() {
    let root = std::env::temp_dir().join(format!("zeo cache metrics {}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("main.zeo");
    let cache = root.join("cache");
    std::fs::write(&source, "fn main() -> i32 { return 42; }").unwrap();
    let extension = if cfg!(windows) { ".exe" } else { "" };
    let build = |name: &str, timed: bool| {
        let image = root.join(format!("{name}{extension}"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_zeo"));
        command
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&image)
            .arg("--cache-dir")
            .arg(&cache);
        if timed {
            command.arg("--timings");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (image, output.stderr)
    };

    let (_, cold_stderr) = build("cold", true);
    let cold: serde_json::Value = serde_json::from_slice(&cold_stderr).unwrap();
    assert_eq!(cold["kind"], "zeo.timings.v1");
    let (timed_image, warm_stderr) = build("timed", true);
    let warm: serde_json::Value = serde_json::from_slice(&warm_stderr).unwrap();
    for phase in [
        "generated_c_probe",
        "observation_load",
        "object_integrity",
        "link_input_digest",
        "final_image_publish",
    ] {
        assert!(
            warm["phases_seconds"][phase].as_f64().unwrap() >= 0.0,
            "missing phase {phase}: {warm}"
        );
    }
    for counter in [
        "generated_c_probes",
        "generated_c_files",
        "generated_c_bytes",
        "observation_loads",
        "observation_files",
        "observation_bytes",
        "integrity_checks",
        "integrity_content_files",
        "integrity_content_bytes",
        "integrity_sidecar_files",
        "integrity_sidecar_bytes",
        "link_input_files",
        "link_input_bytes",
        "final_image_publications",
        "final_image_files",
        "final_image_bytes",
    ] {
        assert!(
            warm["counts"][counter].as_u64().unwrap() > 0,
            "{counter}: {warm}"
        );
    }
    assert_eq!(warm["counts"]["generated_c_probes"], 1);
    assert_eq!(warm["counts"]["generated_c_files"], 1);
    assert_eq!(warm["counts"]["final_image_publications"], 1);

    let (untimed_image, untimed_stderr) = build("untimed", false);
    assert!(untimed_stderr.is_empty());
    assert_eq!(
        std::fs::read(timed_image).unwrap(),
        std::fs::read(untimed_image).unwrap()
    );
    std::fs::remove_dir_all(root).unwrap();
}
