mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo async {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn command(&self, source: &str, build: bool) -> Output {
        let path = self.0.join("input.zeo");
        support::write(&path, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg(if build { "build" } else { "emit-c" })
            .arg(path)
            .arg("-o")
            .arg(self.0.join(if build {
                if cfg!(windows) {
                    "program.exe"
                } else {
                    "program"
                }
            } else {
                "output.c"
            }))
            .output()
            .unwrap()
    }
    fn run(&self, source: &str) {
        let output = self.command(source, true);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(
                self.0
                    .join(format!("program{}", std::env::consts::EXE_SUFFIX))
            )
            .status()
            .unwrap()
            .code(),
            Some(42)
        );
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn suspends_and_resumes_in_stable_caller_storage() {
    let work = Workspace::new();
    let source = include_str!("../examples/async_frames.zeo");
    work.run(source);
    let output = work.command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(work.0.join("output.c")).unwrap();
    assert!(c.contains("_frame"));
    assert!(c.contains("zeo_resume_"));
    assert!(!c.contains("malloc("));
}
#[test]
fn rejects_running_frame_moves_reclamation_and_leaks() {
    let prefix = "async fn work(value:i32)->i32{await std.task.suspend();return value;}";
    let cases = [
        (
            "const future=work(42);var storage=std.task.storage(work);const running=std.task.start(&mut storage,move future);const copied=storage;return std.task.run(move running);",
            "borrow",
        ),
        (
            "const future=work(42);var storage=std.task.storage(work);const running=std.task.start(&mut storage,move future);storage=std.task.storage(work);return std.task.run(move running);",
            "borrow",
        ),
        (
            "const future=work(42);var storage=std.task.storage(work);const running=std.task.start(&mut storage,move future);std.ownership.leak(move running);return 42;",
            "complete",
        ),
        (
            "const future=work(42);var storage=std.task.storage(work);const running=std.task.start(&mut storage,move future);return 42;",
            "unreleased",
        ),
        ("const future=work(42);return 42;", "unreleased"),
        ("return await work(42);", "async function"),
        (
            "const future=work(42);var storage=std.task.storage(work);const running=std.task.start(&mut storage,move future);defer std.task.run(move running);return 42;",
            "deferred",
        ),
    ];
    for (body, expected) in cases {
        let output = Workspace::new().command(&format!("{prefix} fn main()->i32{{{body}}}"), false);
        let error = String::from_utf8_lossy(&output.stderr);
        let diagnostics = error
            .lines()
            .filter(|line| line.contains(": error:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !output.status.success() && diagnostics.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn runs_control_flow_results_and_explicit_cleanup_after_suspension() {
    Workspace::new().run(r#"
        resource struct File { id:i32 }
        fn close(file:File)->void {unsafe{std.ownership.assume_released(move file);}}
        async fn child(value:i32)->Result<i32,i32> {await std.task.suspend();if value==2{return Result.Err(42);}return Result.Ok(value);}
        async fn work(fail:bool)->Result<i32,i32> {
            const file=new File{id:42}; defer close(move file);
            var i=0;
            while i<2 {const number=try await child(i);i=number+1;}
            if fail {const bad=try await child(2);return Result.Ok(bad);}
            match await child(40) {Result.Ok(value)=>{await std.task.suspend();return Result.Ok(value+2);} Result.Err(error)=>{return Result.Err(error);}}
        }
        fn execute(fail:bool)->i32 {const future=work(fail);var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);match std.task.run(move running){Result.Ok(value)=>{return value;}Result.Err(error)=>{return error;}}}
        fn main()->i32 {if execute(true)!=42{return 1;}return execute(false);}
    "#);
}
#[test]
fn rejects_recursive_frames_and_completion_laundering() {
    let cases = [
        (
            "async fn work()->i32{return await work();} fn main()->i32{return 42;}",
            "recursive caller-owned",
        ),
        (
            "async fn child()->i32{await std.task.suspend();return 42;} async fn wrapper(handle:RunningTask<child>)->i32{return std.task.run(move handle);} fn main()->i32{const future=child();var slot=std.task.storage(child);const running=std.task.start(&mut slot,move future);const outer=wrapper(move running);std.ownership.leak(move outer);return 42;}",
            "must complete",
        ),
        (
            "async fn work()->i32{return 42;} fn bad<'a>(input:&'a i32)->RunningTask<'a,work>{var slot=std.task.storage(work);return std.task.start(&mut slot,work());} fn main()->i32{return 42;}",
            "returned borrow",
        ),
    ];
    for (source, expected) in cases {
        let output = Workspace::new().command(source, false);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}
#[test]
fn invalidates_allocating_callers_only_when_observed_frame_changes() {
    let work = Workspace::new();
    let app = work.0.join("app");
    std::fs::create_dir(&app).unwrap();
    support::write(app.join("main.zeo"),"fn main()->i32{const future=work();var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);return std.task.run(move running)+other();}").unwrap();
    support::write(app.join("other.zeo"), "fn other()->i32{return 0;}").unwrap();
    let helper = app.join("helper.zeo");
    support::write(
        &helper,
        "async fn work()->i32{await std.task.suspend();return 42;}",
    )
    .unwrap();
    let build = || {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&app)
            .arg("-o")
            .arg(work.0.join("program.exe"))
            .arg("--cache-dir")
            .arg(work.0.join("cache"))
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
    build();
    let warm = build();
    if warm.contains("reuse disabled") {
        return;
    }
    assert!(
        warm.contains("check: reused") && warm.contains("object /main.zeo: reused"),
        "{warm}"
    );
    support::write(
        &helper,
        "async fn work()->i32{await std.task.suspend();return 43;}",
    )
    .unwrap();
    let body = build();
    assert!(
        body.contains("object /main.zeo: reused") && body.contains("object /helper.zeo: compiled"),
        "{body}"
    );
    support::write(
        &helper,
        "async fn work()->i32{const extra=[40,0];await std.task.suspend();return extra[0]+2;}",
    )
    .unwrap();
    let layout = build();
    assert!(
        layout.contains("object /main.zeo: compiled")
            && layout.contains("object /other.zeo: reused"),
        "{layout}"
    );
    assert_eq!(
        Command::new(work.0.join("program.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn preserves_external_borrows_and_returns_owning_results() {
    Workspace::new().run(r#"
        resource struct File {id:i32}
        async fn work(value:&mut i32)->File {await std.task.suspend();*value=*value+2;return new File{id:*value};}
        fn main()->i32 {var value=40;const future=work(&mut value);var slot=std.task.storage(work);const handle=std.task.start(&mut slot,move future);const file=std.task.run(move handle);const answer=file.id;unsafe{std.ownership.assume_released(move file);}if value!=42{return 1;}return answer;}
    "#);
    let source = "async fn work(value:&mut i32)->i32{await std.task.suspend();*value=42;return *value;}fn main()->i32{var value=0;const future=work(&mut value);var slot=std.task.storage(work);const handle=std.task.start(&mut slot,move future);value=1;return std.task.run(move handle);}";
    let output = Workspace::new().command(source, false);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("live borrow"));
}
