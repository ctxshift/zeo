use crate::common;

use common::Workspace;

fn dependency_captures(report: &serde_json::Value) -> u64 {
    [
        "static_dependency_captures",
        "transcript_dependency_captures",
    ]
    .iter()
    .map(|key| report["counts"][key].as_u64().unwrap_or(0))
    .sum()
}

#[test]
fn reports_success_and_failure_without_changing_artifacts() {
    let workspace = Workspace::new("zeo-metrics");
    let source = workspace.write_file("main.zeo", "fn main() -> i32 { return 42; }");
    for timed in [false, true] {
        let mut command = common::zeo_bin();
        command
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(workspace.join(format!("{timed}.c")));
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
        std::fs::read(workspace.join("false.c")).unwrap(),
        std::fs::read(workspace.join("true.c")).unwrap()
    );
    std::fs::write(&source, "fn main() -> i32 { return false; }").unwrap();
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(workspace.join("bad.c"))
        .arg("--timings")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    let report: serde_json::Value = serde_json::from_str(stderr.lines().next().unwrap()).unwrap();
    assert_eq!(report["success"], false);
    assert!(!workspace.join("bad.c").exists());
}

fn warm_cache_metrics(
    label: &str,
    force_unvalidated: bool,
) -> (serde_json::Value, Vec<u8>, Vec<u8>) {
    let workspace = Workspace::new(&format!("zeo-cache-metrics-{label}"));
    let source = workspace.write_file("main.zeo", "fn main() -> i32 { return 42; }");
    let cache = workspace.join("cache");
    let extension = if cfg!(windows) { ".exe" } else { "" };
    let unvalidated_include = (force_unvalidated && cfg!(windows)).then(|| {
        let mut paths: Vec<_> =
            std::env::split_paths(&std::env::var_os("INCLUDE").unwrap_or_default()).collect();
        paths.push(workspace.join("missing include directory"));
        std::env::join_paths(paths).unwrap()
    });
    let unvalidated_compiler = (force_unvalidated && !cfg!(windows)).then(|| {
        let wrapper = workspace.join("cc-wrapper.sh");
        let real_cc = std::env::var("CC").unwrap_or_else(|_| String::from("cc"));
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"custom-wrapper 1.0\"\n  exit 0\nfi\nexec \"{real_cc}\" \"$@\"\n"
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        wrapper
    });
    let build = |name: &str, timed: bool| {
        let image = workspace.join(format!("{name}{extension}"));
        let mut command = common::zeo_bin();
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
        if let Some(compiler) = &unvalidated_compiler {
            command.env("CC", compiler);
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
        assert_eq!(
            std::process::Command::new(image).status().unwrap().code(),
            Some(42)
        );
    }
    let timed_bytes = std::fs::read(timed_image).unwrap();
    let untimed_bytes = std::fs::read(untimed_image).unwrap();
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
    let used_sdk_transcript =
        cfg!(target_os = "macos") && warm["counts"]["dependency_validations"] == 1;
    if used_sdk_transcript {
        assert!(
            warm["phases_seconds"]["native_dependency_validation"]
                .as_f64()
                .is_some(),
            "missing native_dependency_validation: {warm}"
        );
    } else {
        assert!(
            warm["counts"].get("dependency_validations").is_none(),
            "{warm}"
        );
        assert!(
            warm["phases_seconds"]
                .get("native_dependency_validation")
                .is_none(),
            "unexpected native_dependency_validation: {warm}"
        );
        assert_eq!(warm["counts"]["static_dependency_validations"], 1);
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

#[test]
fn reports_dependency_validation_for_reused_objects() {
    let workspace = Workspace::new("zeo-static-validation-metrics");
    workspace.write_file(
        "math/answer.zeo",
        "pub fn answer(value: i32) -> i32 { return value + 2; }\n",
    );
    let main = workspace.write_file(
        "main.zeo",
        "use math;\nfn main() -> i32 { return math.answer(40); }\n",
    );
    let cache = workspace.join("cache");
    let extension = if cfg!(windows) { ".exe" } else { "" };
    let image = workspace.join(format!("app{extension}"));

    let run_build = || {
        let output = common::zeo_bin()
            .arg("build")
            .arg(&main)
            .arg("-o")
            .arg(&image)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--profile")
            .arg("iteration")
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stderr).unwrap()
    };

    let cold = run_build();
    let warm = run_build();
    workspace.write_file(
        "math/answer.zeo",
        "pub fn answer(value: i32) -> i32 { return value + 1 + 1; }\n",
    );
    let private_edit = run_build();

    assert_eq!(warm["counts"]["reused_objects"], 2, "{warm}");
    assert_eq!(private_edit["counts"]["reused_objects"], 1);
    assert_eq!(private_edit["counts"]["compiled_objects"], 1);
    if cfg!(target_os = "macos") {
        assert_eq!(dependency_captures(&cold), 2);
        assert_eq!(dependency_captures(&private_edit), 1);
        return;
    }
    for report in [&cold, &warm, &private_edit] {
        assert!(
            report["counts"].get("dependency_validations").is_none(),
            "unexpected preprocessor replay validation: {report}"
        );
        assert!(
            report["phases_seconds"]
                .get("native_dependency_validation")
                .is_none(),
            "unexpected native_dependency_validation phase: {report}"
        );
    }
    assert_eq!(cold["counts"]["static_dependency_captures"], 2);
    assert_eq!(cold["counts"]["static_dependency_validations"], 2);
    assert_eq!(warm["counts"]["static_dependency_validations"], 2);
    assert_eq!(private_edit["counts"]["static_dependency_captures"], 1);
    assert_eq!(private_edit["counts"]["static_dependency_validations"], 3);
}

#[test]
fn reports_depfile_cache_reuse_across_clang_drivers_when_installed() {
    let mut drivers: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        let llvm = std::env::var_os("LIBCLANG_PATH")
            .map(std::path::PathBuf::from)
            .and_then(|path| {
                if path.is_dir() {
                    Some(path)
                } else {
                    path.parent().map(std::path::Path::to_path_buf)
                }
            })
            .unwrap_or_else(|| r"C:\Program Files\LLVM\bin".into());
        for name in ["clang.exe", "clang-cl.exe"] {
            let path = llvm.join(name);
            if path.is_file() {
                drivers.push(path);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let path = std::path::PathBuf::from("/usr/bin/clang");
        if path.is_file() {
            drivers.push(path);
        }
    }
    for (driver_idx, compiler) in drivers.into_iter().enumerate() {
        let workspace = Workspace::new(&format!("zeo-depfile-metrics-{driver_idx}"));
        workspace.write_file(
            "math/answer.zeo",
            "pub fn answer(value: i32) -> i32 { return value + 2; }\n",
        );
        let main = workspace.write_file(
            "main.zeo",
            "use math;\nfn main() -> i32 { return math.answer(40); }\n",
        );
        let cache = workspace.join("cache");
        let image = workspace.join(format!("app{}", std::env::consts::EXE_SUFFIX));
        let run_build = || {
            let output = common::zeo_bin()
                .arg("build")
                .arg(&main)
                .arg("-o")
                .arg(&image)
                .arg("--cache-dir")
                .arg(&cache)
                .arg("--profile")
                .arg("iteration")
                .arg("--timings")
                .env("CC", &compiler)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}: {}{}",
                compiler.display(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&output.stderr).unwrap()
        };

        let cold = run_build();
        assert_eq!(
            std::process::Command::new(&image).status().unwrap().code(),
            Some(42)
        );
        let warm = run_build();
        workspace.write_file(
            "math/answer.zeo",
            "pub fn answer(value: i32) -> i32 { return value + 1 + 2; }\n",
        );
        let private_edit = run_build();
        assert_eq!(
            std::process::Command::new(&image).status().unwrap().code(),
            Some(43)
        );

        assert_eq!(warm["counts"]["reused_objects"], 2);
        assert_eq!(private_edit["counts"]["reused_objects"], 1);
        assert_eq!(private_edit["counts"]["compiled_objects"], 1);
        if cfg!(target_os = "macos") {
            // The Darwin SDK can require transcript capture for a unit.
            assert_eq!(dependency_captures(&cold), 2);
            assert_eq!(dependency_captures(&private_edit), 1);
        } else {
            for report in [&cold, &warm, &private_edit] {
                assert!(
                    report["counts"].get("dependency_validations").is_none(),
                    "{}: {report}",
                    compiler.display()
                );
            }
            assert_eq!(cold["counts"]["static_dependency_captures"], 2);
            assert_eq!(warm["counts"]["static_dependency_validations"], 2);
            assert_eq!(private_edit["counts"]["static_dependency_captures"], 1);
        }
    }
}
