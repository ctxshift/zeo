mod common;
mod support;
use common::Workspace;
#[test]
fn derives_permissions_for_records_closures_and_async_tasks() {
    Workspace::new("zeo-permissions").run_program(include_str!("../examples/transfer.zeo"));
    Workspace::new("zeo-permissions").run_program(r#"
        struct Job{value:i32}
        fn add(job:Job,value:i32)->i32{return job.value+value;}
        fn main()->i32{const job=new Job{value:40};const environment=closure [move job] add;std.thread.require_send(&environment);std.thread.require_sync(&environment);return std.closure.call(environment,2);}
    "#);
}

#[test]
fn accepts_local_uses_and_rejects_nested_affine_transfers_and_promises() {
    let local = "local struct Handle{value:i32} async fn work(handle:Handle)->i32{await std.task.suspend();return handle.value;}fn main()->i32{const future=work(new Handle{value:42});var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);return std.task.run(move running);}";
    Workspace::new("zeo-permissions").run_program(local);
    for source in [
        local.replace("var slot=", "std.thread.require_send(&future);var slot="),
        local.replace("async fn work", "portable async fn work"),
        "local struct Handle{value:i32}struct Wrapper{handle:Handle}fn main()->i32{const wrapper=new Wrapper{handle:new Handle{value:42}};std.thread.require_send(&wrapper);return 42;}".into(),
        "fn main()->i32{const source=std.cancel.source();std.thread.require_sync(&source);return 42;}".into(),
        "async fn child()->i32{const source=std.cancel.source();const token=std.cancel.token(&source);await std.task.suspend();if std.cancel.requested(token){return 0;}return 42;}portable async fn parent()->i32{return await child();}fn main()->i32{return 42;}".into(),
        "local struct Handle{value:i32}fn work(h:Handle)->i32{return h.value;}fn main()->i32{const h=new Handle{value:42};const environment=closure [move h] work;unsafe{std.thread.require_send(&environment);}return std.closure.call(environment);}".into(),
    ] {
        let output=Workspace::new("zeo-permissions").program_command(&source,false);
        let error=String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && (error.contains("thread-affine") || error.contains("concurrent shared access")),"{error}");
    }
}

#[test]
fn permission_changes_recheck_callers_without_changing_c_layout() {
    let work = Workspace::new("zeo-permissions");
    let source = "struct Value{value:i32} async fn work()->i32{const v=new Value{value:42};await std.task.suspend();return v.value;}fn main()->i32{const future=work();var slot=std.task.storage(work);const running=std.task.start(&mut slot,move future);return std.task.run(move running);}";
    let output = work.program_command(source, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let before = std::fs::read(work.0.join("output.c")).unwrap();
    let changed = source.replacen("struct Value", "local struct Value", 1);
    let output = work.program_command(&changed, false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(before, std::fs::read(work.0.join("output.c")).unwrap());
    let build = |text: &str| {
        support::write(work.0.join("input.zeo"), text).unwrap();
        let output = common::zeo_bin()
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
    let output = work.program_command(&checked, true);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rejected = checked.replacen("struct Value", "local struct Value", 1);
    let output = work.program_command(&rejected, true);
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("thread-affine")
    );
}
