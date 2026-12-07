use crate::common;
use common::Workspace;
#[test]
fn accesses_shared_atomics_and_local_cells() {
    Workspace::new("zeo-interior").run_program(include_str!("../../examples/atomics.zeo"));
    Workspace::new("zeo-interior").run_program(
        r"
        struct State{counter:AtomicI32}
        fn inspect(value:&AtomicI32)->i32{return intrinsic.atomic.load(value);}
        fn main()->i32{
            const counter=intrinsic.atomic.i32(2147483647);
            const old=intrinsic.atomic.wrapping_fetch_add(&counter,1);
            if old!=2147483647 || intrinsic.atomic.load(&counter)!=-2147483648{return 1;}
            intrinsic.atomic.store(&counter,42);
            const state=State{counter:move counter};
            intrinsic.thread.require_send(&state);intrinsic.thread.require_sync(&state);
            return inspect(&state.counter);
        }
    ",
    );
}

#[test]
fn rejects_cell_sharing_state_copies_and_aliasing_even_in_unsafe() {
    for source in [
        "fn main()->i32{const local=intrinsic.cell.i32(42);intrinsic.thread.require_sync(&local);return intrinsic.cell.get(&local);}",
        "fn main()->i32{const local=intrinsic.cell.i32(42);const shared=&local;intrinsic.thread.require_send(&shared);return intrinsic.cell.get(shared);}",
        "fn main()->i32{const value=intrinsic.atomic.i32(42);const copy=value;return intrinsic.atomic.load(&copy);}",
        "struct S{value:AtomicI32}fn main()->i32{const value=S{value:intrinsic.atomic.i32(42)};const copy=value;return 42;}",
        "fn main()->i32{const value=intrinsic.atomic.i32(42);const shared=&value;const moved=move value;return intrinsic.atomic.load(shared);}",
        "fn main()->i32{var value=intrinsic.atomic.i32(42);const exclusive=&mut value;unsafe{intrinsic.atomic.store(&value,1);}return intrinsic.atomic.load(&*exclusive);}",
        "fn main()->i32{const value=intrinsic.cell.i64(42);return 42;}",
        "fn main()->i32{const value=intrinsic.atomic.i32(0);return intrinsic.atomic.load(&value,Ordering.Release);}",
        "fn main()->i32{const value=intrinsic.atomic.i32(0);return intrinsic.atomic.load(&value,Ordering.AcqRel);}",
        "fn main()->i32{const value=intrinsic.atomic.i32(0);intrinsic.atomic.store(&value,1,Ordering.Acquire);return 0;}",
        "fn main()->i32{const value=intrinsic.atomic.i32(0);intrinsic.atomic.store(&value,1,Ordering.AcqRel);return 0;}",
        "fn main()->i32{const value=intrinsic.atomic.i32(0);_=intrinsic.atomic.compare_exchange(&value,0,1,Ordering.SeqCst,Ordering.Release);return 0;}",
        "fn main()->i32{const value=intrinsic.atomic.i32(0);_=intrinsic.atomic.compare_exchange(&value,0,1,Ordering.SeqCst,Ordering.AcqRel);return 0;}",
    ] {
        let output = Workspace::new("zeo-interior").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn rejects_missing_target_capabilities_without_lock_fallback() {
    let work = Workspace::new("zeo-interior");
    let input = work.0.join("input.zeo");
    common::write_source(&input, include_str!("../../examples/atomics.zeo")).unwrap();
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(work.0.join("out.c"))
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("lock-free 32-bit")
    );
    common::write_source(
        &input,
        "fn main()->i32{const value=intrinsic.cell.i32(42);return intrinsic.cell.get(&value);}",
    )
    .unwrap();
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(work.0.join("out.c"))
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(work.0.join("out.c")).unwrap();
    assert!(!c.contains("Interlocked") && !c.contains("__atomic"));
}

#[test]
fn atomic_borrows_remain_portable_across_suspension() {
    Workspace::new("zeo-interior").run_program(
        r"
        portable async fn work(counter:&AtomicI32)->i32{
            await intrinsic.task.suspend();
            intrinsic.atomic.wrapping_fetch_add(counter,2);
            return intrinsic.atomic.load(counter);
        }
        fn main()->i32{
            const counter=intrinsic.atomic.i32(40);const future=work(&counter);
            intrinsic.thread.require_send(&future);
            var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);
            return intrinsic.task.run(move running);
        }
    ",
    );
}

#[test]
fn atomic_widths_cas_and_orderings() {
    Workspace::new("zeo-interior").run_program(
        r"
        struct Counters {
            u: AtomicUsize,
            s64: AtomicI64,
            u64v: AtomicU64,
        }
        fn main() -> i32 {
            const c = Counters {
                u: intrinsic.atomic.usize(10),
                s64: intrinsic.atomic.i64(-5),
                u64v: intrinsic.atomic.u64(100),
            };
            intrinsic.thread.require_send(&c);
            intrinsic.thread.require_sync(&c);

            const flag = intrinsic.atomic.bool(false);
            const u32v = intrinsic.atomic.u32(4294967294);
            intrinsic.thread.require_send(&flag);
            intrinsic.thread.require_sync(&flag);
            intrinsic.thread.require_send(&u32v);
            intrinsic.thread.require_sync(&u32v);
            if intrinsic.atomic.load(&flag, Ordering.Acquire) { return 10; }
            intrinsic.atomic.store(&flag, true, Ordering.Release);
            match intrinsic.atomic.compare_exchange(&flag, true, false, Ordering.AcqRel, Ordering.Acquire) {
                Result.Ok(prev) => { if !prev { return 11; } }
                Result.Err(_) => { return 12; }
            }
            match intrinsic.atomic.compare_exchange_weak(&flag, true, true) {
                Result.Ok(_) => { return 13; }
                Result.Err(actual) => { if actual { return 14; } }
            }
            if intrinsic.atomic.wrapping_fetch_add(&u32v, 5, Ordering.AcqRel) != 4294967294 { return 15; }
            if intrinsic.atomic.load(&u32v, Ordering.Acquire) != 3 { return 16; }
            match intrinsic.atomic.compare_exchange(&u32v, 3, 9, Ordering.SeqCst, Ordering.Relaxed) {
                Result.Ok(prev) => { if prev != 3 { return 17; } }
                Result.Err(_) => { return 18; }
            }

            const old_u = intrinsic.atomic.wrapping_fetch_add(&c.u, 5, Ordering.AcqRel);
            if old_u != 10 || intrinsic.atomic.load(&c.u, Ordering.Acquire) != 15 { return 1; }
            intrinsic.atomic.store(&c.u, 20, Ordering.Release);
            if intrinsic.atomic.load(&c.u, Ordering.Relaxed) != 20 { return 2; }

            match intrinsic.atomic.compare_exchange(&c.s64, -5, 12, Ordering.AcqRel, Ordering.Acquire) {
                Result.Ok(prev) => { if prev != -5 { return 3; } }
                Result.Err(_) => { return 4; }
            }
            match intrinsic.atomic.compare_exchange(&c.s64, -5, 99) {
                Result.Ok(_) => { return 5; }
                Result.Err(actual) => { if actual != 12 { return 6; } }
            }

            var attempts: i32 = 0;
            while attempts < 16 {
                match intrinsic.atomic.compare_exchange_weak(&c.u64v, 100, 142, Ordering.SeqCst, Ordering.Relaxed) {
                    Result.Ok(prev) => { if prev != 100 { return 7; } break; }
                    Result.Err(actual) => { if actual != 100 { return 8; } attempts = attempts + 1; }
                }
            }
            if intrinsic.atomic.load(&c.u64v) != 142 { return 9; }
            return 42;
        }
    ",
    );
}

#[test]
fn single_threaded_elides_atomics_to_plain_c_and_runs() {
    let work = Workspace::new("zeo-interior-single-threaded");
    let input = work.0.join("input.zeo");
    let source = r"
        struct Counters {
            flag: AtomicBool,
            i32v: AtomicI32,
            u32v: AtomicU32,
            u: AtomicUsize,
            s64: AtomicI64,
            u64v: AtomicU64,
        }
        fn main() -> i32 {
            const c = Counters {
                flag: intrinsic.atomic.bool(true),
                i32v: intrinsic.atomic.i32(10),
                u32v: intrinsic.atomic.u32(4294967295),
                u: intrinsic.atomic.usize(10),
                s64: intrinsic.atomic.i64(-5),
                u64v: intrinsic.atomic.u64(100),
            };
            if !intrinsic.atomic.load(&c.flag, Ordering.Acquire) { return 20; }
            match intrinsic.atomic.compare_exchange(&c.flag, true, false) {
                Result.Ok(prev) => { if !prev { return 21; } }
                Result.Err(_) => { return 22; }
            }
            if intrinsic.atomic.load(&c.flag) { return 23; }
            if intrinsic.atomic.wrapping_fetch_add(&c.u32v, 2, Ordering.SeqCst) != 4294967295 { return 24; }
            if intrinsic.atomic.load(&c.u32v, Ordering.Relaxed) != 1 { return 25; }

            if intrinsic.atomic.wrapping_fetch_add(&c.i32v, 5, Ordering.SeqCst) != 10 { return 1; }
            intrinsic.atomic.store(&c.i32v, 20, Ordering.Release);
            if intrinsic.atomic.load(&c.i32v, Ordering.Acquire) != 20 { return 2; }

            if intrinsic.atomic.wrapping_fetch_add(&c.u, 5, Ordering.AcqRel) != 10 { return 3; }
            if intrinsic.atomic.load(&c.u, Ordering.Relaxed) != 15 { return 4; }
            intrinsic.atomic.store(&c.u, 25, Ordering.SeqCst);

            match intrinsic.atomic.compare_exchange(&c.s64, -5, 12, Ordering.AcqRel, Ordering.Acquire) {
                Result.Ok(prev) => { if prev != -5 { return 5; } }
                Result.Err(_) => { return 6; }
            }
            match intrinsic.atomic.compare_exchange(&c.s64, -5, 99) {
                Result.Ok(_) => { return 7; }
                Result.Err(actual) => { if actual != 12 { return 8; } }
            }

            match intrinsic.atomic.compare_exchange_weak(&c.u64v, 100, 142, Ordering.SeqCst, Ordering.Relaxed) {
                Result.Ok(prev) => { if prev != 100 { return 9; } }
                Result.Err(_) => { return 10; }
            }
            if intrinsic.atomic.load(&c.u64v) != 142 { return 11; }
            return 42;
        }
    ";
    common::write_source(&input, source).unwrap();

    let out_c = work.0.join("out.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(&out_c)
        .args(["--target-atomics", "none", "--single-threaded"])
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let c = std::fs::read_to_string(&out_c).unwrap();
    assert!(c.contains("#define ZEO_SINGLE_THREADED 1"), "{c}");
    assert!(
        !c.contains("_Interlocked") && !c.contains("__atomic") && !c.contains("_ReadWriteBarrier"),
        "{c}"
    );

    let exe = work.0.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = common::zeo_bin()
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&exe)
        .arg("--single-threaded")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(run.status.code(), Some(42));

    let conflict = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(&out_c)
        .args(["--single-threaded", "--target-atomics", "32"])
        .output()
        .unwrap();
    assert!(!conflict.status.success());

    let pkg_dir = work.0.join("pkg");
    std::fs::create_dir_all(pkg_dir.join("src/main")).unwrap();
    std::fs::write(
        pkg_dir.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'st'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'main'\nsingle-threaded = true\n",
    )
    .unwrap();
    std::fs::write(
        pkg_dir.join("src/main/main.zeo"),
        format!("use intrinsic;\n{source}"),
    )
    .unwrap();
    let check = common::zeo_bin()
        .current_dir(&pkg_dir)
        .args(["check", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}

#[test]
fn atomic_bool_and_u32_statics_and_rejections() {
    Workspace::new("zeo-interior-bool-u32").run_program(
        r"
        static FLAG: AtomicBool = intrinsic.atomic.bool(true);
        static COUNTER: AtomicU32 = intrinsic.atomic.u32(4294967295);
        fn main() -> i32 {
            if !intrinsic.atomic.load(&FLAG) { return 1; }
            match intrinsic.atomic.compare_exchange(&FLAG, true, false, Ordering.AcqRel, Ordering.Acquire) {
                Result.Ok(prev) => { if !prev { return 2; } }
                Result.Err(_) => { return 3; }
            }
            if intrinsic.atomic.load(&FLAG) { return 4; }
            if intrinsic.atomic.wrapping_fetch_add(&COUNTER, 3) != 4294967295 { return 5; }
            if intrinsic.atomic.load(&COUNTER) != 2 { return 6; }
            intrinsic.atomic.store(&COUNTER, 42, Ordering.Release);
            if intrinsic.atomic.load(&COUNTER, Ordering.Acquire) != 42 { return 7; }
            return 42;
        }
    ",
    );

    for source in [
        "fn main() -> i32 { const b = intrinsic.atomic.bool(false); _ = intrinsic.atomic.wrapping_fetch_add(&b, true); return 0; }",
        "fn main() -> i32 { const b = intrinsic.atomic.bool(false); return intrinsic.atomic.load(&b, Ordering.Release); }",
        "fn main() -> i32 { const u = intrinsic.atomic.u32(0); intrinsic.atomic.store(&u, 1, Ordering.AcqRel); return 0; }",
        "fn main() -> i32 { const b = intrinsic.atomic.bool(false); _ = intrinsic.atomic.compare_exchange(&b, false, true, Ordering.SeqCst, Ordering.Release); return 0; }",
        "fn main() -> i32 { const u = intrinsic.atomic.u32(0); _ = intrinsic.atomic.compare_exchange(&u, 0, 1, Ordering.SeqCst, Ordering.AcqRel); return 0; }",
    ] {
        let output = Workspace::new("zeo-interior-reject").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }

    let work = Workspace::new("zeo-interior-no-atomics");
    let input = work.0.join("input.zeo");
    for source in [
        "static B: AtomicBool = intrinsic.atomic.bool(false); fn main() -> i32 { return 0; }",
        "fn main() -> i32 { const u = intrinsic.atomic.u32(1); return intrinsic.num.saturating(i32, intrinsic.atomic.load(&u)); }",
    ] {
        common::write_source(&input, source).unwrap();
        let output = common::zeo_bin()
            .arg("emit-c")
            .arg(&input)
            .arg("-o")
            .arg(work.0.join("out.c"))
            .args(["--target-atomics", "none"])
            .output()
            .unwrap();
        assert!(
            !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains("lock-free 32-bit"),
            "unexpected result for `{source}`: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn aarch64_spin_pause_avoids_gcc_extension_before_asm() {
    let work = Workspace::new("zeo-interior-spin-pause");
    let input = work.0.join("input.zeo");
    common::write_source(&input, include_str!("../../examples/atomics.zeo")).unwrap();
    let out_c = work.0.join("out.c");
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(&out_c)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(&out_c).unwrap();
    assert!(c.contains("zeo_spin_pause"), "{c}");
    assert!(
        c.contains("__asm__ __volatile__(\"yield\" ::: \"memory\");"),
        "{c}"
    );
    assert!(!c.contains("__extension__ __asm__"), "{c}");
}
