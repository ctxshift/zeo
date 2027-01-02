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
    assert!(
        warm["phases_seconds"]["native_dependency_validation"]
            .as_f64()
            .is_some(),
        "{warm}"
    );
    if used_sdk_transcript {
        assert!(
            warm["phases_seconds"]["native_preprocessor_replay"]
                .as_f64()
                .is_some(),
            "missing native_preprocessor_replay: {warm}"
        );
    } else {
        assert!(
            warm["counts"].get("dependency_validations").is_none(),
            "{warm}"
        );
        assert!(
            warm["phases_seconds"]
                .get("native_preprocessor_replay")
                .is_none(),
            "unexpected native_preprocessor_replay: {warm}"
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

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn apple_search_build(
    workspace: &Workspace,
    name: &str,
    search_path: &std::ffi::OsStr,
    expected: i32,
) -> serde_json::Value {
    let mut command = common::zeo_bin();
    command.env_clear().current_dir(&workspace.0);
    if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
        command.env("DEVELOPER_DIR", developer);
    }
    let output = command
        .env("CC", "/usr/bin/clang")
        .env("PATH", "/usr/bin:/bin")
        .env(name, search_path)
        .args([
            "build",
            "package.toml",
            "-o",
            "program",
            "--explain",
            "--timings",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{name}: {stderr}");
    assert_eq!(
        workspace.run_exe().code(),
        Some(expected),
        "{name}: {stderr}"
    );
    serde_json::from_str::<serde_json::Value>(stderr.lines().last().unwrap()).unwrap()["counts"]
        .clone()
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn write_apple_search_package(workspace: &Workspace, program: &str, native_source: &str) {
    workspace.write_file(
        "package.toml",
        "manifest-version = 1\nnative-sources = ['src/answer.c']\n\
         [package]\nname = 'apple-search'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file("src/app/main.zeo", program);
    workspace.write_file("src/answer.c", native_source);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_native_sdk_headers_reuse_lookup_proof_and_notice_shadowing() {
    let workspace = Workspace::new("zeo-apple-native-lookups");
    write_apple_search_package(
        &workspace,
        "extern C fn answer() -> i32;\nfn main() -> i32 { unsafe { return answer(); } }",
        "#include <stdint.h>\n\
         #if __has_include(<zeo_native_answer.h>)\n\
         #include <zeo_native_answer.h>\n\
         #else\n\
         #define ZEO_ANSWER 42\n\
         #endif\n\
         int answer(void) { return (int32_t)ZEO_ANSWER; }\n",
    );
    let include = workspace.join("include");
    std::fs::create_dir(&include).unwrap();
    let build = |expected| apple_search_build(&workspace, "CPATH", include.as_os_str(), expected);
    build(42);
    let warm = build(42);
    assert_eq!(warm["native_source_objects_reused"], 1, "{warm}");
    assert_eq!(warm["links"], 0, "{warm}");
    assert!(warm["dependency_validations"].is_null(), "{warm}");

    workspace.write_file("include/zeo_native_answer.h", "#define ZEO_ANSWER 43\n");
    let changed = build(43);
    assert_eq!(changed["native_source_objects_compiled"], 1, "{changed}");
    assert_eq!(build(43)["links"], 0);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_native_carriage_return_splices_replay_header_lookups() {
    let workspace = Workspace::new("zeo-apple-cr-splice");
    write_apple_search_package(
        &workspace,
        "extern C fn answer() -> i32;\nfn main() -> i32 { unsafe { return answer(); } }",
        "#if __has_include(<stdint.h>)\r#endif\r#if __has_inclu\\\rde(\"marker.h\")\r\
         int answer(void) { return 43; }\r#else\rint answer(void) { return 42; }\r#endif\r",
    );
    let include = workspace.join("include");
    std::fs::create_dir(&include).unwrap();
    let build = |expected| apple_search_build(&workspace, "CPATH", include.as_os_str(), expected);
    build(42);
    let warm = build(42);
    assert_eq!(warm["native_source_objects_reused"], 1, "{warm}");
    assert!(
        warm["dependency_validations"].as_u64().unwrap_or(0) > 0,
        "{warm}"
    );
    workspace.write_file("include/marker.h", "");
    let changed = build(43);
    assert_eq!(changed["native_source_objects_compiled"], 1, "{changed}");
    assert_eq!(build(43)["links"], 0);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_generated_units_share_lookup_validation() {
    use std::fmt::Write as _;

    let workspace = Workspace::new("zeo-apple-generated-lookups");
    workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'apple-generated-lookups'\n\
         version = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\n\
         root-module = 'app'\n",
    );
    std::fs::create_dir(workspace.join("early")).unwrap();
    // Clang's first search root and its trimmed sibling are different directories.
    std::fs::create_dir(workspace.join("early ")).unwrap();
    let header = |result| {
        format!(
            "#pragma clang system_header\n#include_next <stdint.h>\n\
             #if __has_include(<zeo_optional_lookup.h>)\n\
             #undef UINT64_C\n#define UINT64_C(x) ((x) == 42 ? {result}ULL : x##ULL)\n#endif\n"
        )
    };
    let late = workspace.write_file("late/stdint.h", &header(43));
    let cpath = std::env::join_paths([workspace.join("early "), workspace.join("late")]).unwrap();
    let build = |expected| apple_search_build(&workspace, "CPATH", &cpath, expected);
    let write_units = |count| {
        let mut imports = String::new();
        let mut expression = String::from("42");
        for index in 0..count {
            let name = format!("unit{index}");
            workspace.write_file(
                format!("src/{name}/value.zeo"),
                "pub fn value() -> i32 { return 0; }",
            );
            writeln!(imports, "use {name};").unwrap();
            write!(expression, " + {name}.value()").unwrap();
        }
        workspace.write_file(
            "src/app/main.zeo",
            &format!("{imports}fn main() -> i32 {{ return {expression}; }}"),
        );
    };
    let assert_warm = |counts: &serde_json::Value, units| {
        assert_eq!(counts["c_units"], units, "{counts}");
        assert_eq!(counts["reused_objects"], units, "{counts}");
        assert_eq!(counts["static_dependency_validations"], units, "{counts}");
        assert_eq!(counts["native_toolchain_probe_hits"], 1, "{counts}");
        assert_eq!(counts["links"], 0, "{counts}");
        assert_eq!(counts["reused_links"], 1, "{counts}");
        assert!(counts.get("compiled_objects").is_none(), "{counts}");
        assert!(counts.get("dependency_validations").is_none(), "{counts}");
    };

    write_units(1);
    assert_eq!(build(42)["links"], 1);
    let small = build(42);
    assert_warm(&small, 2);
    write_units(10);
    assert_eq!(build(42)["links"], 1);
    let large = build(42);
    assert_warm(&large, 11);
    assert_eq!(
        small["native_toolchain_watch_paths"], large["native_toolchain_watch_paths"],
        "{small}\n{large}",
    );
    assert_eq!(
        large["native_dependency_search_paths"].as_u64().unwrap()
            - small["native_dependency_search_paths"].as_u64().unwrap(),
        if common::self_hosted_cache() {
            9
        } else {
            2 * 9
        },
        "{small}\n{large}",
    );

    // The file was absent during capture. Adding it changes a query without
    // editing any existing file or replacing any include directory.
    workspace.write_file("early /zeo_optional_lookup.h", "");
    assert_eq!(build(43)["compiled_objects"], 11);
    assert_warm(&build(43), 11);

    let modified = std::fs::metadata(&late).unwrap().modified().unwrap();
    std::fs::write(&late, header(44)).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(late)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(build(44)["compiled_objects"], 11);
    assert_warm(&build(44), 11);

    workspace.write_file("early /stdint.h", &header(45));
    assert_eq!(build(45)["compiled_objects"], 11);
    assert_warm(&build(45), 11);

    let computed_query = header(46).replace(
        "#if __has_include(<zeo_optional_lookup.h>)",
        "#define LOOKUP_HEADER <zeo_optional_lookup.h>\n#if __has_include(LOOKUP_HEADER)",
    );
    workspace.write_file("early /stdint.h", &computed_query);
    assert_eq!(build(46)["compiled_objects"], 11);
    let replay = build(46);
    assert_eq!(replay["dependency_validations"], 11, "{replay}");
    assert_eq!(replay["links"], 0, "{replay}");
    assert!(replay.get("compiled_objects").is_none(), "{replay}");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_generated_lookup_preserves_literal_framework_suffix_and_rejects_line_delimiters() {
    for (directory, can_reuse) in [
        ("include (framework directory)", true),
        ("include\r", false),
        ("include\n", false),
    ] {
        let workspace = Workspace::new("zeo-apple-include-spelling");
        workspace.write_file(
            "package.toml",
            "manifest-version = 1\n[package]\nname = 'apple-include-spelling'\n\
             version = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\n\
             root-module = 'app'\n",
        );
        workspace.write_file("src/app/main.zeo", "fn main() -> i32 { return 42; }\n");
        // Both the literal directory and the misleading stripped spelling exist.
        std::fs::create_dir(workspace.join("include")).unwrap();
        let include = workspace.join(directory);
        std::fs::create_dir(&include).unwrap();
        let build =
            |expected| apple_search_build(&workspace, "CPATH", include.as_os_str(), expected);
        assert_eq!(build(42)["compiled_objects"], 1);
        let warm = build(42);
        if can_reuse {
            assert_eq!(warm["native_toolchain_probe_hits"], 1, "{warm}");
            assert_eq!(warm["static_dependency_validations"], 1, "{warm}");
            assert_eq!(warm["links"], 0, "{warm}");
            assert!(warm.get("compiled_objects").is_none(), "{warm}");
        } else {
            assert_eq!(warm["compiled_objects"], 1, "{directory:?}: {warm}");
            assert!(warm.get("native_toolchain_probe_hits").is_none(), "{warm}");
            assert!(
                warm.get("static_dependency_validations").is_none(),
                "{warm}"
            );
        }

        workspace.write_file(
            include.join("stdint.h"),
            "#pragma clang system_header\n#include_next <stdint.h>\n\
             #undef UINT64_C\n#define UINT64_C(x) ((x) == 42 ? 43ULL : x##ULL)\n",
        );
        let changed = build(43);
        assert_eq!(changed["compiled_objects"], 1, "{directory:?}: {changed}");
        assert_eq!(changed["links"], 1, "{directory:?}: {changed}");
        assert_eq!(
            build(43)["compiled_objects"].as_u64().unwrap_or(0),
            u64::from(!can_reuse),
            "{directory:?}",
        );
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_framework_header_is_invalidated_by_a_regular_include_shadow() {
    let workspace = Workspace::new("zeo-apple-framework-search");
    write_apple_search_package(
        &workspace,
        "extern C fn answer() -> i32;\nfn main() -> i32 { unsafe { return answer(); } }",
        "#include <Security/AuthorizationTags.h>\n\
         int answer(void) { return sizeof(kAuthorizationEnvironmentUsername); }\n",
    );
    let build =
        |expected| apple_search_build(&workspace, "CPATH", workspace.0.as_os_str(), expected);
    assert_eq!(build(9)["links"], 1);
    assert_eq!(build(9)["links"], 0);
    workspace.write_file(
        "Security/AuthorizationTags.h",
        "#define kAuthorizationEnvironmentUsername \"a\"\n",
    );
    let shadow = build(2);
    assert_eq!(shadow["native_toolchain_probe_hits"], 1, "{shadow}");
    assert_eq!(shadow["native_source_objects_compiled"], 1, "{shadow}");
    assert_eq!(shadow["links"], 1, "{shadow}");
    assert_eq!(build(2)["links"], 0);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_library_search_reuses_probes_and_notices_a_new_earlier_library() {
    // The link snapshot checks the ancestors of missing library candidates.
    // Keep this search path away from the temporary directory shared by tests.
    let test_binary = std::env::current_exe().unwrap();
    let scratch = test_binary
        .parent()
        .unwrap()
        .join(format!("zeo-apple-library-search-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let workspace = Workspace(scratch);
    write_apple_search_package(
        &workspace,
        "extern C fn cosine() -> f64;\n\
         fn main() -> i32 { unsafe { if cosine() == 1.0 { return 40; } return 41; } }",
        "#include <math.h>\ndouble cosine(void) { volatile double input = 0.0; return cos(input); }\n",
    );
    let build = |expected| {
        apple_search_build(
            &workspace,
            "LIBRARY_PATH",
            workspace.0.as_os_str(),
            expected,
        )
    };
    let cold = build(40);
    assert_eq!(cold["native_toolchain_probes"], 1, "{cold}");
    assert_eq!(cold["links"], 1, "{cold}");
    workspace.write_file("unrelated.txt", "An unrelated directory entry.\n");
    for _ in 0..2 {
        let warm = build(40);
        assert_eq!(warm["native_toolchain_probe_hits"], 1, "{warm}");
        assert_eq!(warm["links"], 0, "{warm}");
        assert!(warm.get("compiled_objects").is_none(), "{warm}");
    }

    let library = workspace.write_file("override.c", "double cos(double x) { return x; }\n");
    let output = std::process::Command::new("/usr/bin/clang")
        .args([
            "-dynamiclib",
            "-Xlinker",
            "-install_name",
            "-Xlinker",
            "@loader_path/libm.dylib",
        ])
        .arg(library)
        .arg("-o")
        .arg(workspace.join("libm.dylib"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let shadow = build(41);
    assert_eq!(shadow["native_toolchain_probe_hits"], 1, "{shadow}");
    assert!(shadow.get("compiled_objects").is_none(), "{shadow}");
    assert_eq!(shadow["links"], 1, "{shadow}");
    assert_eq!(build(41)["links"], 0);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_probe_reuses_include_directories_that_contain_build_outputs() {
    let sdk = std::process::Command::new("/usr/bin/xcrun")
        .arg("--show-sdk-path")
        .output()
        .unwrap();
    assert!(sdk.status.success());
    let sdk = std::str::from_utf8(&sdk.stdout).unwrap().trim();

    for variable in ["CPATH", "C_INCLUDE_PATH"] {
        let workspace = Workspace::new("zeo-apple-probe-include");
        workspace.write_file(
            "package.toml",
            "manifest-version = 1\nnative-sources = ['src/answer.c']\n\
             [package]\nname = 'apple-probe-include'\nversion = '0.1.0'\nsource-root = 'src'\n\
             [targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
        );
        workspace.write_file(
            "src/app/main.zeo",
            "extern C fn answer() -> i32;\nfn main() -> i32 { unsafe { return answer(); } }",
        );
        workspace.write_file(
            "src/answer.c",
            "#include <probe_answer.h>\nint answer(void) { return ANSWER; }\n",
        );
        workspace.write_file("fallback/probe_answer.h", "#define ANSWER 41\n");
        let include = std::env::join_paths([
            workspace.join("missing"),
            workspace.0.clone(),
            workspace.join("fallback"),
        ])
        .unwrap();
        let build = |status| {
            let mut command = common::zeo_bin();
            command.env_clear().current_dir(&workspace.0);
            if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
                command.env("DEVELOPER_DIR", developer);
            }
            let output = command
                .env("CC", "/usr/bin/clang")
                .env("PATH", "/usr/bin:/bin")
                .env("SDKROOT", sdk)
                .env(variable, &include)
                .args([
                    "build",
                    "package.toml",
                    "-o",
                    "program",
                    "--explain",
                    "--timings",
                ])
                .output()
                .unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(output.status.success(), "{variable}: {stderr}");
            assert_eq!(
                workspace.run_exe().code(),
                Some(status),
                "{variable}: {stderr}"
            );
            serde_json::from_str::<serde_json::Value>(stderr.lines().last().unwrap()).unwrap()["counts"]
                .clone()
        };

        assert_eq!(build(41)["native_toolchain_probes"], 1);
        for _ in 0..2 {
            let warm = build(41);
            assert_eq!(warm["native_toolchain_probe_hits"], 1, "{variable}: {warm}");
            assert_eq!(warm["links"], 0, "{variable}: {warm}");
            assert!(
                !warm.as_object().unwrap().contains_key("compiled_objects"),
                "{variable}: {warm}"
            );
        }

        workspace.write_file("probe_answer.h", "#define ANSWER 42\n");
        let shadowed = build(42);
        assert_eq!(
            shadowed["native_toolchain_probe_hits"], 1,
            "{variable}: {shadowed}"
        );
        assert_eq!(
            shadowed["native_source_objects_compiled"], 1,
            "{variable}: {shadowed}"
        );
        assert_eq!(shadowed["links"], 1, "{variable}: {shadowed}");
        assert_eq!(build(42)["links"], 0);

        workspace.write_file("missing/probe_answer.h", "#define ANSWER 43\n");
        let new_root = build(43);
        assert_eq!(
            new_root["native_toolchain_probes"], 1,
            "{variable}: {new_root}"
        );
        assert_eq!(new_root["links"], 1, "{variable}: {new_root}");
        assert_eq!(build(43)["links"], 0);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_iteration_reuses_probes_header_hashes_and_linked_image() {
    let workspace = Workspace::new("zeo-apple-link-reuse");
    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\nnative-sources = ['src/left.c', 'src/right.c']\n\
         [package]\nname = 'apple-cache'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "src/app/main.zeo",
        "extern C fn left() -> i32;\nextern C fn right() -> i32;\n\
         fn main() -> i32 { unsafe { return left() + right(); } }",
    );
    let header = workspace.write_file("src/shared.h", "#define ANSWER 21\n");
    let left = workspace.write_file(
        "src/left.c",
        "#include \"shared.h\"\nint left(void) { return ANSWER; }\n",
    );
    workspace.write_file(
        "src/right.c",
        "#include \"shared.h\"\nint right(void) { return ANSWER; }\n",
    );
    let sdk = std::process::Command::new("/usr/bin/xcrun")
        .arg("--show-sdk-path")
        .output()
        .unwrap();
    assert!(sdk.status.success());
    let sdk = std::str::from_utf8(&sdk.stdout).unwrap().trim();

    let cache = workspace.join("cache");
    let image = workspace.executable();
    let build = |status| {
        let mut command = common::zeo_bin();
        command.env_clear();
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        let output = command
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin")
            .env("SDKROOT", sdk)
            .args(["build", "--profile", "iteration", "--explain", "--timings"])
            .arg(&manifest)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("-o")
            .arg(&image)
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stderr}");
        assert_eq!(
            std::process::Command::new(&image).status().unwrap().code(),
            Some(status)
        );
        serde_json::from_str::<serde_json::Value>(stderr.lines().last().unwrap()).unwrap()
    };
    let record = |dir: &str| {
        std::fs::read_dir(cache.join(dir))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "json"))
            .unwrap()
    };
    let cold = build(42);
    assert_eq!(cold["counts"]["links"], 1, "{cold}");
    assert_eq!(cold["counts"]["native_toolchain_probes"], 1, "{cold}");
    let warm = build(42);
    assert_eq!(warm["counts"]["links"], 0, "{warm}");
    assert_eq!(warm["counts"]["native_toolchain_probe_hits"], 1, "{warm}");
    assert!(
        warm["counts"].get("native_toolchain_probes").is_none(),
        "{warm}"
    );
    assert_eq!(warm["counts"]["native_source_objects_reused"], 2, "{warm}");
    let mut targets = std::collections::BTreeSet::new();
    let mut include_files = |closure: &serde_json::Value| {
        for file in closure["files"].as_array().unwrap() {
            targets.insert(file["target"].as_str().unwrap().to_owned());
        }
        if let Some(proof) = closure["compile_proof"].as_object() {
            let source = &proof.values().next().unwrap()["source"];
            targets.insert(source["target"].as_str().unwrap().to_owned());
        }
    };
    for dir in ["native-objects", "object-closures"] {
        for entry in std::fs::read_dir(cache.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let value: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                include_files(if dir == "native-objects" {
                    &value["closure"]
                } else {
                    &value
                });
            }
        }
    }
    let link_record = record("links");
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&link_record).unwrap()).unwrap();
    include_files(&value[1]);
    assert_eq!(warm["counts"]["fingerprint_files"], targets.len(), "{warm}");

    std::fs::write(&link_record, b"[]").unwrap();
    assert_eq!(build(42)["counts"]["links"], 1);
    assert_eq!(build(42)["counts"]["links"], 0);
    let cached_image = link_record.with_extension("bin");
    // A valid new sidecar can survive an interruption before its link record is published.
    std::fs::write(&cached_image, b"stale image").unwrap();
    std::fs::write(
        cached_image.with_extension("bin.sha256"),
        zeo_build::fingerprint::bytes(b"stale image"),
    )
    .unwrap();
    assert_eq!(build(42)["counts"]["links"], 1);
    assert_eq!(build(42)["counts"]["links"], 0);
    let probe_record = record("native-probes");
    std::fs::write(&probe_record, b"{}").unwrap();
    let repaired = build(42);
    assert_eq!(
        repaired["counts"]["native_toolchain_probes"], 1,
        "{repaired}"
    );

    let modified = std::fs::metadata(&header).unwrap().modified().unwrap();
    std::fs::write(&header, "#define ANSWER 22\n").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&header)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let changed = build(44);
    assert_eq!(
        changed["counts"]["native_source_objects_compiled"], 2,
        "{changed}"
    );
    assert_eq!(changed["counts"]["links"], 1, "{changed}");
    assert_eq!(build(44)["counts"]["links"], 0);
    std::fs::write(
        left,
        "#include \"shared.h\"\nint left(void) { return 23    ; }\n",
    )
    .unwrap();
    assert_eq!(build(45)["counts"]["links"], 1);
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
                .get("native_preprocessor_replay")
                .is_none(),
            "unexpected native_preprocessor_replay phase: {report}"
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
