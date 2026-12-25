mod common;

use common::Workspace;
use serde_json::Value;
use std::io;
use std::process::{Command, Output, Stdio};
use zeo::editor_surface;

const TOPICS: [&str; 13] = [
    "overview",
    "list",
    "core",
    "std",
    "ownership",
    "errors",
    "memory",
    "packages",
    "testing",
    "ffi",
    "wasm",
    "verification",
    "cli",
];

fn run(args: &[&str]) -> Output {
    common::zeo_bin().args(args).output().unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

fn guide_json(topic: &str) -> Value {
    serde_json::from_str(&success(run(&["guide", topic, "--format=json"]))).unwrap()
}

#[test]
fn guide_topics_have_consistent_human_and_json_output() {
    let build_info = success(run(&["--build-info"]));
    let version = build_info
        .lines()
        .next()
        .unwrap()
        .strip_prefix("zeo ")
        .unwrap();
    let surface = build_info
        .lines()
        .find_map(|line| line.strip_prefix("language surface: "))
        .unwrap();
    let overview = success(run(&["guide", "overview"]));
    assert_eq!(success(run(&["guide"])), overview);

    for topic in TOPICS {
        let human = success(run(&["guide", topic]));
        let mut report = guide_json(topic);
        assert_eq!(report["schema_version"], 1);
        assert_eq!(report["version"], version);
        assert_eq!(report["language_surface"], surface);
        assert_eq!(report["topic"], topic);
        assert_eq!(report["body"], human);
        assert_eq!(report["bytes"], human.len());
        let title = report["title"].as_str().unwrap();
        assert!(human.starts_with(title), "{topic}: {human}");
        assert!(!report["summary"].as_str().unwrap().is_empty());
        if !matches!(topic, "list" | "core" | "std") {
            assert!(human.len() <= 4096, "{topic}: {} bytes", human.len());
        }
        let index = report["topics"].as_array().unwrap();
        if topic == "list" {
            assert_eq!(index.len(), TOPICS.len());
            for (entry, name) in index.iter().zip(TOPICS) {
                assert_eq!(entry["name"], name);
                for field in ["name", "title", "summary"] {
                    assert!(human.contains(entry[field].as_str().unwrap()));
                }
            }
        } else {
            assert!(index.is_empty());
        }
        assert_eq!(
            report["commands"].as_array().unwrap().is_empty(),
            !matches!(topic, "overview" | "cli")
        );
        if std::env::var_os("ZEO_TEST_COMPILER").is_some() {
            let reference = Command::new(env!("CARGO_BIN_EXE_zeo"))
                .args(["guide", topic, "--format=json"])
                .output()
                .unwrap();
            let mut reference: Value = serde_json::from_str(&success(reference)).unwrap();
            // Each compiler reports the fingerprint of its own language implementation.
            for report in [&mut report, &mut reference] {
                report.as_object_mut().unwrap().remove("language_surface");
            }
            assert_eq!(report, reference, "{topic}");
        }
    }
}

#[test]
fn core_guide_matches_the_live_editor_vocabulary() {
    let core = success(run(&["guide", "core"]));
    for (label, names) in [
        ("Reserved keywords", editor_surface::reserved_keywords()),
        ("Built-in types", editor_surface::builtin_type_names()),
    ] {
        assert!(core.contains(&format!("{label}: {}", names.join(", "))));
    }
    for (_, signature) in editor_surface::comptime_entries() {
        assert!(
            core.lines().any(|line| line.trim() == *signature),
            "{signature}"
        );
    }
    for (name, reference) in [
        ("std-mem.zeo", include_str!("../assets/std-mem.zeo")),
        ("std-text.zeo", include_str!("../assets/std-text.zeo")),
        ("std-ffi.zeo", include_str!("../assets/std-ffi.zeo")),
    ] {
        let signature_section = format!("{name}\n{}", reference.replace("\r\n", "\n"));
        assert!(core.contains(&signature_section), "{name}");
    }
    for module in [
        "text",
        "bytes",
        "vector",
        "string_builder",
        "fmt",
        "decimal",
        "json_writer",
    ] {
        assert!(core.contains(&format!("core.{module}")));
    }
    assert!(!core.contains("core.slice"));
    assert!(core.contains("Use core.mem for slice operations such as subslice."));
}

#[test]
fn std_guide_describes_modules_and_dependency_commands() {
    let std = success(run(&["guide", "std"]));
    for module in [
        "console", "file", "fs", "io", "env", "os", "net", "sync", "time", "process",
    ] {
        assert!(std.contains(&format!("std.{module}")));
    }
    for term in [
        "[dependencies]",
        "zeo fetch",
        "zeo lock",
        "--locked",
        "offline",
    ] {
        assert!(std.contains(term), "{term}");
    }
}

#[test]
fn overview_example_typechecks_and_runs_its_test_without_dependencies() {
    let workspace = Workspace::new("zeo-guide-example");
    let overview = success(run(&["guide"]));
    let block = |language| {
        overview
            .split_once(&format!("```{language}\n"))
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0
    };
    std::fs::create_dir_all(workspace.join("src/app")).unwrap();
    std::fs::write(workspace.join("package.toml"), block("toml")).unwrap();
    std::fs::write(workspace.join("src/app/main.zeo"), block("zeo")).unwrap();
    success(workspace.zeo(&["check", "--package-cache", "empty-cache"]));
    let tests = success(workspace.zeo(&["test", "--package-cache", "empty-cache"]));
    assert!(tests.contains("twice doubles an integer"), "{tests}");
    assert!(tests.contains("1 passed; 0 failed"), "{tests}");
    assert!(!workspace.join("empty-cache").exists());
}

#[test]
fn cli_guide_matches_the_commands_and_help_dispatch() {
    let top = success(run(&["--help"]));
    let cli = guide_json("cli");
    let overview = guide_json("overview");
    let commands = cli["commands"].as_array().unwrap();
    let names: Vec<_> = commands
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, common::CLI_COMMAND_NAMES);
    let explain = commands
        .iter()
        .find(|entry| entry["name"] == "explain")
        .unwrap();
    assert_eq!(explain["summary_usage"], "explain CODE|--list");
    assert_eq!(explain["category"], "reference");
    let mut expected_rows = Vec::new();
    for entry in commands {
        let name = entry["name"].as_str().unwrap();
        let usage = entry["summary_usage"].as_str().unwrap();
        let summary = entry["summary"].as_str().unwrap();
        assert_eq!(usage.split_whitespace().next(), Some(name));
        expected_rows.push(format!("  {usage:<21} {summary}"));
        assert!(!entry["category"].as_str().unwrap().is_empty());
        let help = success(run(&[name, "--help"]));
        assert!(help.starts_with(&format!("zeo {name}")), "{help}");
    }
    for text in [
        top.as_str(),
        cli["body"].as_str().unwrap(),
        overview["body"].as_str().unwrap(),
    ] {
        assert_eq!(
            common::command_summary_rows(text).collect::<Vec<_>>(),
            expected_rows
        );
    }
    assert_eq!(overview["commands"], cli["commands"]);
}

#[test]
fn guide_accepts_both_format_spellings_and_reports_argument_errors() {
    let human = success(run(&["guide"]));
    assert_eq!(success(run(&["guide", "--format=human"])), human);
    assert_eq!(success(run(&["guide", "--format", "human"])), human);
    assert_eq!(
        success(run(&["guide", "--format", "json", "list"])),
        success(run(&["guide", "list", "--format=json"]))
    );
    let help = success(run(&["guide", "--help"]));
    assert_eq!(success(run(&["guide", "-h"])), help);
    assert_eq!(success(run(&["guide", "core", "--help"])), help);
    for (args, expected) in [
        (
            &["missing"][..],
            "unknown guide topic 'missing'; run 'zeo guide list'",
        ),
        (&["--format=xml"][..], "expected guide format human or json"),
        (&["--format="][..], "expected guide format human or json"),
        (&["--format"][..], "--format requires a value"),
        (&["--format", "--help"][..], "--format requires a value"),
        (
            &["--format=json", "--format", "human"][..],
            "--format may only be specified once",
        ),
        (
            &["overview", "list"][..],
            "expected at most one guide topic",
        ),
        (&["--unknown"][..], "unknown guide option '--unknown'"),
        (
            &["--diagnostic-format=json"][..],
            "unknown guide option '--diagnostic-format=json'",
        ),
    ] {
        let output = common::zeo_bin().arg("guide").args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(expected), "{args:?}: {error}");
    }
}

#[test]
fn guide_runs_in_an_empty_directory_without_a_native_compiler() {
    let workspace = Workspace::new("zeo-guide-offline");
    for args in [&["guide"][..], &["guide", "core"][..]] {
        let output = common::zeo_bin()
            .current_dir(&workspace.0)
            .env("CC", "no-such-native-compiler")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(success(output), success(run(args)));
    }
    assert!(std::fs::read_dir(&workspace.0).unwrap().next().is_none());
}

#[test]
fn oversized_guide_format_is_reported_as_invalid_or_unreadable() {
    let value = "x".repeat(4097);
    let output = run(&["guide", "--format", &value]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("expected guide format human or json")
            || error.contains("could not read argument as UTF-8 within the argument size limit"),
        "{error}"
    );
}

#[test]
fn rust_guide_exits_cleanly_when_stdout_is_closed() {
    for args in [
        &["guide", "core"][..],
        &["guide", "core", "--format=json"][..],
        &["guide", "--help"][..],
    ] {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .args(args)
            .stdout(Stdio::from(writer))
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {:?}", output.stderr);
        assert!(output.stderr.is_empty(), "{args:?}: {:?}", output.stderr);
    }
}
