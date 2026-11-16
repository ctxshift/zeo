mod common;
use common::Workspace;

#[test]
fn mutex_lock_unlock_and_destroy() {
    Workspace::new("zeo-sync").run_program(
        r#"
        fn main() -> i32 {
            const m = std.sync.mutex();
            defer std.sync.destroy(move m);
            std.thread.require_send(&m);
            std.thread.require_sync(&m);
            std.sync.lock(&m);
            std.sync.unlock(&m);
            return 42;
        }
    "#,
    );
}

#[test]
fn mutex_enforces_cleanup_obligation_and_noncopy() {
    for source in [
        "fn main() -> i32 { const m = std.sync.mutex(); std.sync.lock(&m); std.sync.unlock(&m); return 0; }",
        "fn main() -> i32 { const m = std.sync.mutex(); const copy = m; std.sync.destroy(move copy); return 0; }",
        "static M: Mutex = std.sync.mutex(); fn main() -> i32 { return 0; }",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn mutex_coordinates_shared_worker_access() {
    Workspace::new("zeo-sync").run_program(
        r#"
        struct Shared {
            lock: Mutex,
            count: AtomicI32,
        }
        portable async fn worker(shared: &Shared) -> i32 {
            var i: i32 = 0;
            while i < 50 {
                std.sync.lock(&(*shared).lock);
                const cur = std.atomic.load(&(*shared).count, Ordering.Relaxed);
                std.atomic.store(&(*shared).count, cur + 1, Ordering.Relaxed);
                std.sync.unlock(&(*shared).lock);
                i = i + 1;
            }
            return 1;
        }
        fn main() -> i32 {
            const shared = new Shared {
                lock: std.sync.mutex(),
                count: std.atomic.i32(0),
            };
            var w = std.cpu.storage(worker);
            const task = worker(&shared);
            match std.cpu.start(&mut w, move task) {
                Result.Ok(running) => {
                    var i: i32 = 0;
                    while i < 50 {
                        std.sync.lock(&shared.lock);
                        const cur = std.atomic.load(&shared.count, Ordering.Relaxed);
                        std.atomic.store(&shared.count, cur + 1, Ordering.Relaxed);
                        std.sync.unlock(&shared.lock);
                        i = i + 1;
                    }
                    const done = std.cpu.run(move running);
                    std.cpu.shutdown(&mut w);
                    const total = std.atomic.load(&shared.count);
                    std.sync.destroy(move shared.lock);
                    if done != 1 || total != 100 { return 2; }
                    return 42;
                }
                Result.Err(future) => {
                    std.task.discard(move future);
                    std.sync.destroy(move shared.lock);
                    return 1;
                }
            }
        }
    "#,
    );
}

#[test]
fn mutex_compiles_for_single_threaded_no_atomics_target() {
    let work = Workspace::new("zeo-sync");
    let input = work.0.join("input.zeo");
    common::write_source(
        &input,
        r#"
        fn main() -> i32 {
            const m = std.sync.mutex();
            defer std.sync.destroy(move m);
            std.sync.lock(&m);
            std.sync.unlock(&m);
            return 42;
        }
    "#,
    )
    .unwrap();
    let out = work.0.join("out.c");
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(&out).unwrap();
    assert!(c.contains("ZEO_SINGLE_THREADED"));
}

#[test]
fn rwlock_read_write_and_destroy() {
    Workspace::new("zeo-sync").run_program(
        r#"
        fn main() -> i32 {
            const rw = std.sync.rwlock();
            defer std.sync.destroy_rwlock(move rw);
            std.thread.require_send(&rw);
            std.thread.require_sync(&rw);
            std.sync.read_lock(&rw);
            std.sync.read_unlock(&rw);
            std.sync.write_lock(&rw);
            std.sync.write_unlock(&rw);

            const rw2 = std.sync.rwlock();
            std.sync.destroy(move rw2);
            return 42;
        }
    "#,
    );
}

#[test]
fn rwlock_enforces_cleanup_obligation_and_noncopy() {
    for source in [
        "fn main() -> i32 { const rw = std.sync.rwlock(); std.sync.read_lock(&rw); std.sync.read_unlock(&rw); return 0; }",
        "fn main() -> i32 { const rw = std.sync.rwlock(); const copy = rw; std.sync.destroy_rwlock(move copy); return 0; }",
        "static RW: RwLock = std.sync.rwlock(); fn main() -> i32 { return 0; }",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn condvar_enforces_cleanup_obligation_and_noncopy() {
    for source in [
        "fn main() -> i32 { const cv = std.sync.condvar(); std.sync.cond_signal(&cv); return 0; }",
        "fn main() -> i32 { const cv = std.sync.condvar(); const copy = cv; std.sync.destroy_condvar(move copy); return 0; }",
        "static CV: Condvar = std.sync.condvar(); fn main() -> i32 { return 0; }",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn thread_enforces_cleanup_obligation_noncopy_and_notsync() {
    for source in [
        r#"
        export C fn entry(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            unsafe {
                const t = std.sync.spawn_thread(std.ffi.callback(entry), std.thread.send_raw(std.mem.raw_from_addr(0)));
            }
            return 0;
        }
        "#,
        r#"
        export C fn entry(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            unsafe {
                const t = std.sync.spawn_thread(std.ffi.callback(entry), std.thread.send_raw(std.mem.raw_from_addr(0)));
                const copy = t;
                return std.sync.join_thread(move copy);
            }
        }
        "#,
        r#"
        export C fn entry(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            unsafe {
                const t = std.sync.spawn_thread(std.ffi.callback(entry), std.thread.send_raw(std.mem.raw_from_addr(0)));
                defer std.sync.join_thread(move t);
                std.thread.require_sync(&t);
            }
            return 0;
        }
        "#,
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn thread_spawn_and_join_with_send_raw_ptr() {
    Workspace::new("zeo-sync").run_program(
        r#"
        export C fn worker(arg: RawPointer) -> i32 {
            unsafe {
                const cur = std.mem.raw_read_u32(arg, 0);
                std.mem.raw_write_u32(arg, 0, cur + 10);
            }
            return 42;
        }
        fn main() -> i32 {
            var storage: [u8; 32] = [0; 32];
            var allocator = std.mem.fixed(&mut storage);
            var buffer = std.mem.allocate_or_panic(&mut allocator, 16, 0);
            const base = std.mem.raw(&mut buffer);
            var aligned_addr: usize = 0;
            unsafe {
                const addr = std.mem.raw_addr(base);
                const rem = addr % 4;
                aligned_addr = addr;
                if rem != 0 { aligned_addr = addr + (4 - rem); }
                const ptr = std.mem.raw_from_addr(aligned_addr);
                std.mem.raw_write_u32(ptr, 0, 32);
                const send_ptr = std.thread.send_raw(ptr);
                const t = std.sync.spawn_thread(std.ffi.callback(worker), send_ptr);
                std.thread.require_send(&t);
                const res = std.sync.join_thread(move t);
                const updated = std.mem.raw_read_u32(ptr, 0);
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                if res != 42 || updated != 42 { return 1; }
            }
            return 42;
        }
        "#,
    );
}

#[test]
fn condvar_and_rwlock_coordinate_workers() {
    Workspace::new("zeo-sync").run_program(
        r#"
        struct Shared {
            mu: Mutex,
            cv: Condvar,
            rw: RwLock,
            ready: AtomicI32,
            value: AtomicI32,
        }
        portable async fn worker(shared: &Shared) -> i32 {
            std.sync.write_lock(&(*shared).rw);
            std.atomic.store(&(*shared).value, 21, Ordering.Release);
            std.sync.write_unlock(&(*shared).rw);

            std.sync.lock(&(*shared).mu);
            std.atomic.store(&(*shared).ready, 1, Ordering.Release);
            std.sync.cond_signal(&(*shared).cv);
            std.sync.unlock(&(*shared).mu);
            return 1;
        }
        fn main() -> i32 {
            const shared = new Shared {
                mu: std.sync.mutex(),
                cv: std.sync.condvar(),
                rw: std.sync.rwlock(),
                ready: std.atomic.i32(0),
                value: std.atomic.i32(0),
            };
            std.thread.require_send(&shared.cv);
            std.thread.require_sync(&shared.cv);
            var w = std.cpu.storage(worker);
            const task = worker(&shared);
            match std.cpu.start(&mut w, move task) {
                Result.Ok(running) => {
                    std.sync.lock(&shared.mu);
                    while std.atomic.load(&shared.ready, Ordering.Acquire) == 0 {
                        std.sync.cond_wait(&shared.cv, &shared.mu);
                    }
                    std.sync.unlock(&shared.mu);

                    std.sync.read_lock(&shared.rw);
                    const v = std.atomic.load(&shared.value, Ordering.Acquire);
                    std.sync.read_unlock(&shared.rw);

                    const done = std.cpu.run(move running);
                    std.cpu.shutdown(&mut w);
                    std.sync.cond_broadcast(&shared.cv);
                    std.sync.destroy_condvar(move shared.cv);
                    std.sync.destroy_rwlock(move shared.rw);
                    std.sync.destroy(move shared.mu);
                    if done != 1 || v != 21 { return 2; }
                    return 42;
                }
                Result.Err(future) => {
                    std.task.discard(move future);
                    std.sync.destroy_condvar(move shared.cv);
                    std.sync.destroy_rwlock(move shared.rw);
                    std.sync.destroy(move shared.mu);
                    return 1;
                }
            }
        }
        "#,
    );
}

#[test]
fn sync_extensions_compile_for_single_threaded_no_atomics_target() {
    let work = Workspace::new("zeo-sync");
    let input = work.0.join("input.zeo");
    common::write_source(
        &input,
        r#"
        export C fn worker(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            const rw = std.sync.rwlock();
            defer std.sync.destroy_rwlock(move rw);
            std.sync.read_lock(&rw);
            std.sync.read_unlock(&rw);
            std.sync.write_lock(&rw);
            std.sync.write_unlock(&rw);

            const cv = std.sync.condvar();
            defer std.sync.destroy_condvar(move cv);
            std.sync.cond_signal(&cv);
            std.sync.cond_broadcast(&cv);
            if false {
                unsafe {
                    const t = std.sync.spawn_thread(std.ffi.callback(worker), std.thread.send_raw(std.mem.raw_from_addr(0)));
                    const r = std.sync.join_thread(move t);
                    if r != 0 { return 1; }
                }
            }
            return 42;
        }
    "#,
    )
    .unwrap();
    let out = work.0.join("out.c");
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(&out).unwrap();
    assert!(c.contains("ZEO_SINGLE_THREADED"));
}
