use crate::common::{self, Workspace};
use std::path::Path;
use std::process::{Command, Output};

fn run(workspace: &Workspace, source: &Path, options: &[&str]) -> Output {
    let output = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(workspace.executable())
        .args(options)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Command::new(workspace.executable()).output().unwrap()
}

fn assert_panic(output: Output, message: &str, site: Option<&str>) {
    assert_eq!(output.status.code(), Some(101), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    let mut lines = stderr.lines();
    assert_eq!(lines.next(), Some(message));
    if let Some(site) = site {
        assert!(
            lines
                .next()
                .is_some_and(|line| line.starts_with("  at ") && line.ends_with(site)),
            "{stderr}"
        );
    }
    assert_eq!(lines.next(), None, "{stderr}");
}

#[test]
fn reports_the_innermost_division_in_debug_and_preserves_profile_controls() {
    let work = Workspace::new("zeo-panic-division");
    let text = "fn divide(x: i32) -> i32 {\n    return 42 / x;\n}\n\
                fn main() -> i32 { return 84 / divide(0); }\n";
    let source = work.source(text);
    let message = "Zeo panic: division by zero";
    for profile in ["debug", "iteration", "shipping"] {
        let output = run(&work, &source, &["--profile", profile]);
        assert_panic(
            output,
            message,
            (profile == "debug").then_some("input.zeo:2"),
        );
    }
    work.source(&text.replace("    return 42", "\n    return 42"));
    assert_panic(
        run(&work, &source, &["--profile", "debug"]),
        message,
        Some("input.zeo:3"),
    );
    work.source(&text.replace("divide(0)", "divide(2)"));
    let valid = run(
        &work,
        &source,
        &["--profile", "debug", "--runtime-checks", "off"],
    );
    assert_eq!(valid.status.code(), Some(4), "{valid:?}");
    assert!(valid.stderr.is_empty(), "{valid:?}");
}

#[test]
fn explicit_checks_keep_their_debug_site_with_implicit_checks_off() {
    let work = Workspace::new("zeo-panic-explicit");
    for (text, message) in [
        (
            "fn narrow(x: i32) -> u8 {\n    return intrinsic.num.assert_exact(u8, x);\n}\n\
             fn main() -> i32 { _ = narrow(256); return 0; }\n",
            "Zeo panic: numeric conversion failed",
        ),
        (
            "fn shift(x: u128, n: u8) -> u128 {\n    return intrinsic.num.wrapping_shl(x, n);\n}\n\
             fn main() -> i32 { _ = shift(1, 128); return 0; }\n",
            "Zeo panic: invalid shift count",
        ),
    ] {
        let source = work.source(text);
        assert_panic(
            run(
                &work,
                &source,
                &["--profile", "debug", "--runtime-checks", "off"],
            ),
            message,
            Some("input.zeo:2"),
        );
    }
}

#[test]
fn reports_the_failing_site_on_a_worker_thread() {
    let work = Workspace::new("zeo-panic-worker");
    let source = work.source(
        "\
use intrinsic;
portable async fn work(x: i32) -> i32 {
    await intrinsic.task.suspend();
    return 42 / x;
}
fn main() -> i32 {
    var storage = intrinsic.cpu.storage(work);
    match intrinsic.cpu.start(&mut storage, work(0)) {
        Result.Ok(worker) => {
            const value = intrinsic.cpu.run(move worker);
            intrinsic.cpu.shutdown(&mut storage);
            return value;
        }
        Result.Err(pending) => {
            intrinsic.task.discard(move pending);
            return 1;
        }
    }
}
",
    );
    assert_panic(
        run(&work, &source, &["--profile", "debug"]),
        "Zeo panic: division by zero",
        Some("input.zeo:4"),
    );
}

#[test]
fn async_poll_restores_generated_lines_and_reports_the_reached_array_access() {
    let work = Workspace::new("zeo-panic-async");
    let text = "\
use intrinsic;
async fn work(x: usize) -> i32 {
    const a: [i32; 2] = [10, 20];
    const first = a[0];
    await intrinsic.task.suspend();
    if x == 0 {
        return first;
    }
    return a[x];
}
fn main() -> i32 {
    const future = work(0);
    var storage = intrinsic.task.storage(work);
    const running = intrinsic.task.start(&mut storage, move future);
    return intrinsic.task.run(move running);
}
";
    let source = work.source(text);
    let skipped = run(&work, &source, &["--profile", "debug"]);
    assert_eq!(skipped.status.code(), Some(10), "{skipped:?}");
    assert!(skipped.stderr.is_empty(), "{skipped:?}");

    let c = work.join("code.c");
    let emitted = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&c)
        .output()
        .unwrap();
    assert!(emitted.status.success(), "{emitted:?}");
    let c = std::fs::read_to_string(c).unwrap();
    for line in [4, 9] {
        let (index, _) = c
            .lines()
            .enumerate()
            .find(|(_, directive)| {
                directive.starts_with(&format!("#line {line} ")) && directive.contains("input.zeo")
            })
            .unwrap();
        let mut tail = c.lines().skip(index + 1);
        assert!(tail.next().unwrap().contains("zeo_bounds_failure"));
        assert_eq!(tail.next(), Some("#line 1 \"<zeo-generated>\""));
    }

    work.source(&text.replace("work(0)", "work(5)"));
    assert_panic(
        run(&work, &source, &["--profile", "debug"]),
        "Zeo panic: array index out of bounds",
        Some("input.zeo:9"),
    );
}

#[cfg(unix)]
#[test]
fn debug_panic_preserves_trigraph_spelling_in_source_filenames() {
    let work = Workspace::new("zeo-panic-trigraph");
    let source = work.write_file(
        "pick??!.zeo",
        "fn pick(x: usize) -> i32 {\n    const a = [10, 20];\n    return a[x];\n}\n\
         fn main() -> i32 { return pick(5); }\n",
    );
    assert_panic(
        run(&work, &source, &["--profile", "debug"]),
        "Zeo panic: array index out of bounds",
        Some("pick??!.zeo:3"),
    );
}
