use crate::common;
use common::Workspace;
use std::path::PathBuf;
use std::process::Output;

fn fixture_write(
    path: impl AsRef<std::path::Path>,
    contents: impl AsRef<[u8]>,
) -> std::io::Result<()> {
    let path = path.as_ref();
    let mut contents = contents.as_ref().to_vec();
    if path.extension().is_some_and(|extension| extension == "zeo")
        && contents
            .windows(b"testing.expect(".len())
            .any(|bytes| bytes == b"testing.expect(")
        && !contents
            .windows(b"use testing;".len())
            .any(|bytes| bytes == b"use testing;")
    {
        // Append the import so existing source line and column expectations remain stable.
        contents.extend_from_slice(b"\nuse testing;\n");
    }
    common::write_source(path, contents)
}

fn init_trial() -> Workspace {
    let workspace = Workspace::new("zeo-test-runner");
    let init = common::zeo_bin()
        .current_dir(&workspace.0)
        .arg("init")
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let manifest = workspace.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let dependencies = text.find("[dependencies]\n").unwrap();
    let targets = text.find("[targets.app]").unwrap();
    fixture_write(
        &manifest,
        format!("{}{}", &text[..dependencies], &text[targets..]),
    )
    .unwrap();
    fixture_write(
        workspace.join("src/tests/smoke/main.zeo"),
        "fn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let testing = workspace.join("src/testing");
    std::fs::create_dir_all(&testing).unwrap();
    fixture_write(
        testing.join("testing.zeo"),
        include_str!("../fixtures/test_layout/src/testing/testing.zeo"),
    )
    .unwrap();
    workspace
}

trait TestingExt {
    fn run(&self, args: &[&str]) -> Output;
    fn add_test(&self, name: &str, source: &str);
}

impl TestingExt for Workspace {
    fn run(&self, args: &[&str]) -> Output {
        self.zeo(args)
    }
    fn add_test(&self, name: &str, source: &str) {
        use std::fmt::Write as _;
        let manifest = self.0.join("package.toml");
        let mut text = std::fs::read_to_string(&manifest).unwrap();
        let _ = write!(
            text,
            "\n[targets.test_{name}]\nkind = 'executable'\nroot-module = 'tests.{name}'\n"
        );
        fixture_write(manifest, text).unwrap();
        let directory = self.0.join("src/tests").join(name);
        std::fs::create_dir_all(&directory).unwrap();
        fixture_write(directory.join("main.zeo"), source).unwrap();
    }
}
#[test]
fn packages_with_only_integration_targets_still_run_unit_tests() {
    let trial = init_trial();
    let manifest = trial.0.join("package.toml");
    let source = std::fs::read_to_string(&manifest).unwrap();
    fixture_write(
        &manifest,
        source.replace(
            "[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n\n",
            "",
        ),
    )
    .unwrap();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "test \"orphan unit\" { try testing.expect(true); }\n",
    )
    .unwrap();
    let result = trial.run(&["test", "--filter", "orphan unit"]);
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed; 0 failed"));
}

#[test]
fn documented_layout_fixture_builds_and_runs() {
    let trial = init_trial();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_layout");
    for relative in [
        "package.toml",
        "src/app/main.zeo",
        "src/app/counter.zeo",
        "src/app/counter_test.zeo",
        "src/tests/api/main.zeo",
    ] {
        let source = fixture.join(relative);
        let destination = trial.0.join(relative);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::copy(source, destination).unwrap();
    }
    let result = trial.run(&["test"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(
        output.contains("PASS app::counter::short private case"),
        "{output}"
    );
    assert!(
        output.contains("PASS app::counter_test::paired private case"),
        "{output}"
    );
    assert!(
        output.contains("PASS verify_api::public package API"),
        "{output}"
    );
    assert!(output.contains("3 passed; 0 failed"), "{output}");
}

#[test]
fn explicit_integration_target_sees_only_public_package_exports() {
    let trial = init_trial();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "pub fn public_answer() -> i32 { return 42; }\nfn module_answer() -> i32 { return 7; }\nprivate fn private_answer() -> i32 { return 9; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let manifest = trial.0.join("package.toml");
    let mut text = std::fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[targets.verify_api]\nkind = 'executable'\nroot-module = 'tests.api'\nintegration-test = true\n");
    fixture_write(&manifest, &text).unwrap();
    let directory = trial.0.join("src/tests/api");
    std::fs::create_dir_all(&directory).unwrap();
    let integration = directory.join("main.zeo");
    fixture_write(
        &integration,
        "use app;\ntest \"public API\" { try testing.expect(app.public_answer() == 42); }\n",
    )
    .unwrap();
    let listed = trial.run(&["test", "--list", "--target", "verify_api"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(String::from_utf8_lossy(&listed.stdout).contains("verify_api::public API"));
    let run = trial.run(&["test", "--target", "verify_api"]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let app_run = trial.run(&["run"]);
    assert!(
        app_run.status.success(),
        "{}",
        String::from_utf8_lossy(&app_run.stderr)
    );

    for name in ["module_answer", "private_answer"] {
        fixture_write(
            &integration,
            format!("use app;\ntest \"hidden\" {{ try testing.expect(app.{name}() == 42); }}\n"),
        )
        .unwrap();
        let checked = trial.run(&["check", "package.toml", "--target", "verify_api"]);
        assert!(!checked.status.success(), "{name} unexpectedly visible");
        let error = String::from_utf8_lossy(&checked.stderr);
        assert!(error.contains("not visible"), "{error}");
        assert!(error.contains("main.zeo"), "{error}");
    }

    let dependency = trial.0.join("dependency");
    std::fs::create_dir_all(&dependency).unwrap();
    fixture_write(
        dependency.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'dependency'\nversion = '0.1.0'\nsource-root = '.'\n",
    )
    .unwrap();
    fixture_write(
        dependency.join("api.zeo"),
        "pub fn open() -> i32 { return 42; }\nfn hidden() -> i32 { return 7; }\npub struct Seed { pub value: i32 }\npub schema Fields = reflect.fields(Seed);\nschema HiddenFields = reflect.fields(Seed);\n",
    )
    .unwrap();
    text.push_str("\n[dependencies.dep]\npath = 'dependency'\n");
    fixture_write(&manifest, &text).unwrap();
    let lock = trial.run(&["lock", "package.toml"]);
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    fixture_write(
        &integration,
        "use dep;\ntest \"dependency API\" { try testing.expect(dep.open() == 42); }\n",
    )
    .unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "verify_api"]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    for source in [
        "use dep;\ntest \"hidden dependency\" { try testing.expect(dep.hidden() == 7); }\n",
        "use dep;\ncomptime struct View = reflect.record(dep.HiddenFields);\ntest \"hidden schema\" { try testing.expect(true); }\n",
    ] {
        fixture_write(&integration, source).unwrap();
        let checked = trial.run(&["check", "package.toml", "--target", "verify_api"]);
        assert!(
            !checked.status.success(),
            "dependency declaration unexpectedly visible"
        );
        let error = String::from_utf8_lossy(&checked.stderr);
        assert!(
            error.contains("not visible")
                || error.contains("not public")
                || error.contains("schema needs one visible declaration"),
            "{error}"
        );
    }
    fixture_write(&integration, "use dep;\ncomptime struct View = reflect.record(dep.Fields);\ntest \"public schema\" { const item = View { value: dep.open() }; try testing.expect(item.value == 42); }\n").unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "verify_api"]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );

    fixture_write(
        &manifest,
        text.replace("root-module = 'tests.api'", "root-module = 'app'"),
    )
    .unwrap();
    let listed = trial.run(&["test", "--list", "--target", "verify_api"]);
    assert!(!listed.status.success());
    let error = String::from_utf8_lossy(&listed.stderr);
    assert!(error.contains("share root-module"), "{error}");
    assert!(error.contains("distinct module"), "{error}");
}

#[test]
fn discovers_named_tests_and_reports_source_failures() {
    let trial = init_trial();
    trial.add_test("bad", "fn main() -> i32 { return 7; }\n");
    let result = trial.run(&["test", "--profile", "iteration"]);
    assert!(!result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("PASS test_smoke"), "{output}");
    assert!(output.contains("FAIL test_bad"), "{output}");
    assert!(output.contains("runtime exited 7"), "{output}");
    assert!(output.contains("main.zeo:1:4"), "{output}");
    assert!(output.contains("1 passed; 1 failed"), "{output}");
    let selected = trial.run(&["test", "--target", "test_smoke"]);
    assert!(selected.status.success());
    let output = String::from_utf8(selected.stdout).unwrap();
    assert!(output.contains("1 passed; 0 failed"), "{output}");
    assert!(!output.contains("test_bad"), "{output}");
}

#[test]
fn failed_compilation_never_launches_a_stale_test() {
    let trial = init_trial();
    trial.add_test("edit", "fn main() -> i32 { return 0; }\n");
    assert!(
        trial
            .run(&["test", "--target", "test_edit"])
            .status
            .success()
    );
    fixture_write(
        trial.0.join("src/tests/edit/main.zeo"),
        "fn main() -> i32 { return false; }\n",
    )
    .unwrap();
    let result = trial.run(&["test", "--target", "test_edit"]);
    assert!(!result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("FAIL test_edit"), "{output}");
    assert!(output.contains("compilation failed"), "{output}");
    assert!(!output.contains("PASS test_edit"), "{output}");
    assert!(output.contains("expected i32, found bool"), "{output}");
}

#[test]
fn discovers_filters_and_reports_named_declarations() {
    let trial = init_trial();
    trial.add_test(
        "named",
        "test \"passes\" { try testing.expect(3 == 3); }\n\
         test \"fails\" { try testing.expect(3 == 4); }\n",
    );
    let listed = trial.run(&["test", "--target", "test_named", "--list"]);
    assert!(listed.status.success());
    let listing = String::from_utf8(listed.stdout).unwrap();
    assert!(listing.contains("test_named::passes"), "{listing}");
    assert!(listing.contains("test_named::fails"), "{listing}");
    let selected = trial.run(&[
        "test",
        "--target",
        "test_named",
        "--filter",
        "passes",
        "--profile",
        "iteration",
    ]);
    assert!(
        selected.status.success(),
        "{}",
        String::from_utf8_lossy(&selected.stderr)
    );
    let output = String::from_utf8(selected.stdout).unwrap();
    assert!(output.contains("PASS test_named::passes"), "{output}");
    assert!(!output.contains("::fails"), "{output}");
    let all = trial.run(&["test", "--target", "test_named", "--profile", "iteration"]);
    assert!(!all.status.success());
    let output = String::from_utf8(all.stdout).unwrap();
    assert!(output.contains("PASS test_named::passes"), "{output}");
    assert!(output.contains("FAIL test_named::fails"), "{output}");
    assert!(output.contains("propagated Result error"), "{output}");
    assert!(output.contains("main.zeo:2:16"), "{output}");
    assert!(output.contains("try testing.expect(3 == 4)"), "{output}");
    assert!(output.contains("  stderr:\n"), "{output}");
    assert!(output.contains("1 passed; 1 failed"), "{output}");
    let missing = trial.run(&["test", "--filter", "not-here"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no tests matched filter"));
}

#[test]
fn module_harnesses_keep_cases_isolated_and_filters_follow_edits() {
    let trial = init_trial();
    let manifest = trial.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    fixture_write(
        manifest,
        text.replace(
            "manifest-version = 1",
            "manifest-version = 1\nnative-sources = ['src/counter.c']",
        ),
    )
    .unwrap();
    trial.write_file(
        "src/counter.c",
        "static int counter;\nint next(void) { return counter++; }\n",
    );
    let source = "extern C fn next() -> i32;\n\
                  fn value() -> i32 { unsafe { return next(); } }\n\
                  test \"first\" { try testing.expect(value() == 0); }\n\
                  test \"second\" { try testing.expect(value() == 0); }\n";
    let app = trial.join("src/app/main.zeo");
    fixture_write(&app, source).unwrap();
    std::fs::create_dir(trial.join("src/worker")).unwrap();
    fixture_write(trial.join("src/worker/main.zeo"), source).unwrap();

    let run = |filter: Option<&str>, summary: &str, success| {
        let mut args = vec!["test", "--target", "app", "--jobs", "2"];
        if let Some(filter) = filter {
            args.extend(["--filter", filter]);
        }
        let result = trial.run(&args);
        let output = String::from_utf8(result.stdout).unwrap();
        assert_eq!(
            result.status.success(),
            success,
            "{output}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(output.contains(summary), "{output}");
        output
    };
    let selected = "app::main::second";
    run(Some(selected), "1 passed; 0 failed", true);
    run(None, "4 passed; 0 failed", true);
    run(None, "4 passed; 0 failed", true);
    let generated = trial.join("build/tests/.zeo-cache/generated");
    let harnesses = std::fs::read_dir(generated)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .filter(|code| code.contains("ZEO_TEST_INDEX"))
        .count();
    assert_eq!(harnesses, 2);
    let output = run(Some(selected), "1 passed; 0 failed", true);
    assert!(output.contains("PASS app::main::second"), "{output}");
    assert!(
        !output.contains("::first") && !output.contains("worker::"),
        "{output}"
    );

    trial.write_file(
        "src/counter.c",
        "static int counter = 1;\nint next(void) { return counter++; }\n",
    );
    let output = run(Some(selected), "0 passed; 1 failed", false);
    assert!(
        output.contains("FAIL app::main::second: propagated Result error"),
        "{output}"
    );

    fixture_write(
        app,
        source
            .replace(
                "\"first\" { try testing.expect(value() == 0)",
                "\"first\" { try testing.expect(1)",
            )
            .replace("value() == 0", "value() == 1"),
    )
    .unwrap();
    run(Some(selected), "1 passed; 0 failed", true);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn first_filter_respects_apple_developer_layout_with_automatic_and_explicit_selection() {
    use std::path::Path;
    use std::process::Command;

    let selection = Command::new("/usr/bin/xcode-select")
        .env_clear()
        .arg("-p")
        .output()
        .unwrap();
    assert!(selection.status.success(), "{selection:?}");
    let selection = String::from_utf8(selection.stdout).unwrap();
    let developer = Path::new(selection.trim()).canonicalize().unwrap();
    let stock = developer == Path::new("/Library/Developer/CommandLineTools")
        || (developer.ends_with("Contents/Developer")
            && developer
                .parent()
                .and_then(Path::parent)
                .is_some_and(|app| {
                    app.parent() == Some(Path::new("/Applications"))
                        && app.extension().is_some_and(|ext| ext == "app")
                }));

    for explicit in [false, true] {
        let trial = init_trial();
        fixture_write(
            trial.join("src/app/main.zeo"),
            "test \"first\" { try testing.expect(true); }\n\
             test \"selected\" { try testing.expect(true); }\n",
        )
        .unwrap();
        let run = |args: &[&str], summary: &str| {
            let mut command = common::zeo_bin();
            command
                .env_clear()
                .current_dir(&trial.0)
                .env("CC", "/usr/bin/clang")
                .env("PATH", "/usr/bin:/bin")
                .args(["test", "--target", "app", "--profile", "debug"])
                .args(args);
            if explicit {
                command.env("DEVELOPER_DIR", &developer);
            }
            let result = command.output().unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains(summary),
                "{stdout}\n{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        let images = || {
            std::fs::read_dir(trial.join("build/tests"))
                .unwrap()
                .map(Result::unwrap)
                .filter(|entry| entry.file_type().unwrap().is_file())
                .map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        run(&[], "2 passed; 0 failed");
        let full = images();
        assert_eq!(full.len(), 1);
        run(&["--filter", "selected"], "1 passed; 0 failed");
        let filtered = images();
        assert_eq!(filtered.len(), if stock { 1 } else { 2 });
        assert!(
            full.iter()
                .all(|(name, image)| filtered.get(name) == Some(image)),
            "filter changed the full test image"
        );
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn warm_filters_preserve_selection_dependent_native_flags() {
    let trial = init_trial();
    let manifest = trial.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    fixture_write(
        manifest,
        text.replace(
            "manifest-version = 1",
            "manifest-version = 1\nnative-sources = ['src/probe.c']",
        ),
    )
    .unwrap();
    trial.write_file(
        "src/probe.c",
        "static double mul_add(double a, double b, double c) { return a*b+c; }\n\
         int separate_ops(void) {\n\
           volatile double a = 0x1.0000002p0, b = 0x1.ffffffcp-1;\n\
           return mul_add(a, b, -1.0) == 0.0;\n}\n",
    );
    fixture_write(
        trial.join("src/app/main.zeo"),
        "extern C fn separate_ops() -> i32;\n\
         test \"selected native\" { unsafe { try testing.expect(separate_ops() == 1); } }\n\
         test \"selected control\" { try testing.expect(true); }\n\
         test \"other\" { try testing.expect(1.0 + 1.0 > 0.0); }\n",
    )
    .unwrap();
    let run = |filter: Option<&str>, counts: &str, success: bool| {
        let mut command = common::zeo_bin();
        command
            .env_clear()
            .current_dir(&trial.0)
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin")
            .args(["test", "--target", "app", "--jobs", "8"]);
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        if let Some(filter) = filter {
            command.args(["--filter", filter]);
        }
        let result = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert_eq!(
            result.status.success(),
            success,
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(stdout.contains(counts), "{stdout}");
        if !success {
            assert!(
                stdout.contains("FAIL app::main::selected native: propagated Result error"),
                "{stdout}"
            );
            assert!(!stdout.contains("::other"), "{stdout}");
        }
    };
    let check_filters = || {
        run(Some("selected native"), "0 passed; 1 failed", false);
        run(Some("selected"), "1 passed; 1 failed", false);
    };
    check_filters();
    run(None, "3 passed; 0 failed", true);
    check_filters();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn warm_filters_do_not_expose_harness_dispatch_to_native_initializers() {
    let trial = init_trial();
    let manifest = trial.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    fixture_write(
        manifest,
        text.replace(
            "manifest-version = 1",
            "manifest-version = 1\nnative-sources = ['src/probe.c']",
        ),
    )
    .unwrap();
    trial.write_file(
        "src/probe.c",
        "#include <stdlib.h>\n\
         __attribute__((constructor)) static void startup(void) {\n\
           if (getenv(\"ZEO_TEST_INDEX\")) _Exit(23);\n}\n",
    );
    fixture_write(
        trial.join("src/app/main.zeo"),
        "test \"selected\" { try testing.expect(true); }\n\
         test \"other\" { try testing.expect(true); }\n",
    )
    .unwrap();
    let run = |args: &[&str], counts: &str, success: bool| {
        let mut command = common::zeo_bin();
        command
            .env_clear()
            .current_dir(&trial.0)
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin")
            .args(["test", "--target", "app"])
            .args(args);
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        let result = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert_eq!(
            result.status.success(),
            success,
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(stdout.contains(counts), "{stdout}");
        if !success {
            assert!(stdout.contains("runtime trap; exit 23"), "{stdout}");
        }
    };
    run(&["--filter", "selected"], "1 passed; 0 failed", true);
    run(&[], "0 passed; 2 failed", false);
    run(&["--filter", "selected"], "1 passed; 0 failed", true);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn warm_filters_preserve_standalone_dispatch_with_custom_headers() {
    let trial = init_trial();
    trial.write_file(
        "include/stdlib.h",
        "#pragma clang system_header\n\
         #ifndef TEST_CUSTOM_STDLIB_H\n\
         #define TEST_CUSTOM_STDLIB_H\n\
         #include_next <stdlib.h>\n\
         static inline char *test_getenv(const char *key) { (void)key; return NULL; }\n\
         #define getenv test_getenv\n\
         #endif\n",
    );
    fixture_write(
        trial.join("src/app/main.zeo"),
        "test \"first\" { try testing.expect(true); }\n\
         test \"selected\" { try testing.expect(true); }\n",
    )
    .unwrap();
    let run = |args: &[&str], expected: &str, success: bool| {
        let mut command = common::zeo_bin();
        command
            .env_clear()
            .current_dir(&trial.0)
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin")
            .env("CPATH", trial.join("include"))
            .args(["test", "--target", "app", "--jobs", "8"])
            .args(args);
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        let result = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert_eq!(
            result.status.success(),
            success,
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(stdout.contains(expected), "{stdout}");
        if !success {
            assert!(stdout.contains("missing ZEO_TEST_INDEX"), "{stdout}");
        }
    };
    run(&["--filter", "selected"], "1 passed; 0 failed", true);
    run(&[], "0 passed; 2 failed", false);
    run(&["--filter", "selected"], "1 passed; 0 failed", true);
}

#[test]
fn legacy_test_expect_remains_a_compatibility_path() {
    let trial = init_trial();
    trial.add_test(
        "legacy",
        "test \"legacy\" { intrinsic.test.expect(false); }\n",
    );
    let result = trial.run(&["test", "--target", "test_legacy"]);
    assert!(!result.status.success());
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(
        output.contains("FAIL test_legacy::legacy: assertion failed"),
        "{output}"
    );
    assert!(output.contains("intrinsic.test.expect(false)"), "{output}");
}

#[test]
fn fallible_named_test_reports_try_site_after_deferred_cleanup() {
    let trial = init_trial();
    trial.add_test(
        "fallible",
        "extern C fn putchar(code: i32) -> i32;\n\
         fn verify(value: bool) -> Result<void, i32> {\n\
             if !value { return Result.Err(7); }\n\
             return Result.Ok;\n\
         }\n\
         test \"failure cleans up\" {\n\
             defer { unsafe { const written = putchar(68); } }\n\
             try verify(false);\n\
         }\n\
         test \"success\" { try verify(true); }\n",
    );
    let result = trial.run(&[
        "test",
        "--target",
        "test_fallible",
        "--profile",
        "iteration",
    ]);
    assert!(!result.status.success());
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(output.contains("PASS test_fallible::success"), "{output}");
    assert!(
        output.contains("FAIL test_fallible::failure cleans up"),
        "{output}"
    );
    assert!(output.contains("propagated Result error"), "{output}");
    assert!(output.contains("main.zeo:8:1"), "{output}");
    assert!(output.contains("Zeo test error code: 7"), "{output}");
    assert!(output.contains("  stdout:\n    D"), "{output}");
    assert!(output.contains('D'), "{output}");
}

#[test]
fn direct_result_error_and_unmarked_runtime_exit_have_distinct_reports() {
    let trial = init_trial();
    trial.add_test(
        "reasons",
        "extern C fn exit(code: i32) -> void;\n\
         test \"result error\" { return Result.Err(29); }\n\
         test \"runtime stop\" { unsafe { exit(23); } }\n",
    );
    let result = trial.run(&["test", "--target", "test_reasons"]);
    assert!(!result.status.success());
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(
        output.contains("FAIL test_reasons::result error: propagated Result error"),
        "{output}"
    );
    assert!(output.contains("Zeo test error code: 29"), "{output}");
    assert!(
        output.contains("FAIL test_reasons::runtime stop: runtime trap; exit 23"),
        "{output}"
    );
    assert!(output.contains("0 passed; 2 failed"), "{output}");
}

#[test]
fn report_blocks_keep_unicode_crlf_sites_and_captured_expectations() {
    let trial = init_trial();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let implementation = trial.0.join("src/app/café.zeo");
    let sidecar = trial.0.join("src/app/café_test.zeo");
    fixture_write(
        &implementation,
        "private fn answer() -> i32 { return 42; }\r\n",
    )
    .unwrap();
    fixture_write(
        &sidecar,
        "extern C fn putchar(code: i32) -> i32;\r\n\
         fn compare(expected: i32, actual: i32) -> Result<void, i32> {\r\n\
             if expected != actual {\r\n\
                 unsafe { const e0 = putchar(101); const e1 = putchar(120); const e2 = putchar(112); const e3 = putchar(101); const e4 = putchar(99); const e5 = putchar(116); const e6 = putchar(101); const e7 = putchar(100); const e8 = putchar(61); const want = putchar(48 + expected); const space = putchar(32); const a0 = putchar(97); const a1 = putchar(99); const a2 = putchar(116); const a3 = putchar(117); const a4 = putchar(97); const a5 = putchar(108); const a6 = putchar(61); const got = putchar(48 + actual); const newline = putchar(10); }\r\n\
                 return Result.Err(5);\r\n\
             }\r\n\
             return Result.Ok;\r\n\
         }\r\n\
         test \"passes\" { try testing.expect(answer() == 42); }\r\n\
         test \"expected actual\" { try compare(2, 3); }\r\n\
         test \"asserts\" { try testing.expect(false); }\r\n",
    )
    .unwrap();
    let listed = trial.run(&["test", "--list"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listing = String::from_utf8_lossy(&listed.stdout);
    assert!(
        listing.contains("app::café_test::expected actual"),
        "{listing}"
    );
    let filtered = trial.run(&["test", "--filter", "passes"]);
    assert!(
        filtered.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&filtered.stdout),
        String::from_utf8_lossy(&filtered.stderr)
    );
    let filtered_output = String::from_utf8_lossy(&filtered.stdout);
    assert!(
        filtered_output.contains("1 passed; 0 failed"),
        "{filtered_output}"
    );
    assert!(
        !filtered_output.contains("expected actual"),
        "{filtered_output}"
    );

    let result = trial.run(&["test", "--filter", "café_test"]);
    assert!(!result.status.success());
    let output = String::from_utf8_lossy(&result.stdout);
    let root = trial.0.to_string_lossy().replace('\\', "/");
    let normalized = output
        .replace("\\\\?\\", "")
        .replace('\\', "/")
        .replace(&root, "<project>");
    let expected = concat!(
        "FAIL app::café_test::asserts: propagated Result error\n",
        "  --> <project>/src/app/café_test.zeo:11:18\n",
        "  | test \"asserts\" { try testing.expect(false); }\n",
        "  |                  ^\n",
        "  stderr:\n",
        "    Zeo test failure at <project>/src/app/café_test.zeo:11:18\n",
        "    Zeo test error code: 1\n",
        "FAIL app::café_test::expected actual: propagated Result error\n",
        "  --> <project>/src/app/café_test.zeo:10:26\n",
        "  | test \"expected actual\" { try compare(2, 3); }\n",
        "  |                          ^\n",
        "  stdout:\n",
        "    expected=2 actual=3\n",
        "  stderr:\n",
        "    Zeo test failure at <project>/src/app/café_test.zeo:10:26\n",
        "    Zeo test error code: 5\n",
        "PASS app::café_test::passes\n",
        "1 passed; 2 failed\n",
    );
    assert_eq!(normalized, expected);
    assert!(!output.contains('\u{1b}'), "{output}");
}

#[test]
fn rejects_duplicate_named_tests_before_building() {
    let trial = init_trial();
    trial.add_test("duplicate", "test \"same\" { }\ntest \"same\" { }\n");
    let result = trial.run(&["test", "--target", "test_duplicate"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("duplicate named test 'same'"));
}

#[test]
fn libraries_with_named_tests_still_require_exports() {
    let trial = init_trial();
    let manifest = trial.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    fixture_write(
        &manifest,
        text.replacen("kind = \"executable\"", "kind = \"static-library\"", 1),
    )
    .unwrap();
    fixture_write(
        trial.join("src/app/main.zeo"),
        "fn identity<T>(value: T) -> T { return move value; }\ntest \"valid\" {}\n",
    )
    .unwrap();
    for command in ["check", "lint", "build"] {
        let result = trial.run(&[command, "--target", "app"]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{command}");
        assert!(
            stderr.contains("requires at least one export C function"),
            "{stderr}"
        );
    }
}

#[test]
fn check_and_lint_validate_named_test_targets_and_app_entry_points() {
    let trial = init_trial();
    let app = trial.join("src/app/main.zeo");
    let smoke = trial.join("src/tests/smoke/main.zeo");
    fixture_write(&app, "fn main() -> i32 { return 0; }\n").unwrap();
    fixture_write(
        &smoke,
        "fn identity<T>(value: T) -> T { return move value; }\n\
         test \"smoke\" { try testing.expect(identity::<bool>(true)); }\n",
    )
    .unwrap();
    let fetched = trial.run(&["fetch"]);
    assert!(
        fetched.status.success(),
        "{}",
        String::from_utf8_lossy(&fetched.stderr)
    );
    let commands = [["check", "--locked"], ["lint", "--deny-warnings"]];
    for args in commands {
        let result = trial.run(&args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    fixture_write(
        &smoke,
        "fn identity<T>(value: T) -> T { return move value; }\n\
         test \"bad type\" { try testing.expect(identity::<i32>(42)); }\n",
    )
    .unwrap();
    for args in commands {
        let result = trial.run(&args);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{args:?}");
        assert!(stderr.contains("expected bool, found"), "{stderr}");
        assert!(stderr.contains("main.zeo:2:"), "{stderr}");
    }

    fixture_write(&smoke, "fn main() -> i32 { return 0; }\n").unwrap();
    fixture_write(&app, "test \"unit test\" { try testing.expect(true); }\n").unwrap();
    for args in commands {
        let result = trial.run(&args);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{args:?}");
        assert!(stderr.contains("missing entry point"), "{stderr}");
    }
}

#[test]
fn discovers_unit_tests_in_implementation_files() {
    let trial = init_trial();
    std::fs::create_dir_all(trial.0.join("tests")).unwrap();
    std::fs::write(trial.0.join("tests/package.toml"), "invalid manifest").unwrap();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "private fn answer() -> i32 { return 42; }\n\
         fn main() -> i32 { return answer(); }\n\
         test \"calls private helper\" { try testing.expect(answer() == 42); }\n",
    )
    .unwrap();
    let listed = trial.run(&["test", "--list"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listing = String::from_utf8_lossy(&listed.stdout);
    assert!(
        listing.contains("app::main::calls private helper"),
        "{listing}"
    );
    let result = trial.run(&["test", "--filter", "calls private helper"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed; 0 failed"));
    let build = trial.run(&[
        "build",
        "package.toml",
        "-o",
        "build/app",
        "--target",
        "app",
    ]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
}

#[test]
fn discovers_tests_in_imported_modules_and_checks_their_bodies() {
    let trial = init_trial();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "use app.math as math;\nfn main() -> i32 { return math.answer(); }\n",
    )
    .unwrap();
    let module = trial.0.join("src/app/math/answer.zeo");
    fixture_write(
        &module,
        "pub fn answer() -> i32 { return 42; }\n\
         private fn secret() -> i32 { return 7; }\n\
         test \"private imported module\" { try testing.expect(secret() == 7); }\n",
    )
    .unwrap();
    let listed = trial.run(&["test", "--list"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(
        String::from_utf8_lossy(&listed.stdout)
            .contains("app::math::answer::private imported module")
    );
    let result = trial.run(&["test", "--filter", "private imported module"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    fixture_write(
        module,
        "pub fn answer() -> i32 { return 42; }\n\
         test \"bad body\" { try testing.expect(42); }\n",
    )
    .unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "app"]);
    assert!(!checked.status.success());
    assert!(String::from_utf8_lossy(&checked.stderr).contains("expected bool, found"));
}

#[test]
fn discovers_paired_sibling_tests_without_building_them_normally() {
    let trial = init_trial();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "private fn answer() -> i32 { return 42; }\nfn main() -> i32 { return answer(); }\n",
    )
    .unwrap();
    fixture_write(
        trial.0.join("src/app/main_test.zeo"),
        "test \"sibling case\" { try testing.expect(answer() == 42); }\n",
    )
    .unwrap();
    let listed = trial.run(&["test", "--list"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(String::from_utf8_lossy(&listed.stdout).contains("app::main_test::sibling case"));
    let result = trial.run(&["test", "--filter", "sibling case"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let build = trial.run(&[
        "build",
        "package.toml",
        "-o",
        "build/app",
        "--target",
        "app",
    ]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let sidecar = trial.0.join("src/app/main_test.zeo");
    fixture_write(&sidecar, "test \"bad body\" { try testing.expect(42); }\n").unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "app"]);
    assert!(!checked.status.success());
    assert!(String::from_utf8_lossy(&checked.stderr).contains("expected bool, found"));
    let build = trial.run(&[
        "build",
        "package.toml",
        "-o",
        "build/app",
        "--target",
        "app",
    ]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    std::fs::rename(&sidecar, trial.0.join("src/app/missing_test.zeo")).unwrap();
    let listed = trial.run(&["test", "--list"]);
    assert!(!listed.status.success());
    let error = String::from_utf8_lossy(&listed.stderr);
    assert!(error.contains("missing_test.zeo"), "{error}");
    assert!(error.contains("missing.zeo"), "{error}");
}

#[test]
fn sibling_private_access_stays_with_its_exact_implementation_file() {
    let trial = init_trial();
    fixture_write(
        trial.0.join("src/app/main.zeo"),
        "private struct Secret { private value: i32 }\nprivate fn secret() -> i32 { return 42; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    fixture_write(
        trial.0.join("src/app/other.zeo"),
        "private fn other_secret() -> i32 { return 7; }\n",
    )
    .unwrap();
    let sidecar = trial.0.join("src/app/main_test.zeo");
    fixture_write(
        &sidecar,
        "test \"paired private\" { const item = Secret { value: secret() }; try testing.expect(item.value == 42); }\n",
    )
    .unwrap();
    let run = trial.run(&["test", "--filter", "paired private"]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    fixture_write(
        &sidecar,
        "test \"unpaired private\" { try testing.expect(other_secret() == 7); }\n",
    )
    .unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "app"]);
    assert!(!checked.status.success());
    let error = String::from_utf8_lossy(&checked.stderr);
    assert!(error.contains("not visible"), "{error}");
    assert!(error.contains("other.zeo"), "{error}");
    assert!(error.contains("paired _test.zeo"), "{error}");

    fixture_write(
        trial.0.join("src/app/other.zeo"),
        "private struct OtherSecret { pub value: i32 }\n",
    )
    .unwrap();
    fixture_write(
        &sidecar,
        "test \"unpaired type\" { const item = OtherSecret { value: 7 }; try testing.expect(item.value == 7); }\n",
    )
    .unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "app"]);
    assert!(!checked.status.success());
    let error = String::from_utf8_lossy(&checked.stderr);
    assert!(error.contains("not visible"), "{error}");
    assert!(error.contains("other.zeo"), "{error}");

    fixture_write(
        trial.0.join("src/app/other.zeo"),
        "pub struct OtherSecret { private value: i32 }\nfn make_other() -> OtherSecret { return OtherSecret { value: 7 }; }\n",
    )
    .unwrap();
    fixture_write(
        &sidecar,
        "test \"unpaired field\" { const item = make_other(); try testing.expect(item.value == 7); }\n",
    )
    .unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "app"]);
    assert!(!checked.status.success());
    let error = String::from_utf8_lossy(&checked.stderr);
    assert!(error.contains("private field declared here"), "{error}");
    assert!(error.contains("other.zeo"), "{error}");

    std::fs::create_dir_all(trial.0.join("src/app/helper")).unwrap();
    fixture_write(
        trial.0.join("src/app/helper/api.zeo"),
        "private fn dependency_secret() -> i32 { return 7; }\n",
    )
    .unwrap();
    fixture_write(&sidecar, "use app.helper as helper;\ntest \"imported private\" { try testing.expect(helper.dependency_secret() == 7); }\n").unwrap();
    let checked = trial.run(&["check", "package.toml", "--target", "app"]);
    assert!(!checked.status.success());
    let error = String::from_utf8_lossy(&checked.stderr);
    assert!(error.contains("not visible"), "{error}");
    assert!(error.contains("api.zeo"), "{error}");
}
