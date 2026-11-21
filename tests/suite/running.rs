use crate::common;
use common::Workspace;
use std::process::Command;

fn init_trial() -> Workspace {
    let trial = common::init_minimal_app("zeo-run-test");
    std::fs::write(
        trial.join("src/app/main.zeo"),
        "use app.math as math;\nfn main() -> i32 { if math.answer() == 42 { return 0; } return 1; }\n",
    )
    .unwrap();
    trial
}
#[test]
fn build_uses_project_defaults_and_requires_a_choice_between_apps() {
    let trial = init_trial();
    let built = trial.zeo(&["build", "--explain"]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(report.contains("profile: iteration"), "{report}");
    let app = trial.0.join(if cfg!(windows) {
        "build/app.exe"
    } else {
        "build/app"
    });
    assert_eq!(Command::new(&app).status().unwrap().code(), Some(0));

    let manifest = trial.0.join("package.toml");
    let mut text = std::fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[targets.other]\nkind = 'executable'\nroot-module = 'other'\n");
    std::fs::write(&manifest, text).unwrap();
    std::fs::create_dir_all(trial.0.join("src/other")).unwrap();
    std::fs::write(
        trial.0.join("src/other/main.zeo"),
        "fn main() -> i32 { return 0; }",
    )
    .unwrap();
    let ambiguous = trial.zeo(&["build"]);
    assert!(!ambiguous.status.success());
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("--target NAME"));
    let selected = trial.zeo(&["build", "--target", "other"]);
    assert!(
        selected.status.success(),
        "{}",
        String::from_utf8_lossy(&selected.stderr)
    );
    assert!(
        trial
            .0
            .join(if cfg!(windows) {
                "build/other.exe"
            } else {
                "build/other"
            })
            .is_file()
    );

    std::fs::write(
        trial.0.join("standalone.zeo"),
        "fn main() -> i32 { return 0; }",
    )
    .unwrap();
    let standalone = trial.zeo(&["build", "standalone.zeo"]);
    assert!(
        standalone.status.success(),
        "{}",
        String::from_utf8_lossy(&standalone.stderr)
    );
    assert!(
        trial
            .0
            .join(if cfg!(windows) {
                "build/standalone.exe"
            } else {
                "build/standalone"
            })
            .is_file()
    );
}

#[test]
fn compiles_selected_named_tests_without_a_written_main() {
    let trial = init_trial();
    std::fs::write(
        trial.0.join("src/app/main.zeo"),
        "test \"passes with spaces\" { if 2 + 2 != 4 { return Result.Err(1); } }\n\
         test \"returns failure\" { return Result.Err(7); }\n",
    )
    .unwrap();
    let executable = if cfg!(windows) {
        "build/named.exe"
    } else {
        "build/named"
    };
    let build = |name: &str| {
        trial.zeo(&[
            "build",
            "package.toml",
            "-o",
            executable,
            "--target",
            "app",
            "--profile",
            "iteration",
            "--test-name",
            name,
        ])
    };
    for (name, expected) in [("passes with spaces", 0), ("returns failure", 101)] {
        let result = build(name);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let status = Command::new(trial.0.join(executable)).status().unwrap();
        assert_eq!(status.code(), Some(expected));
    }
    let missing = build("missing");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("expected exactly one named test"));
    let without_main = trial.zeo(&[
        "build",
        "package.toml",
        "-o",
        executable,
        "--target",
        "app",
        "--profile",
        "iteration",
    ]);
    assert!(!without_main.status.success());
    assert!(String::from_utf8_lossy(&without_main.stderr).contains("missing entry point"));
    std::fs::write(
        trial.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return 0; }\n\
         test \"passes with spaces\" { if 2 + 2 != 4 { return Result.Err(1); } }\n\
         test \"type error\" { const invalid: bool = 1; }\n",
    )
    .unwrap();
    let ordinary = trial.zeo(&[
        "build",
        "package.toml",
        "-o",
        executable,
        "--target",
        "app",
        "--profile",
        "iteration",
    ]);
    assert!(
        ordinary.status.success(),
        "{}",
        String::from_utf8_lossy(&ordinary.stderr)
    );
    assert_eq!(
        Command::new(trial.0.join(executable))
            .status()
            .unwrap()
            .code(),
        Some(0)
    );
    let invalid_test = build("type error");
    assert!(!invalid_test.status.success());
    assert!(String::from_utf8_lossy(&invalid_test.stderr).contains("expected bool"));
}

#[test]
fn runs_a_standalone_package_with_profiles_and_persistent_cache() {
    let trial = init_trial();
    let iteration = trial.zeo(&["run", "--profile", "iteration"]);
    assert!(
        iteration.status.success(),
        "{}",
        String::from_utf8_lossy(&iteration.stderr)
    );
    assert!(
        trial
            .0
            .join(if cfg!(windows) {
                "build/app.exe"
            } else {
                "build/app"
            })
            .exists()
    );
    assert!(trial.0.join("build/.zeo-cache").exists());
    let shipping = trial.zeo(&["run", "--profile", "shipping", "--", "arg with spaces"]);
    assert!(
        shipping.status.success(),
        "{}",
        String::from_utf8_lossy(&shipping.stderr)
    );
}

#[test]
fn propagates_program_status_and_never_runs_stale_output() {
    let trial = init_trial();
    let source = trial.0.join("src/app/main.zeo");
    std::fs::write(&source, "fn main() -> i32 { return 42; }\n").unwrap();
    let result = trial.zeo(&["run"]);
    assert_eq!(result.status.code(), Some(42));
    std::fs::write(&source, "fn main() -> i32 { return false; }\n").unwrap();
    let result = trial.zeo(&["run"]);
    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("expected i32, found bool"), "{error}");
    assert!(error.contains("program was not run"), "{error}");
}

#[test]
#[cfg(windows)]
fn explains_cold_warm_edit_and_profile_builds() {
    let trial = init_trial();
    let build = |profile| {
        let result = trial.zeo(&[
            "build",
            "package.toml",
            "-o",
            "build/app.exe",
            "--target",
            "app",
            "--profile",
            profile,
            "--cache-dir",
            "build/custom-cache",
            "--explain",
        ]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stderr).unwrap()
    };
    let cold = build("iteration");
    assert!(cold.contains("summary: check checked;"), "{cold}");
    assert!(cold.contains("link linked (cold cache)"), "{cold}");
    assert!(
        cold.contains("artifacts: output build/app.exe; cache"),
        "{cold}"
    );
    assert!(cold.contains("custom-cache"), "{cold}");
    let warm = build("iteration");
    assert!(warm.contains("summary: check reused;"), "{warm}");
    assert!(warm.contains("link reused"), "{warm}");
    assert!(warm.contains("objects 2 reused, 0 compiled"), "{warm}");
    std::fs::write(
        trial.0.join("src/app/math/answer.zeo"),
        "pub fn answer() -> i32 { return 43; }\n",
    )
    .unwrap();
    let edited = build("iteration");
    assert!(edited.contains("summary: check checked;"), "{edited}");
    assert!(edited.contains("link linked (objects changed)"), "{edited}");
    let switched = build("shipping");
    assert!(switched.contains("summary: check reused;"), "{switched}");
    assert!(
        switched.contains("link linked (profile changed)"),
        "{switched}"
    );
}
