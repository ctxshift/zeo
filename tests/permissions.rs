mod support;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo permissions {} {}",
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
fn derives_permissions_for_records_closures_and_async_tasks() {
    Workspace::new().run(include_str!("../examples/transfer.zeo"));
    Workspace::new().run(r#"
        struct Job{value:i32}
        fn add(job:Job,value:i32)->i32{return job.value+value;}
        fn main()->i32{const job=new Job{value:40};const environment=closure [move job] add;std.thread.require_send(&environment);std.thread.require_sync(&environment);return std.closure.call(environment,2);}
    "#);
}

#[test]
fn accepts_local_uses_and_rejects_nested_affine_transfers_and_promises() {
    let local = "local struct Handle{value:i32} async fn work(handle:Handle)->i32{await std.task.suspend();return handle.value;}fn main()->i32{const future=work(new Handle{value:42});var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);return std.task.run(move running);}";
    Workspace::new().run(local);
    for source in [
        local.replace("var slot=", "std.thread.require_send(&future);var slot="),
        local.replace("async fn work", "portable async fn work"),
        "local struct Handle{value:i32}struct Wrapper{handle:Handle}fn main()->i32{const wrapper=new Wrapper{handle:new Handle{value:42}};std.thread.require_send(&wrapper);return 42;}".into(),
        "fn main()->i32{const source=std.cancel.source();std.thread.require_sync(&source);return 42;}".into(),
        "async fn child()->i32{const source=std.cancel.source();const token=std.cancel.token(&source);await std.task.suspend();if std.cancel.requested(token){return 0;}return 42;}portable async fn parent()->i32{return await child();}fn main()->i32{return 42;}".into(),
        "local struct Handle{value:i32}fn work(h:Handle)->i32{return h.value;}fn main()->i32{const h=new Handle{value:42};const environment=closure [move h] work;unsafe{std.thread.require_send(&environment);}return std.closure.call(environment);}".into(),
    ] {
        let output=Workspace::new().command(&source,false);
        let error=String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && (error.contains("thread-affine") || error.contains("concurrent shared access")),"{error}");
    }
}

#[test]
fn permission_changes_recheck_callers_without_changing_c_layout() {
    let work = Workspace::new();
    let source = "struct Value{value:i32} async fn work()->i32{const v=new Value{value:42};await std.task.suspend();return v.value;}fn main()->i32{const future=work();var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);return std.task.run(move running);}";
    let output = work.command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let before = std::fs::read(work.0.join("output.c")).unwrap();
    let changed = source.replacen("struct Value", "local struct Value", 1);
    let output = work.command(&changed, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(before, std::fs::read(work.0.join("output.c")).unwrap());
    let build = |text: &str| {
        support::write(work.0.join("input.zeo"), text).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(work.0.join("input.zeo"))
            .arg("-o")
            .arg(work.0.join("cached.exe"))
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
    build(source);
    build(source);
    let changed_log = build(&changed);
    assert!(changed_log.contains("check: checked"), "{changed_log}");
    if !changed_log.contains("reuse disabled") {
        assert!(
            changed_log.contains("object /input.zeo: reused"),
            "{changed_log}"
        );
    }
    assert!(changed_log.contains("transfer changed"), "{changed_log}");
    let checked = source.replace("var slot=", "std.thread.require_send(&future);var slot=");
    let output = work.command(&checked, true);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rejected = checked.replacen("struct Value", "local struct Value", 1);
    let output = work.command(&rejected, true);
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("thread-affine")
    );
}
