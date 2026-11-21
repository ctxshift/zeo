use crate::common;
use common::Workspace;
#[test]
fn derives_permissions_for_records_closures_and_async_tasks() {
    Workspace::new("zeo-permissions").run_program(include_str!("../../examples/transfer.zeo"));
    Workspace::new("zeo-permissions").run_program(r"
        struct Job{value:i32}
        fn add(job:Job,value:i32)->i32{return job.value+value;}
        fn main()->i32{const job=Job{value:40};const environment=closure [move job] add;intrinsic.thread.require_send(&environment);intrinsic.thread.require_sync(&environment);return intrinsic.closure.call(environment,2);}
    ");
}

#[test]
fn accepts_local_uses_and_rejects_nested_affine_transfers_and_promises() {
    let local = "local struct Handle{value:i32} async fn work(handle:Handle)->i32{await intrinsic.task.suspend();return handle.value;}fn main()->i32{const future=work(Handle{value:42});var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running);}";
    Workspace::new("zeo-permissions").run_program(local);
    for source in [
        local.replace("var slot=", "intrinsic.thread.require_send(&future);var slot="),
        local.replace("async fn work", "portable async fn work"),
        "local struct Handle{value:i32}struct Wrapper{handle:Handle}fn main()->i32{const wrapper=Wrapper{handle:Handle{value:42}};intrinsic.thread.require_send(&wrapper);return 42;}".into(),
        "fn main()->i32{const source=intrinsic.cancel.source();intrinsic.thread.require_sync(&source);return 42;}".into(),
        "async fn child()->i32{const source=intrinsic.cancel.source();const token=intrinsic.cancel.token(&source);await intrinsic.task.suspend();if intrinsic.cancel.requested(token){return 0;}return 42;}portable async fn parent()->i32{return await child();}fn main()->i32{return 42;}".into(),
        "local struct Handle{value:i32}fn work(h:Handle)->i32{return h.value;}fn main()->i32{const h=Handle{value:42};const environment=closure [move h] work;unsafe{intrinsic.thread.require_send(&environment);}return intrinsic.closure.call(environment);}".into(),
    ] {
        let output=Workspace::new("zeo-permissions").program_command(&source,false);
        let error=String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && (error.contains("thread-affine") || error.contains("concurrent shared access")),"{error}");
    }
}

#[test]
fn permission_changes_recheck_callers_without_changing_c_layout() {
    let work = Workspace::new("zeo-permissions");
    let source = "struct Value{value:i32} async fn work()->i32{const v=Value{value:42};await intrinsic.task.suspend();return v.value;}fn main()->i32{const future=work();var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running);}";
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
        common::write_source(work.0.join("input.zeo"), text).unwrap();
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
    let checked = source.replace(
        "var slot=",
        "intrinsic.thread.require_send(&future);var slot=",
    );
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

#[test]
fn send_raw_ptr_provides_audited_send_sync_escape_hatch() {
    for rejected in [
        "fn main() -> i32 { var s: [u8; 8] = [0; 8]; var a = intrinsic.mem.fixed(&mut s); var b = intrinsic.mem.allocate_or_panic(&mut a, 8, 0); const p = intrinsic.mem.raw(&mut b); intrinsic.thread.require_send(&p); intrinsic.mem.release(move b); intrinsic.mem.end(move a); return 0; }",
        "fn main() -> i32 { var s: [u8; 8] = [0; 8]; var a = intrinsic.mem.fixed(&mut s); var b = intrinsic.mem.allocate_or_panic(&mut a, 8, 0); const p = intrinsic.mem.raw(&mut b); intrinsic.thread.require_sync(&p); intrinsic.mem.release(move b); intrinsic.mem.end(move a); return 0; }",
        "fn main() -> i32 { var s: [u8; 8] = [0; 8]; var a = intrinsic.mem.fixed(&mut s); var b = intrinsic.mem.allocate_or_panic(&mut a, 8, 0); const p = intrinsic.mem.raw(&mut b); const sp = intrinsic.thread.send_raw(p); intrinsic.mem.release(move b); intrinsic.mem.end(move a); return 0; }",
    ] {
        let output = Workspace::new("zeo-permissions").program_command(rejected, false);
        assert!(!output.status.success(), "expected failure for: {rejected}");
    }

    Workspace::new("zeo-permissions").run_program(
        r"
        struct SharedSlot { ptr: SendRawPtr }
        fn update_slot(ptr: SendRawPtr) -> u32 {
            const raw = intrinsic.thread.raw_ptr(ptr);
            unsafe {
                const prev = intrinsic.mem.raw_read_u32(raw, 0);
                intrinsic.mem.raw_write_u32(raw, 0, prev + 2);
                return intrinsic.mem.raw_read_u32(raw, 0);
            }
        }
        async fn worker(slot: SharedSlot) -> u32 {
            return update_slot(slot.ptr);
        }
        fn main() -> i32 {
            var storage: [u8; 16] = [0; 16];
            var allocator = intrinsic.mem.fixed(&mut storage);
            var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 16, 0);
            const raw = intrinsic.mem.raw(&mut buffer);
            unsafe {
                intrinsic.mem.raw_write_u32(raw, 0, 40);
                const sp = intrinsic.thread.send_raw(raw);
                intrinsic.thread.require_send(&sp);
                intrinsic.thread.require_sync(&sp);
                const slot = SharedSlot { ptr: sp };
                intrinsic.thread.require_send(&slot);
                intrinsic.thread.require_sync(&slot);
                var executor = intrinsic.cpu.storage(worker);
                match intrinsic.cpu.start(&mut executor, worker(slot)) {
                    Result.Ok(running) => {
                        const got = intrinsic.cpu.run(move running);
                        intrinsic.cpu.shutdown(&mut executor);
                        if got != 42 {
                            intrinsic.mem.release(move buffer);
                            intrinsic.mem.end(move allocator);
                            return 1;
                        }
                    }
                    Result.Err(future) => {
                        intrinsic.task.discard(move future);
                        intrinsic.cpu.shutdown(&mut executor);
                        intrinsic.mem.release(move buffer);
                        intrinsic.mem.end(move allocator);
                        return 2;
                    }
                }
            }
            intrinsic.mem.release(move buffer);
            intrinsic.mem.end(move allocator);
            return 42;
        }
        ",
    );
}
