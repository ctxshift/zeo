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
