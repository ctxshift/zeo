use crate::common::{self, Workspace};
use std::path::Path;
use std::process::Command;

#[test]
fn resolves_locked_package_namespaces_without_root_sources() {
    let workspace = Workspace::new("zeo-programs");
    let manifest = workspace.write_file(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.dep]\npath = '../dep'\n[dependencies.remote]\nregistry = 'team'\npackage = 'codec'\nversion = '1.0.0'\n",
    );
    let app = workspace.write_file(
        "app/src/main.zeo",
        "use dep; use remote as external; fn read(value: dep.tools.math.Value) -> i32 { return value.number; } fn main() -> i32 { return read(dep.tools.math.make()) + dep.tools.math.ready(dep.tools.math.State.Ready) + external.tools.offset.get(); } test \"namespace assertion\" { try dep.testing.expect(true); }",
    );
    workspace.write_file(
        "dep/package.toml",
        "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write_file(
        "dep/src/tools/math/math.zeo",
        "pub struct Value { pub number: i32 } pub enum State { Ready } pub fn ready(value: State) -> i32 { match value { State.Ready => { return 1; } } } pub fn make() -> Value { return Value { number: 42 }; } private fn hidden() -> i32 { return 7; }",
    );
    workspace.write_file(
        "dep/src/testing/testing.zeo",
        "pub fn expect(condition: bool) -> Result<void, i32> { if !condition { return Result.Err(1); } return Result.Ok; }",
    );
    workspace.write_file("dep/src/tools/missing/readme.txt", "empty module");
    workspace.write_file(
        "packages/team/codec/1.0.0/package.toml",
        "manifest-version = 1\n[package]\nname = 'codec'\nversion = '1.0.0'\nsource-root = 'src'\n",
    );
    workspace.write_file(
        "packages/team/codec/1.0.0/src/tools/offset/offset.zeo",
        "pub fn get() -> i32 { return 0; }",
    );
    let package_cache = workspace.0.join("packages");
    let run = |command: &str| {
        common::zeo_bin()
            .arg(command)
            .arg(&manifest)
            .arg("--locked")
            .arg("--package-cache")
            .arg(&package_cache)
            .output()
            .unwrap()
    };
    let lock = common::zeo_bin()
        .arg("lock")
        .arg(&manifest)
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let check = run("check");
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let build = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(workspace.executable())
        .args(["--target", "app", "--locked"])
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(43));
    let test = common::zeo_bin()
        .arg("test")
        .arg(&manifest)
        .args(["--filter", "namespace assertion", "--locked"])
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        test.status.success(),
        "{}",
        String::from_utf8_lossy(&test.stderr)
    );
    for (call, expected) in [
        ("dep.tools.math.hidden()", "not visible"),
        (
            "dep.tools.missing.make()",
            "module 'dep.tools.missing' has no .zeo files",
        ),
        ("dep.tools.math.absent()", "unknown function"),
    ] {
        crate::common::write_source(
            &app,
            format!("use dep; fn main() -> i32 {{ return {call}; }}"),
        )
        .unwrap();
        let check = run("check");
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && stderr.contains(expected),
            "{call}: {stderr}"
        );
        assert!(stderr.contains("main.zeo"), "{stderr}");
    }
}

#[test]
fn resolves_explicit_self_package_namespace() {
    let workspace = Workspace::new("zeo-programs");
    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'zeo-core'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'core'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "src/app/main.zeo",
        "use core; fn main() -> i32 { const data = b\"X\"; const byte: u8 = 128; if core.text.is_ascii(\"X\") && core.num.trailing_zeros(byte) == 7 && core.mem.cmp(data, data) == 0 { return core.testing.answer(); } return 0; }",
    );
    workspace.write_file(
        "src/testing/testing.zeo",
        "pub fn answer() -> i32 { return 42; }",
    );
    let output = common::zeo_bin()
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let build = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(workspace.executable())
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn source_files_can_import_aliased_compiler_intrinsics() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "use intrinsic as primitives; fn main() -> i32 { const data = b\"X\"; if primitives.mem.len(data) == 1 { return 42; } return 0; }",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn missing_std_explains_the_hosted_and_portable_dependencies() {
    let workspace = Workspace::new("zeo-missing-std");
    let input = workspace.source("use std as library; fn main() -> i32 { return 0; }");
    let manifest = workspace.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "src/app/main.zeo",
        "use std.num; fn main() -> i32 { return 0; }",
    );
    for source in [input, manifest] {
        let check = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&check.stderr);
        assert!(!check.status.success());
        assert!(
            diagnostic.contains("zeo-std")
                && diagnostic.contains("zeo-core")
                && diagnostic.contains("E0204"),
            "{diagnostic}"
        );
    }
    let input = workspace.source("use intrinsic.unknown; fn main() -> i32 { return 0; }");
    let check = common::zeo_bin().arg("check").arg(input).output().unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("unknown compiler intrinsic family"));
}

#[test]
fn resolves_library_api_and_intrinsics_through_a_std_dependency_alias() {
    let workspace = Workspace::new("zeo-explicit-std");
    let manifest = workspace.write_file(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[dependencies]\nstd = {path = '../stdlib'}\n",
    );
    workspace.write_file(
        "stdlib/package.toml",
        "manifest-version = 1\n[package]\nname = 'zeo-std'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = 'std'\n",
    );
    workspace.write_file(
        "stdlib/src/testing/testing.zeo",
        "pub fn answer() -> i32 { return 41; }",
    );
    workspace.write_file("app/src/app/main.zeo", "use std as lib; fn main() -> i32 { return lib.num.wrapping_add(lib.testing.answer(), 1); }");
    let lock = common::zeo_bin()
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let build = workspace.build_program(&manifest);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn qualified_intrinsics_ignore_local_namespace_names() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        "use intrinsic; fn main() -> i32 { const text = \"abc\"; const view = intrinsic.text.bytes(text); if intrinsic.mem.len(view) == 3 { return 42; } return 1; }",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn intrinsic_namespaces_require_an_explicit_import() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.0.join("input.zeo");
    std::fs::write(
        &source,
        "fn main() -> i32 { const data = b\"X\"; if mem.len(data) == 1 { return 42; } return 0; }",
    )
    .unwrap();
    let build = workspace.build_program(&source);
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("unqualified intrinsic namespace 'mem'"),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    std::fs::write(
        &source,
        "use intrinsic; fn main() -> i32 { const rounded = intrinsic.num.round(i32, 2.5, num.nearest_even); return 0; }",
    )
    .unwrap();
    let build = workspace.build_program(&source);
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains("unqualified intrinsic namespace 'num'"),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let source = workspace.source(
        "use intrinsic.mem as memory; fn main() -> i32 { const data = b\"X\"; if memory.len(data) == 1 { return 42; } return 0; }",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_every_unqualified_intrinsic_namespace() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.0.join("input.zeo");
    for namespace in [
        "mem",
        "num",
        "arena",
        "region",
        "storage",
        "text",
        "atomic",
        "cell",
        "cpu",
        "thread",
        "cancel",
        "task",
        "view",
        "ffi",
        "ownership",
        "closure",
        "comptime",
        "test",
    ] {
        std::fs::write(
            &source,
            format!("fn main() -> i32 {{ {namespace}.invalid(); return 0; }}"),
        )
        .unwrap();
        let build = workspace.build_program(&source);
        let error = String::from_utf8_lossy(&build.stderr);
        assert!(!build.status.success(), "{namespace}: {error}");
        assert!(
            error.contains(&format!("unqualified intrinsic namespace '{namespace}'")),
            "{namespace}: {error}"
        );
    }
}

#[test]
fn package_aliases_named_std_do_not_claim_intrinsics() {
    let workspace = Workspace::new("zeo-programs");
    let manifest = workspace.write_file(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\nstd = { path = '../fake' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    workspace.write_file(
        "fake/package.toml",
        "manifest-version = 1\n[package]\nname = 'fake-std'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write_file(
        "fake/src/mem/mem.zeo",
        "pub fn len(value: i32) -> i32 { return value + 1; }",
    );
    workspace.write_file(
        "app/src/app/main.zeo",
        "use std; fn main() -> i32 { return std.mem.len(41); }",
    );
    let lock = common::zeo_bin()
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let build = workspace.build_program(&manifest);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn builds_locked_versions_and_editable_dependencies() {
    let workspace = Workspace::new("zeo-programs");
    let root = workspace.write_file("app/package.toml", "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\nold = { registry = 'team', package = 'codec', version = '1.0.0' }\nlatest = { registry = 'team', package = 'codec', version = '2.0.0' }\nlocal = { path = '../local' }\n");
    workspace.write_file("app/src/main.zeo", "use old; use latest; use local; fn main() -> i32 { if old.value() == 1 && latest.value() == 2 { return local.answer(); } return 0; }");
    workspace.write_file(
        "local/package.toml",
        "manifest-version = 1\n[package]\nname = 'local'\nversion = '0.1.0'\nsource-root = 'src'\n",
    );
    workspace.write_file(
        "local/src/local.zeo",
        "pub fn answer() -> i32 { return 42; }",
    );
    for (version, value) in [("1.0.0", 1), ("2.0.0", 2)] {
        workspace.write_file(format!("packages/team/codec/{version}/package.toml"), &format!("manifest-version = 1\n[package]\nname = 'codec'\nversion = '{version}'\nsource-root = 'src'\n"));
        workspace.write_file(
            format!("packages/team/codec/{version}/src/codec.zeo"),
            &format!("pub fn value() -> i32 {{ return {value}; }}"),
        );
    }
    let package_cache = workspace.0.join("packages");
    workspace.write_file(
        "packages/team/codec/1.0.0/src/assets.zeo/metadata.txt",
        "data",
    );
    let lock = common::zeo_bin()
        .arg("lock")
        .arg(&root)
        .arg("--package-cache")
        .arg(&package_cache)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let lock_path = workspace.0.join("app/package.lock");
    let locked = std::fs::read(&lock_path).unwrap();
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&root)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--package-cache")
            .arg(&package_cache)
            .args(["--locked", "--explain"])
            .output()
            .unwrap()
    };
    let first = build();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    workspace.write_file(
        "local/src/local.zeo",
        "pub fn answer() -> i32 { return 43; }",
    );
    let edited = build();
    assert!(
        edited.status.success(),
        "{}",
        String::from_utf8_lossy(&edited.stderr)
    );
    let reasons = String::from_utf8_lossy(&edited.stderr);
    if !reasons.contains("reuse disabled") {
        assert!(
            reasons
                .lines()
                .any(|line| line.contains("object ") && line.contains("/main.zeo: reused")),
            "{reasons}"
        );
    }
    assert_eq!(workspace.run_exe().code(), Some(43));
    assert_eq!(std::fs::read(&lock_path).unwrap(), locked);
    workspace.write_file(
        "packages/team/codec/2.0.0/src/codec.zeo",
        "pub fn value() -> i32 { return 99; }",
    );
    let tampered = build();
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("integrity"));
    assert_eq!(std::fs::read(&lock_path).unwrap(), locked);
    std::fs::remove_file(workspace.0.join("packages/team/codec/1.0.0/package.toml")).unwrap();
    let missing = build();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing locked package"));
}

#[test]
fn rejects_package_cycles_and_stale_alias_resolution() {
    let workspace = Workspace::new("zeo-programs");
    let base = "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n";
    let manifest = workspace.write_file(
        "app/package.toml",
        &format!("{base}[dependencies]\nsupport = {{ path = '../support' }}\n"),
    );
    workspace.write_file(
        "app/src/main.zeo",
        "use support; fn main() -> i32 { return support.answer(); }",
    );
    let support = "manifest-version = 1\n[package]\nname = 'support'\nversion = '0.1.0'\nsource-root = 'src'\n";
    workspace.write_file(
        "support/package.toml",
        &format!("{support}[dependencies]\napp = {{ path = '../app' }}\n"),
    );
    workspace.write_file(
        "support/src/support.zeo",
        "use app; pub fn answer() -> i32 { return 42; }",
    );
    let lock = || {
        common::zeo_bin()
            .arg("lock")
            .arg(&manifest)
            .output()
            .unwrap()
    };
    let cycle = lock();
    assert!(!cycle.status.success());
    assert!(
        String::from_utf8_lossy(&cycle.stderr).contains("cross-package dependency/import cycle")
    );
    assert!(!workspace.0.join("app/package.lock").exists());
    workspace.write_file("support/package.toml", support);
    workspace.write_file(
        "support/src/support.zeo",
        "pub fn answer() -> i32 { return 42; }",
    );
    let result = lock();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let original = std::fs::read(workspace.0.join("app/package.lock")).unwrap();
    workspace.write_file(
        "app/package.toml",
        &format!("{base}[dependencies]\nrenamed = {{ path = '../support' }}\n"),
    );
    let stale = workspace.build_program(&manifest);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("differs from the lockfile"));
    assert_eq!(
        std::fs::read(workspace.0.join("app/package.lock")).unwrap(),
        original
    );
    std::fs::remove_file(workspace.0.join("app/package.lock")).unwrap();
    let missing = workspace.build_program(&manifest);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing lockfile"));
}

#[test]
fn builds_manifest_profiles_and_preserves_safety() {
    let workspace = Workspace::new("zeo-programs");
    let manifest = workspace.write_file("package.toml", "manifest-version = 1\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n");
    workspace.write_file(
        "src/app/main.zeo",
        "use math; fn main() -> i32 { return math.answer(); }",
    );
    workspace.write_file("src/math/math.zeo", "pub fn answer() -> i32 { return 42; }");
    for profile in ["debug", "iteration", "shipping"] {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--target", "app", "--profile", profile, "--explain"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let reason = String::from_utf8_lossy(&result.stderr);
        assert!(reason.contains(&format!("profile: {profile}")), "{reason}");
        if profile != "debug" {
            assert!(reason.contains("profile changed"), "{reason}");
        }
        assert_eq!(workspace.run_exe().code(), Some(42));
    }
    workspace.write_file(
        "src/math/math.zeo",
        "pub fn answer() -> i32 { return true; }",
    );
    for profile in ["debug", "iteration", "shipping"] {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--target", "app", "--profile", profile])
            .env("PATH", "")
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        assert!(
            diagnostic.contains("math.zeo:1:") && diagnostic.contains("expected i32, found bool"),
            "{diagnostic}"
        );
    }
    workspace.write_file("package.toml", "manifest-version = 99\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n");
    let invalid = workspace.build_program(&manifest);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("unsupported manifest-version"));
}

#[test]
fn rejects_unsupported_or_conflicting_build_configuration() {
    let workspace = Workspace::new("zeo-programs");
    let base = "manifest-version = 1\n[package]\nname = 'sample'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n";
    for (extra, expected) in [
        ("[profiles.iteration]\nlto = 'auto'\n", "lto must be 'off'"),
        (
            "[profiles.iteration]\ncross-unit-inlining = 'allowed'\n",
            "requires cross-unit-inlining",
        ),
        ("[profiles.debug]\nsafety = false\n", "unknown field"),
        ("[profiles.turbo]\n", "unknown profile"),
        ("[targets.app]\nkind = 'executable'\n", "duplicate key"),
    ] {
        let manifest = workspace.write_file("package.toml", &format!("{base}{extra}"));
        let output = workspace.build_program(&manifest);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(error.contains(expected), "{error}");
        assert!(error.contains("package.toml"), "{error}");
    }
}

#[test]
fn builds_directory_modules_with_mutual_references_and_public_imports() {
    let workspace = Workspace::new("zeo-programs");
    workspace.write_file("app/notes.txt", "This is not a Zeo source file.");
    workspace.write_file("app/main.zeo", "use math as calc; fn main() -> i32 { return first(calc.enabled()); } fn second() -> i32 { return 42; }");
    workspace.write_file("app/helpers.zeo", "fn first(ok: bool) -> i32 { if ok { return second(); } return hidden(); } private fn hidden() -> i32 { return 1; }");
    workspace.write_file(
        "app/math/flags.zeo",
        "pub fn enabled() -> bool { return true; }",
    );
    let build = workspace.build_program(&workspace.0.join("app"));
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_module_visibility_violations_and_import_cycles() {
    let cases = [
        (
            "fn main() -> i32 { return secret(); }",
            "private fn secret() -> i32 { return 42; }",
            "",
            "not visible",
        ),
        (
            "use lib; fn main() -> i32 { return lib.secret(); }",
            "",
            "fn secret() -> i32 { return 42; }",
            "not visible",
        ),
        (
            "use lib; fn main() -> i32 { return lib.secret(); }",
            "",
            "private fn secret() -> i32 { return 42; }",
            "not visible",
        ),
        (
            "use lib; fn main() -> i32 { return 0; }",
            "",
            "use other; pub fn secret() -> i32 { return 42; }",
            "module import cycle",
        ),
        (
            "fn main() -> i32 { return 0; }",
            "fn main() -> i32 { return 1; }",
            "",
            "duplicate function",
        ),
        (
            "use lib; use lib; fn main() -> i32 { return 0; }",
            "",
            "pub fn secret() -> i32 { return 42; }",
            "duplicate import alias",
        ),
    ];
    for (main, helper, lib, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        workspace.write_file("app/main.zeo", main);
        workspace.write_file("app/helper.zeo", helper);
        workspace.write_file("app/lib/lib.zeo", lib);
        workspace.write_file("app/other/other.zeo", "use lib; fn ignored() -> void {}");
        let result = common::zeo_bin()
            .arg("build")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(workspace.executable())
            .env("CC", workspace.0.join("missing-compiler"))
            .output()
            .unwrap();
        assert!(!result.status.success());
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(diagnostic.contains(expected), "{diagnostic}");
        assert!(diagnostic.contains(".zeo:1:"), "{diagnostic}");
        if expected == "not visible" || expected == "duplicate function" {
            assert!(diagnostic.contains("declared here"), "{diagnostic}");
            let related = if lib.is_empty() {
                "helper.zeo:1:"
            } else {
                "lib.zeo:1:"
            };
            assert!(diagnostic.contains(related), "{diagnostic}");
        }
    }
}

#[test]
fn emits_stable_separate_c_units_for_directory_modules() {
    let workspace = Workspace::new("zeo-programs");
    workspace.write_file("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write_file("app/helper.zeo", "fn answer() -> i32 { return 42; }");
    let emit = |output: &str| {
        let directory = workspace.0.join(output);
        let result = common::zeo_bin()
            .arg("emit-c")
            .arg(workspace.0.join("app"))
            .arg("-o")
            .arg(&directory)
            .env("CC", "")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut files: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        files
    };
    let before = emit("before");
    assert_eq!(before.len(), 2);
    let caller = before
        .iter()
        .find(|path| {
            std::fs::read_to_string(path)
                .unwrap()
                .contains("int main(void)")
        })
        .unwrap();
    let caller_code = std::fs::read_to_string(caller).unwrap();
    // Every generated body line must refer to a real source line. These inputs
    // each contain one line; the synthetic C entry wrapper has separate blame.
    let mut mapped_line = 0;
    let mut mapped_source = String::new();
    for line in caller_code.lines() {
        if let Some(directive) = line.strip_prefix("#line ") {
            let (number, path) = directive.split_once(' ').unwrap();
            mapped_line = number.parse::<usize>().unwrap();
            mapped_source = path.into();
        } else if mapped_line != 0 {
            if line.starts_with("int main(") || line.starts_with("int zeo_process_argc = ") {
                assert!(mapped_source.contains("<zeo-generated>"));
            } else {
                assert_eq!(
                    mapped_line, 1,
                    "generated code blames a nonexistent Zeo line: {line}"
                );
                assert!(mapped_source.contains("main.zeo"));
            }
            mapped_line += 1;
        }
    }
    workspace.write_file(
        "app/helper.zeo",
        "private fn unrelated() -> void {} fn answer() -> i32 { return 43; }",
    );
    let after = emit("after");
    assert_eq!(
        std::fs::read_to_string(workspace.0.join("after").join(caller.file_name().unwrap()))
            .unwrap(),
        caller_code
    );
    // Independently compile every unit, then link; this cannot pass with an
    // amalgamation or declarations that depend on another unit's include order.
    let compiler = common::c_compiler();
    let msvc = matches!(
        Path::new(&compiler)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str(),
        "cl" | "clang-cl"
    );
    let mut objects = Vec::new();
    for path in after {
        let object = path.with_extension("obj");
        let mut command = Command::new(&compiler);
        if msvc {
            command
                .args(["/nologo", "/std:c17", "/TC", "/c"])
                .arg(format!("/Fo{}", object.display()));
        } else {
            command
                .args(["-std=c17", "-pedantic-errors", "-c"])
                .arg("-o")
                .arg(&object);
        }
        let result = command.arg(path).output().unwrap();
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        objects.push(object);
    }
    let mut command = Command::new(compiler);
    if msvc {
        command
            .arg("/nologo")
            .arg(format!("/Fe{}", workspace.executable().display()));
    } else {
        command.arg("-o").arg(workspace.executable());
    }
    let result = command.args(objects).output().unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(43));
}
