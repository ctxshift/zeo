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

fn warm_cache_metrics(
    label: &str,
    force_unvalidated: bool,
) -> (serde_json::Value, Vec<u8>, Vec<u8>) {
    let root =
        std::env::temp_dir().join(format!("zeo cache metrics {label} {}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("main.zeo");
    let cache = root.join("cache");
    std::fs::write(&source, "fn main() -> i32 { return 42; }").unwrap();
    let extension = if cfg!(windows) { ".exe" } else { "" };
    let unvalidated_include = (force_unvalidated && cfg!(windows)).then(|| {
        let mut paths: Vec<_> =
            std::env::split_paths(&std::env::var_os("INCLUDE").unwrap_or_default()).collect();
        paths.push(root.join("missing include directory"));
        std::env::join_paths(paths).unwrap()
    });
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
        if let Some(include) = &unvalidated_include {
            command.env("INCLUDE", include);
        }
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
    for phase in ["observation_load", "final_image_publish"] {
        assert!(
            warm["phases_seconds"][phase].as_f64().unwrap() >= 0.0,
            "missing phase {phase}: {warm}"
        );
    }
    for counter in [
        "observation_loads",
        "observation_files",
        "observation_bytes",
        "final_image_publications",
        "final_image_files",
        "final_image_bytes",
    ] {
        assert!(
            warm["counts"][counter].as_u64().unwrap() > 0,
            "{counter}: {warm}"
        );
    }
    assert_eq!(warm["counts"]["final_image_publications"], 1);

    let (untimed_image, untimed_stderr) = build("untimed", false);
    assert!(untimed_stderr.is_empty());
    for image in [&timed_image, &untimed_image] {
        assert_eq!(Command::new(image).status().unwrap().code(), Some(42));
    }
    let timed_bytes = std::fs::read(timed_image).unwrap();
    let untimed_bytes = std::fs::read(untimed_image).unwrap();
    std::fs::remove_dir_all(root).unwrap();
    (warm, timed_bytes, untimed_bytes)
}

fn assert_verified_object_hit(warm: &serde_json::Value) {
    assert!(
        warm["phases_seconds"]["object_integrity"].as_f64().unwrap() >= 0.0,
        "missing object_integrity: {warm}"
    );
    for skipped in ["generated_c_probe", "link_input_digest"] {
        assert!(
            warm["phases_seconds"].get(skipped).is_none(),
            "{skipped}: {warm}"
        );
    }
    for counter in [
        "integrity_checks",
        "integrity_content_files",
        "integrity_content_bytes",
        "integrity_sidecar_files",
        "integrity_sidecar_bytes",
        "reused_object_digests",
    ] {
        assert!(
            warm["counts"][counter].as_u64().unwrap() > 0,
            "{counter}: {warm}"
        );
    }
    for skipped in [
        "generated_c_probes",
        "generated_c_files",
        "generated_c_bytes",
        "object_observation_loads",
        "link_input_files",
        "link_input_bytes",
    ] {
        assert!(warm["counts"].get(skipped).is_none(), "{skipped}: {warm}");
    }
    assert_eq!(warm["counts"]["observation_loads"], 2);
    assert_eq!(warm["counts"]["reused_objects"], 1);
    assert_eq!(warm["counts"]["reused_object_digests"], 1);
}

fn assert_unvalidated_toolchain_fallback(warm: &serde_json::Value) {
    for phase in ["generated_c_probe", "link_input_digest", "native_compile"] {
        assert!(
            warm["phases_seconds"][phase].as_f64().unwrap() >= 0.0,
            "missing phase {phase}: {warm}"
        );
    }
    for (counter, expected) in [
        ("compiled_objects", 1),
        ("generated_c_probes", 1),
        ("generated_c_files", 1),
        ("object_observation_loads", 1),
        ("link_input_files", 1),
    ] {
        assert_eq!(warm["counts"][counter], expected, "{counter}: {warm}");
    }
    for skipped in ["reused_objects", "reused_object_digests", "reused_links"] {
        assert!(warm["counts"].get(skipped).is_none(), "{skipped}: {warm}");
    }
    assert_eq!(warm["counts"]["observation_loads"], 3);
}

#[test]
fn reports_warm_cache_traversal_without_changing_the_image() {
    let (warm, timed_image, untimed_image) = warm_cache_metrics("ambient", false);
    if warm["counts"]["reused_objects"].as_u64() == Some(1) {
        assert_verified_object_hit(&warm);
        if warm["counts"]["reused_links"].as_u64() == Some(1) {
            assert_eq!(timed_image, untimed_image);
        } else {
            // Some supported MSVC releases accept LINKREPROFULLPATHRSP but
            // report only explicit objects, omitting default libraries. Zeo
            // still reuses the validated object closure, but conservatively
            // relinks instead of claiming an incomplete image closure.
            assert_eq!(warm["counts"]["links"], 1);
        }
    } else {
        assert_unvalidated_toolchain_fallback(&warm);
    }
}

#[test]
fn reports_unvalidated_toolchain_fallback() {
    let (warm, _, _) = warm_cache_metrics("unvalidated", true);
    assert_unvalidated_toolchain_fallback(&warm);
}
