use crate::common;
use common::Workspace;
use std::path::Path;
use std::process::Command;

#[test]
fn imported_constant_lengths_invalidate_cached_builds() {
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file(
        "app/main.zeo",
        "use sizes as count; fn main() -> i32 { const values: [i32; count.SIZE] = [21; count.SIZE]; if count.SIZE == 2 { return values[0] + values[1]; } return 43; }",
    );
    let constant = workspace.write_file("app/sizes/capacity.zeo", "pub const SIZE: usize = 2;");
    let build = workspace.build_program_cached(&workspace.0.join("app"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    common::write_source(&constant, "pub const SIZE: usize = 3;").unwrap();
    let build = workspace.build_program_cached(&workspace.0.join("app"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(43));
    common::write_source(constant, "private const SIZE: usize = 3;").unwrap();
    let build = workspace.build_program_cached(&workspace.0.join("app"));
    assert!(!build.status.success());
    assert!(String::from_utf8_lossy(&build.stderr).contains("compile-time constant"));
}

#[test]
fn reuses_objects_across_restart_and_rejects_stale_artifacts() {
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write_file("app/helper.zeo", "fn answer() -> i32 { return 42; }");
    let mut cache = workspace.0.join("cache");
    let build = |cache: &Path| {
        let output = common::zeo_bin()
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .arg("--cache-dir")
            .arg(cache)
            .arg("--explain")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };
    let cold = build(&cache);
    assert!(cold.contains("object /main.zeo: compiled"), "{cold}");
    assert_eq!(workspace.run_exe().code(), Some(42));
    let observations: Vec<_> = std::fs::read_dir(cache.join("observed"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86400),
                ))
                .unwrap();
            let modified = path.metadata().unwrap().modified().unwrap();
            (path, modified)
        })
        .collect();
    let warm = build(&cache);
    // Every call launches a fresh compiler process; no in-memory cache survives.
    if warm.contains("reuse disabled") {
        return;
    } // Unvalidated toolchains rebuild conservatively.
    assert!(warm.contains("check: reused"), "{warm}");
    assert!(warm.contains("object /main.zeo: reused"), "{warm}");
    if warm.contains("final-image cache unavailable") {
        assert!(warm.contains("link: linked"), "{warm}");
    } else {
        assert!(warm.contains("link: reused"), "{warm}");
    }
    for (path, modified) in observations {
        assert_eq!(
            path.metadata().unwrap().modified().unwrap(),
            modified,
            "unchanged observation was republished: {}",
            path.display()
        );
    }
    workspace.write_file("app/helper.zeo", "fn answer() -> i32 { return 43; }");
    let edited = build(&cache);
    assert!(edited.contains("object /main.zeo: reused"), "{edited}");
    assert!(edited.contains("object /helper.zeo: compiled"), "{edited}");
    assert_eq!(workspace.run_exe().code(), Some(43));
    for invalid in ["{", "{\"digest\":\"incorrect\",\"program\":\"{}\"}"] {
        for entry in std::fs::read_dir(cache.join("checked")).unwrap() {
            common::write_source(entry.unwrap().path(), invalid).unwrap();
        }
        let repaired = build(&cache);
        assert!(repaired.contains("check: checked"), "{repaired}");
        assert!(repaired.contains("object /main.zeo: reused"), "{repaired}");
        assert_eq!(workspace.run_exe().code(), Some(43));
    }
    for missing in [true, false] {
        for entry in std::fs::read_dir(cache.join("objects")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "sha256") {
                if missing {
                    std::fs::remove_file(path).unwrap();
                } else {
                    common::write_source(path, "incorrect").unwrap();
                }
            }
        }
        let repaired = build(&cache);
        assert!(
            repaired.contains("object /main.zeo: compiled"),
            "{repaired}"
        );
        assert_eq!(workspace.run_exe().code(), Some(43));
    }
    for entry in std::fs::read_dir(cache.join("objects")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "obj") {
            common::write_source(path, "corrupt").unwrap();
        }
    }
    let repaired = build(&cache);
    assert!(
        repaired.contains("object /main.zeo: compiled"),
        "{repaired}"
    );
    assert_eq!(workspace.run_exe().code(), Some(43));
    let moved = workspace.0.join("moved cache");
    std::fs::rename(&cache, &moved).unwrap();
    cache = moved;
    let relocated = build(&cache);
    assert!(
        relocated.contains("link: debug directory changed"),
        "{relocated}"
    );
    assert!(relocated.contains("link: linked"), "{relocated}");
    assert_eq!(workspace.run_exe().code(), Some(43));
    if cfg!(windows) {
        for entry in std::fs::read_dir(cache.join("links")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "pdb") {
                std::fs::remove_file(path).unwrap();
            }
        }
        let repaired = build(&cache);
        assert!(
            repaired.contains("link: PDB missing or failed integrity"),
            "{repaired}"
        );
        assert!(repaired.contains("object /main.zeo: reused"), "{repaired}");
        assert!(repaired.contains("link: linked"), "{repaired}");
    }
    workspace.write_file("app/helper.zeo", "fn answer() -> bool { return true; }");
    let invalid = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("app"))
        .arg("-o")
        .arg(workspace.executable())
        .arg("--cache-dir")
        .arg(&cache)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("expected i32, found bool"));
}

#[test]
fn source_manifest_skips_parsing_and_invalidates_exact_inputs() {
    let workspace = Workspace::new("zeo-build-cache");
    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[targets.lib]\nkind = 'static-library'\nroot-module = ''\n",
    );
    workspace.write_file(
        "src/main.zeo",
        "fn main() -> i32 { return 42; } export C fn answer() -> i32 { return 42; }",
    );
    let cache = workspace.0.join("cache");
    let mut run = 0;
    let mut emit = |target: &str, options: &[&str]| {
        run += 1;
        let mut command = common::zeo_bin();
        command
            .arg("emit-c")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.0.join(format!("c-{run}")))
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--target")
            .arg(target)
            .arg("--timings")
            .arg("--explain")
            .args(options);
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find_map(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .filter(|value| value["kind"] == "zeo.timings.v1")
            })
            .unwrap()
    };
    let count = |timing: &serde_json::Value, name: &str| {
        timing["counts"][name].as_u64().unwrap_or_default()
    };

    let cold = emit("app", &[]);
    assert_eq!(count(&cold, "checker_invocations"), 1);
    assert_eq!(count(&cold, "parsed_source_files"), 1);
    let warm = emit("app", &[]);
    assert_eq!(count(&warm, "source_manifest_hits"), 1);
    assert_eq!(count(&warm, "checker_invocations"), 0);
    assert_eq!(count(&warm, "parser_invocations"), 0);
    assert_eq!(count(&warm, "parsed_source_files"), 0);

    workspace.write_file("src/added.zeo", "private fn unused() -> i32 { return 1; }");
    let added = emit("app", &[]);
    assert_eq!(count(&added, "source_manifest_misses"), 1);
    assert_eq!(count(&added, "parsed_ast_hits"), 1);
    assert_eq!(count(&added, "parsed_source_files"), 1);
    std::fs::rename(
        workspace.0.join("src/added.zeo"),
        workspace.0.join("src/renamed.zeo"),
    )
    .unwrap();
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    std::fs::remove_file(workspace.0.join("src/renamed.zeo")).unwrap();
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    workspace.write_file(
        "src/main.zeo",
        "fn main() -> i32 { return 41; } export C fn answer() -> i32 { return 41; }",
    );
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    workspace.write_file(
        "src/alpha/value.zeo",
        "pub fn value() -> i32 { return 41; }",
    );
    workspace.write_file("src/beta/value.zeo", "pub fn value() -> i32 { return 41; }");
    workspace.write_file(
        "src/main.zeo",
        "use alpha as choice; fn main() -> i32 { return choice.value(); } export C fn answer() -> i32 { return choice.value(); }",
    );
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);
    workspace.write_file(
        "src/main.zeo",
        "use beta as choice; fn main() -> i32 { return choice.value(); } export C fn answer() -> i32 { return choice.value(); }",
    );
    assert_eq!(count(&emit("app", &[]), "source_manifest_misses"), 1);

    // Restore the app/default manifest entry, then exercise fail-closed formats.
    let clean = emit("app", &[]);
    assert_eq!(count(&clean, "source_manifest_hits"), 1);
    let app_manifest = std::fs::read_dir(cache.join("source-manifests"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .next()
        .unwrap();
    for invalid in [
        String::from("{"),
        String::from("{\"schema\":"),
        String::from("{\"schema\":\"unknown\",\"digest\":\"x\",\"payload\":\"{}\"}"),
        String::from("{\"schema\":\"zeo-source-manifest-v1\"}"),
    ] {
        common::write_source(&app_manifest, invalid).unwrap();
        let rebuilt = emit("app", &[]);
        assert_eq!(count(&rebuilt, "source_manifest_misses"), 1);
        assert_eq!(count(&rebuilt, "checker_invocations"), 1);
    }

    let settings = emit("app", &["--target-pointer-bits", "32"]);
    assert_eq!(count(&settings, "source_manifest_misses"), 1);
    let artifact = emit("lib", &[]);
    assert_eq!(count(&artifact, "source_manifest_misses"), 1);

    for entry in std::fs::read_dir(cache.join("checked")).unwrap() {
        common::write_source(
            entry.unwrap().path(),
            "{\"schema\":\"zeo-checked-artifact-v1\"}",
        )
        .unwrap();
    }
    let repaired = emit("app", &[]);
    assert_eq!(count(&repaired, "source_manifest_hits"), 1);
    assert_eq!(count(&repaired, "parsed_ast_hits"), 2);
    assert_eq!(count(&repaired, "parsed_source_files"), 0);
    assert_eq!(count(&repaired, "checker_invocations"), 1);
}

#[test]
fn source_manifest_invalidates_dependency_retargeting() {
    let workspace = Workspace::new("zeo-build-cache");
    let package = |dependency: &str| {
        format!(
            "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = '{dependency}'\n"
        )
    };
    let manifest = workspace.write_file("app/package.toml", &package("../dep-a"));
    workspace.write_file(
        "app/src/main.zeo",
        "use dep as choice; fn main() -> i32 { return choice.value(); }",
    );
    for directory in ["dep-a", "dep-b"] {
        workspace.write_file(
            format!("{directory}/package.toml"),
            "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n",
        );
        workspace.write_file(
            format!("{directory}/src/value.zeo"),
            "pub fn value() -> i32 { return 42; }",
        );
    }
    let package_cache = workspace.0.join("packages");
    let lock = || {
        let output = common::zeo_bin()
            .arg("lock")
            .arg(&manifest)
            .arg("--package-cache")
            .arg(&package_cache)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    lock();
    let cache = workspace.0.join("cache");
    let mut run = 0;
    let mut emit = || {
        run += 1;
        let output = common::zeo_bin()
            .arg("emit-c")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.0.join(format!("dependency-c-{run}")))
            .arg("--target")
            .arg("app")
            .arg("--package-cache")
            .arg(&package_cache)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .unwrap()
    };
    emit();
    let warm = emit();
    assert_eq!(warm["counts"]["source_manifest_hits"], 1);
    workspace.write_file("app/package.toml", &package("../dep-b"));
    lock();
    let retargeted = emit();
    assert_eq!(retargeted["counts"]["source_manifest_misses"], 1);
    assert_eq!(retargeted["counts"]["checker_invocations"], 1);
}

#[test]
fn source_manifest_does_not_rebind_relative_paths_after_cwd_change() {
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return 42; }");
    workspace.write_file("app/app/main.zeo", "fn main() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let prime = workspace
        .0
        .join(format!("prime{}", std::env::consts::EXE_SUFFIX));
    let stale = workspace
        .0
        .join(format!("stale{}", std::env::consts::EXE_SUFFIX));
    let build = |cwd: &Path, source: &Path, output: &Path| {
        common::zeo_bin()
            .current_dir(cwd)
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(output)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .arg("--explain")
            .output()
            .unwrap()
    };
    let first = build(&workspace.0, Path::new("app/main.zeo"), &prime);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return 43; }");
    let restarted = build(&workspace.0.join("app"), Path::new("main.zeo"), &stale);
    assert!(
        restarted.status.success(),
        "{}",
        String::from_utf8_lossy(&restarted.stderr)
    );
    let stderr = String::from_utf8_lossy(&restarted.stderr);
    let timing = stderr
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(timing["counts"]["source_manifest_misses"], 1, "{stderr}");
    assert_eq!(timing["counts"]["parser_invocations"], 1, "{stderr}");
    assert_eq!(timing["counts"]["checker_invocations"], 1, "{stderr}");
    assert_eq!(Command::new(stale).status().unwrap().code(), Some(43));
}

#[test]
fn source_manifest_preserves_relative_diagnostic_paths_after_restart() {
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file(
        "diagnostic.zeo",
        "async fn work() -> i32 { return await work(); } fn main() -> i32 { return 42; }",
    );
    let build = || {
        common::zeo_bin()
            .current_dir(&workspace.0)
            .args(["build", "diagnostic.zeo", "-o", "diagnostic.exe"])
            .arg("--cache-dir")
            .arg("diagnostic-cache")
            .arg("--diagnostic-format=json")
            .output()
            .unwrap()
    };
    let cold = build();
    let restarted = build();
    assert!(!cold.status.success());
    assert!(!restarted.status.success());
    let cold: serde_json::Value = serde_json::from_slice(&cold.stderr).unwrap();
    let restarted: serde_json::Value = serde_json::from_slice(&restarted.stderr).unwrap();
    assert_eq!(cold, restarted);
    assert_eq!(
        restarted["diagnostics"][0]["primary"]["path"],
        "diagnostic.zeo"
    );

    let respelled = common::zeo_bin()
        .current_dir(&workspace.0)
        .arg("build")
        .arg(Path::new(".").join("diagnostic.zeo"))
        .args(["-o", "diagnostic.exe"])
        .arg("--cache-dir")
        .arg("diagnostic-cache")
        .arg("--diagnostic-format=json")
        .arg("--explain")
        .output()
        .unwrap();
    let explanation = String::from_utf8_lossy(&respelled.stdout);
    assert!(
        explanation.contains("load: reused checked source manifest"),
        "{explanation}"
    );
    let stderr = String::from_utf8_lossy(&respelled.stderr);
    let respelled = stderr
        .lines()
        .find_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .filter(|value| value.get("diagnostics").is_some())
        })
        .unwrap();
    assert_eq!(
        respelled["diagnostics"][0]["primary"]["path"],
        Path::new(".")
            .join("diagnostic.zeo")
            .to_string_lossy()
            .as_ref()
    );

    let human = || {
        common::zeo_bin()
            .current_dir(&workspace.0)
            .args(["build", "diagnostic.zeo", "-o", "diagnostic.exe"])
            .arg("--cache-dir")
            .arg("human-cache")
            .output()
            .unwrap()
    };
    let human_cold = human();
    let human_restarted = human();
    assert_eq!(human_cold.stderr, human_restarted.stderr);
    assert!(String::from_utf8_lossy(&human_restarted.stderr).contains("diagnostic.zeo:1:10"));
}

#[test]
fn source_manifest_anchors_directory_membership_across_cwd_changes() {
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return 42; }");
    workspace.write_file("app/app/main.zeo", "fn main() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let build = |cwd: &Path, source: &Path, name: &str| {
        let output = workspace
            .0
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let result = common::zeo_bin()
            .current_dir(cwd)
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(&output)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        (output, result)
    };
    build(&workspace.0, Path::new("app"), "directory-prime");
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return 43; }");
    let (rebuilt, result) = build(
        &workspace.0.join("app"),
        Path::new("."),
        "directory-rebuilt",
    );
    let timing = String::from_utf8_lossy(&result.stderr)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(timing["counts"]["source_manifest_misses"], 1);
    assert_eq!(timing["counts"]["parser_invocations"], 1);
    assert_eq!(timing["counts"]["checker_invocations"], 1);
    assert_eq!(Command::new(rebuilt).status().unwrap().code(), Some(43));
}

#[test]
fn source_manifest_anchors_package_generated_sources_across_cwd_changes() {
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[build-steps.generate]\ntool = 'zeo:template'\ninputs = ['template.zeo']\noutputs.generated = 'template.zeo'\n",
    );
    workspace.write_file(
        "app/src/main.zeo",
        "use generated as value; fn main() -> i32 { return value.answer(); }",
    );
    workspace.write_file("app/template.zeo", "pub fn answer() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let mut run = 0;
    let mut build = |cwd: &Path, source: &Path| {
        run += 1;
        let output = workspace
            .0
            .join(format!("generated-{run}{}", std::env::consts::EXE_SUFFIX));
        let result = common::zeo_bin()
            .current_dir(cwd)
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(&output)
            .arg("--target")
            .arg("app")
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        (output, result)
    };
    build(&workspace.0, Path::new("app/package.toml"));
    let (_, warm) = build(&workspace.0.join("app"), Path::new("package.toml"));
    let warm_timing = String::from_utf8_lossy(&warm.stderr)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(warm_timing["counts"]["source_manifest_hits"], 1);
    assert!(warm_timing["counts"]["parser_invocations"].is_null());
    assert!(warm_timing["counts"]["checker_invocations"].is_null());
    workspace.write_file("app/template.zeo", "pub fn answer() -> i32 { return 43; }");
    let (rebuilt, changed) = build(&workspace.0.join("app"), Path::new("package.toml"));
    let changed_timing = String::from_utf8_lossy(&changed.stderr)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap();
    assert_eq!(changed_timing["counts"]["source_manifest_misses"], 1);
    assert_eq!(changed_timing["counts"]["checker_invocations"], 1);
    assert_eq!(Command::new(rebuilt).status().unwrap().code(), Some(43));
}

#[test]
fn rechecks_semantics_but_reuses_native_artifacts_across_compiler_revisions() {
    use std::io::Write as _;
    let workspace = Workspace::new("zeo-build-cache");
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write_file("app/helper.zeo", "fn answer() -> i32 { return 42; }");
    let cache = workspace.0.join("cache");
    let compiler = Path::new(env!("CARGO_BIN_EXE_zeo"));
    let distinct_compiler = workspace
        .0
        .join(format!("zeo-distinct{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(compiler, &distinct_compiler).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&distinct_compiler)
        .unwrap()
        .write_all(b"\nzeo-codegen-neutral-identity-marker\n")
        .unwrap();

    let build = |compiler: &Path| {
        let output = Command::new(compiler)
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--profile")
            .arg("iteration")
            .arg("--runtime-checks")
            .arg("on")
            .arg("--explain")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };

    let cold = build(compiler);
    assert!(cold.contains("check: checked"), "{cold}");
    assert!(cold.contains("object /main.zeo: compiled"), "{cold}");
    assert_eq!(workspace.run_exe().code(), Some(42));
    let revised = build(&distinct_compiler);
    assert!(revised.contains("check: compiler changed"), "{revised}");
    assert!(revised.contains("check: checked"), "{revised}");
    if revised.contains("reuse disabled") {
        return;
    }
    assert!(revised.contains("object /main.zeo: reused"), "{revised}");
    assert!(revised.contains("object /helper.zeo: reused"), "{revised}");
    if revised.contains("final-image cache unavailable") {
        assert!(revised.contains("link: linked"), "{revised}");
    } else {
        assert!(revised.contains("link: reused"), "{revised}");
    }
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
#[cfg(windows)]
fn invalidates_objects_when_an_observed_c_header_changes() {
    if Path::new(&common::c_compiler())
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase()
        != "cl"
    {
        return;
    }
    let workspace = Workspace::new("zeo-build-cache");
    let source = workspace.source("fn main() -> i32 { return 42; }");
    let stdint = std::env::split_paths(&std::env::var_os("INCLUDE").unwrap_or_default())
        .map(|path| path.join("stdint.h"))
        .find(|path| path.is_file())
        .expect("MSVC stdint.h");
    let original = format!(
        "#include \"{}\"\n",
        stdint.to_string_lossy().replace('\\', "/")
    );
    let header_text = format!(
        "{original}#undef UINT64_C\n#define UINT64_C(x) ((x##ULL) == 42 ? 42 : (x##ULL))\n"
    );
    let header = workspace.write_file("include/stdint.h", &header_text);
    let modified = header.metadata().unwrap().modified().unwrap();
    let include = std::env::join_paths(std::iter::once(workspace.0.join("include")).chain(
        std::env::split_paths(&std::env::var_os("INCLUDE").unwrap_or_default()),
    ))
    .unwrap();
    let build = || {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--explain")
            .env("INCLUDE", &include)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stderr).unwrap()
    };
    build();
    assert_eq!(workspace.run_exe().code(), Some(42));
    // A same-size header edit with its timestamp restored must invalidate objects.
    common::write_source(&header, header_text.replace("? 42 :", "? 41 :")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&header)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let changed = build();
    assert!(changed.contains("check: reused"), "{changed}");
    assert!(changed.contains("object /input.zeo: compiled"), "{changed}");
    assert_eq!(workspace.run_exe().code(), Some(41));
}
