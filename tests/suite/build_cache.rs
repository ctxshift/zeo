use crate::common;
use common::Workspace;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

const BOUNDS_SOURCE: &str = "\
fn boom(x: usize) -> i32 {
    const a: [i32; 2] = [10, 20];
    return a[x];
}
fn main() -> i32 { return boom(5); }
";

fn bounds_project(workspace: &Workspace) {
    workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'bounds'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file("src/app/main.zeo", BOUNDS_SOURCE);
}

#[test]
fn checked_array_panic_reports_the_debug_source_line() {
    let workspace = Workspace::new("zeo-bounds-location");
    bounds_project(&workspace);
    let build_and_run = |profile, expected: &[&str]| {
        let output = common::zeo_bin()
            .current_dir(&workspace.0)
            .args(["build", "package.toml", "--profile", profile, "-o"])
            .arg(workspace.executable())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let run = Command::new(workspace.executable()).output().unwrap();
        assert_eq!(run.status.code(), Some(101), "{run:?}");
        assert!(run.stdout.is_empty(), "{run:?}");
        let stderr = String::from_utf8(run.stderr).unwrap();
        assert_eq!(stderr.lines().collect::<Vec<_>>(), expected);
    };
    let panic = "Zeo panic: array index out of bounds";
    build_and_run("debug", &[panic, "  at src/app/main.zeo:3"]);
    build_and_run("iteration", &[panic]);
    build_and_run("shipping", &[panic]);

    // The semantic cache may reuse the function body after it moves.
    workspace.write_file("src/app/main.zeo", &format!("\n\n{BOUNDS_SOURCE}"));
    build_and_run("debug", &[panic, "  at src/app/main.zeo:5"]);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn macos_debug_map_objects_survive_scratch_cleanup_and_rebuilds() {
    let workspace = Workspace::new("zeo-debug-map");
    bounds_project(&workspace);
    let cache = workspace.join("build cache");
    let sdk = Command::new("/usr/bin/xcrun")
        .arg("--show-sdk-path")
        .output()
        .unwrap();
    assert!(sdk.status.success(), "{sdk:?}");
    let sdk = std::str::from_utf8(&sdk.stdout).unwrap().trim();
    let build = |profile, budget| {
        let mut command = common::zeo_bin();
        command.env_clear();
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        let result = command
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin")
            .env("SDKROOT", sdk)
            .env("ZEO_CACHE_MAX_ENTRIES", budget)
            .current_dir(&workspace.0)
            .args(["build", "package.toml", "--profile", profile, "--explain"])
            .arg("--cache-dir")
            .arg(&cache)
            .arg("-o")
            .arg(workspace.executable())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stderr).unwrap()
    };
    let debug_map = || {
        let result = Command::new("/usr/bin/nm")
            .arg("-pa")
            .arg(workspace.executable())
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let symbols = String::from_utf8(result.stdout).unwrap();
        symbols
            .lines()
            .filter_map(|line| line.split_once(" OSO ").map(|(_, name)| name.trim().into()))
            .collect::<Vec<std::path::PathBuf>>()
    };
    for profile in ["debug", "iteration"] {
        let cold = build(profile, "10000");
        assert!(cold.contains("link: linked;"), "{cold}");
        let objects = debug_map();
        assert_eq!(objects.len(), 1, "{objects:?}");
        let object = &objects[0];
        assert!(
            object.starts_with(cache.canonicalize().unwrap()) && object.is_file(),
            "{object:?}"
        );
        assert!(std::fs::read_dir(&cache).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("work-")
        }));
        let warm = build(profile, "10000");
        assert!(warm.contains("link: reused;"), "{warm}");
        assert_eq!(debug_map(), objects);

        // Recreate the same object bytes at a different timestamp, as if the
        // debugger input were restored from a backup.
        let bytes = std::fs::read(object).unwrap();
        std::fs::remove_file(object).unwrap();
        std::fs::write(object, bytes).unwrap();
        std::fs::File::open(object)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
            .unwrap();
        let rebuilt = build(profile, "10000");
        assert!(
            rebuilt.contains("objects 1 reused, 0 compiled"),
            "{rebuilt}"
        );
        assert!(rebuilt.contains("link: linked;"), "{rebuilt}");
        assert_eq!(debug_map(), objects);
        std::fs::remove_file(object).unwrap();
        let healed = build(profile, "10000");
        assert!(healed.contains("objects 1 reused, 0 compiled"), "{healed}");
        assert_eq!(debug_map(), objects);
        assert!(object.is_file(), "{object:?}");
        let small_cache = build(profile, "1");
        assert!(small_cache.contains("link: reused;"), "{small_cache}");
        assert!(object.is_file(), "{object:?}");
    }
    build("shipping", "10000");
    assert!(debug_map().is_empty());
}

#[test]
fn reuses_editable_checkout_units() {
    editable_checkout_reuse(false);
}

#[test]
fn reuses_editable_checkout_units_with_c_imports() {
    editable_checkout_reuse(true);
}

fn editable_checkout_reuse(c_import: bool) {
    let workspace = Workspace::new("zeo-checkout-cache");
    let source = if c_import {
        "c import api from \"api.h\" { VALUE; }\n\
         pub fn value() -> i32 { return api.VALUE; }\n"
    } else {
        "\npub fn value() -> i32 { return 20; }\n"
    };
    let dependency = format!("{source}pub inline fn step(x: i32) -> i32 {{ return x + 1; }}\n");
    for checkout in ["first", "second"] {
        workspace.write_file(
            format!("{checkout}/package.toml"),
            "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n\
             [targets.app]\nkind = 'executable'\nroot-module = 'app'\n\
             [dependencies]\nleft = { path = 'left' }\nright = { path = 'right' }\n",
        );
        workspace.write_file(
            format!("{checkout}/src/app/main.zeo"),
            "use left;\nuse right;\n\
             fn main() -> i32 { return left.step(left.value()) + right.step(right.value()); }\n",
        );
        for directory in ["left", "right"] {
            workspace.write_file(
                format!("{checkout}/{directory}/package.toml"),
                "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n",
            );
            workspace.write_file(format!("{checkout}/{directory}/src/value.zeo"), &dependency);
            if c_import {
                workspace.write_file(
                    format!("{checkout}/{directory}/src/api.h"),
                    "#include \"value.h\"\n",
                );
                workspace.write_file(
                    format!("{checkout}/{directory}/src/value.h"),
                    "enum { NEGATIVE = -1, VALUE = 20 };\n",
                );
            }
        }
    }
    let run = |action: &str, checkout: &str, extra: &[&Path]| {
        common::zeo_bin()
            .current_dir(workspace.join(checkout))
            .arg(action)
            .arg("package.toml")
            .args(extra)
            .arg("--package-cache")
            .arg(workspace.join("packages"))
            .output()
            .unwrap()
    };
    let success = |output: std::process::Output| {
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stderr}");
        stderr
    };
    success(run("lock", "first", &[]));
    std::fs::copy(
        workspace.join("first/package.lock"),
        workspace.join("second/package.lock"),
    )
    .unwrap();
    let cache = workspace.join("cache");
    let emit = |checkout: &str| {
        let dir = workspace.join(checkout).join("emitted");
        let result = run("emit-c", checkout, &[Path::new("-o"), &dir]);
        if c_import
            && std::env::var_os("ZEO_REQUIRE_LIBCLANG").is_none()
            && String::from_utf8_lossy(&result.stderr).contains("requires libclang")
        {
            return None;
        }
        success(result);
        Some(
            std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    (
                        entry.file_name(),
                        std::fs::read_to_string(entry.path()).unwrap(),
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        )
    };
    let Some(first_c) = emit("first") else { return };
    let second_c = emit("second").unwrap();
    let build = |checkout: &str, expected: i32| {
        let exe = workspace
            .join(checkout)
            .join(format!("app{}", std::env::consts::EXE_SUFFIX));
        let explain = success(run(
            "build",
            checkout,
            &[
                Path::new("-o"),
                &exe,
                Path::new("--cache-dir"),
                &cache,
                Path::new("--locked"),
                Path::new("--explain"),
            ],
        ));
        assert_eq!(Command::new(exe).status().unwrap().code(), Some(expected));
        explain
    };
    let cold = build("first", 42);
    let relocated = build("second", 42);
    if c_import {
        let import_hashes: BTreeSet<_> = cold
            .lines()
            .filter_map(|line| {
                line.strip_prefix("source ")?
                    .split_once(":c_")?
                    .1
                    .split_once("/generated.zeo: contents changed")
                    .map(|(hash, _)| hash)
            })
            .collect();
        assert_eq!(import_hashes.len(), 2, "{cold}");
        assert!(
            !relocated.contains("/generated.zeo: contents changed"),
            "{relocated}"
        );
    }
    let units = first_c.len();
    let validated = !cold.contains("native reuse disabled");
    if validated {
        let objects = format!("objects {units} reused, 0 compiled");
        let reuse = format!("C {units} reused, 0 generated; {objects}");
        if common::self_hosted_cache() {
            // Inline bodies need fresh emission across snapshots even when object bytes match.
            let emitted = format!("C 0 reused, {units} generated; {objects}");
            assert!(relocated.contains(&emitted), "{relocated}");
            if !c_import {
                let warm = build("second", 42);
                assert!(warm.contains(&reuse), "{warm}");
            }
        } else {
            assert!(relocated.contains(&reuse), "{relocated}");
        }
    }
    assert_eq!(
        first_c.keys().collect::<Vec<_>>(),
        second_c.keys().collect::<Vec<_>>()
    );
    for (name, code) in &first_c {
        assert!(
            code.as_bytes() == second_c[name].as_bytes(),
            "emitted C differs for {}",
            name.to_string_lossy()
        );
    }
    let caller = first_c
        .values()
        .find(|code| code.contains("int main("))
        .unwrap();
    let inline_mappings: Vec<_> = caller
        .lines()
        .zip(caller.lines().skip(1))
        .filter_map(|(line, next)| {
            line.strip_prefix("#line ")
                .filter(|_| next.starts_with("static inline"))
        })
        .collect();
    assert_eq!(inline_mappings.len(), 2, "{inline_mappings:?}");
    assert_ne!(
        inline_mappings[0], inline_mappings[1],
        "editable dependency mappings collide"
    );
    assert_eq!(
        inline_mappings.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "3 \"workspace/left/src/value.zeo\"",
            "3 \"workspace/right/src/value.zeo\"",
        ])
    );
    assert!(
        caller.contains("#line 3 \"workspace/src/app/main.zeo\""),
        "{caller}"
    );

    if c_import {
        workspace.write_file(
            "second/right/src/value.h",
            "enum { NEGATIVE = -1, VALUE = 21 };\n",
        );
        let header_edit = build("second", 43);
        assert!(
            !header_edit.contains("check: source membership changed"),
            "{header_edit}"
        );
        if validated {
            let summary = format!("objects {} reused, 1 compiled", units - 1);
            assert!(header_edit.contains(&summary), "{header_edit}");
        }
    }
    workspace.write_file(
        "second/right/src/value.zeo",
        &dependency.replace("return x + 1;", "return x + 2;"),
    );
    let source_edit = build("second", if c_import { 44 } else { 43 });
    if validated {
        let summary = format!("objects {} reused, 2 compiled", units - 2);
        assert!(source_edit.contains(&summary), "{source_edit}");
    }
    build("first", 42);
}

#[test]
fn emits_source_mappings_for_editable_dependencies_outside_the_workspace() {
    let workspace = Workspace::new("zeo-external-source-mapping");
    let manifest = workspace.write_file(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [targets.app]\nkind = 'executable'\nroot-module = ''\n\
         [dependencies.dep]\npath = '../dep'\n",
    );
    workspace.write_file(
        "app/src/value.zeo",
        "use dep;\nfn main() -> i32 { return dep.value(); }\n",
    );
    workspace.write_file(
        "dep/package.toml",
        "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write_file(
        "dep/src/value.zeo",
        "pub inline fn value() -> i32 { return 42; }\n",
    );
    let package_cache = workspace.join("packages");
    let output = workspace.join("emitted");
    for args in [
        vec![Path::new("lock"), &manifest],
        vec![Path::new("emit-c"), &manifest, Path::new("-o"), &output],
    ] {
        let result = common::zeo_bin()
            .args(args)
            .arg("--package-cache")
            .arg(&package_cache)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let lock: toml::Value =
        toml::from_str(&std::fs::read_to_string(workspace.join("app/package.lock")).unwrap())
            .unwrap();
    let digest = lock["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|package| package["id"].as_str()?.strip_prefix("dep@editable:"))
        .unwrap();
    let caller = std::fs::read_dir(output)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .find(|code| code.contains("int main("))
        .unwrap();
    assert!(caller.contains(&format!(
        "#line 1 \"packages/{digest}/src/value.zeo\"\nstatic inline"
    )));
    assert!(caller.contains("#line 2 \"workspace/src/value.zeo\""));
}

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
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) && common::self_hosted_cache() {
        // Moving apple-gen invalidates the recorded include roots before link lookup.
        for unit in ["main", "helper"] {
            assert!(
                relocated.contains(&format!("object /{unit}.zeo: compiled")),
                "{relocated}"
            );
        }
        let warm = build(&cache);
        assert!(warm.contains("link: reused"), "{warm}");
        for unit in ["main", "helper"] {
            assert!(
                warm.contains(&format!("object /{unit}.zeo: reused")),
                "{warm}"
            );
        }
    } else {
        assert!(
            relocated.contains("link: debug directory changed"),
            "{relocated}"
        );
    }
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
    for invalid in [
        String::from("{"),
        String::from("{\"schema\":"),
        String::from("{\"schema\":\"unknown\",\"digest\":\"x\",\"payload\":\"{}\"}"),
        String::from("{\"schema\":\"zeo-source-manifest-v1\"}"),
    ] {
        // The cache can retain older snapshots in any directory order.
        for entry in std::fs::read_dir(cache.join("source-manifests")).unwrap() {
            common::write_source(entry.unwrap().path(), &invalid).unwrap();
        }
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
    let compiler = common::zeo_path();
    let compiler = Path::new(&compiler);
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
        let mut command = Command::new(compiler);
        command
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
            .arg("--explain");
        // A concurrent fork can briefly inherit the writable copy descriptor on Linux.
        let mut result = command.output();
        for _ in 0..5 {
            if !cfg!(target_os = "linux")
                || !matches!(&result, Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            result = command.output();
        }
        let output = result.unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };

    // Both images must resolve the same runtime headers, even for installed compilers.
    let baseline = workspace
        .0
        .join(format!("zeo-base{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(compiler, &baseline).unwrap();
    let cold = build(&baseline);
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
