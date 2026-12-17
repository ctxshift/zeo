use crate::common;
use common::Workspace;

#[test]
fn mutex_lock_unlock_and_destroy() {
    Workspace::new("zeo-sync").run_program(
        r"
        fn main() -> i32 {
            const m = intrinsic.sync.mutex();
            defer intrinsic.sync.destroy(move m);
            intrinsic.thread.require_send(&m);
            intrinsic.thread.require_sync(&m);
            intrinsic.sync.lock(&m);
            intrinsic.sync.unlock(&m);
            return 42;
        }
    ",
    );
}

#[test]
fn mutex_enforces_cleanup_obligation_and_noncopy() {
    for source in [
        "fn main() -> i32 { const m = intrinsic.sync.mutex(); intrinsic.sync.lock(&m); intrinsic.sync.unlock(&m); return 0; }",
        "fn main() -> i32 { const m = intrinsic.sync.mutex(); const copy = m; intrinsic.sync.destroy(move copy); return 0; }",
        "static M: Mutex = intrinsic.sync.mutex(); fn main() -> i32 { return 0; }",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn mutex_coordinates_shared_worker_access() {
    Workspace::new("zeo-sync").run_program(
        r"
        struct Shared {
            lock: Mutex,
            count: AtomicI32,
        }
        portable async fn worker(shared: &Shared) -> i32 {
            var i: i32 = 0;
            while i < 50 {
                intrinsic.sync.lock(&(*shared).lock);
                const cur = intrinsic.atomic.load(&(*shared).count, Ordering.Relaxed);
                intrinsic.atomic.store(&(*shared).count, cur + 1, Ordering.Relaxed);
                intrinsic.sync.unlock(&(*shared).lock);
                i = i + 1;
            }
            return 1;
        }
        fn main() -> i32 {
            const shared = Shared {
                lock: intrinsic.sync.mutex(),
                count: intrinsic.atomic.i32(0),
            };
            var w = intrinsic.cpu.storage(worker);
            const task = worker(&shared);
            match intrinsic.cpu.start(&mut w, move task) {
                Result.Ok(running) => {
                    var i: i32 = 0;
                    while i < 50 {
                        intrinsic.sync.lock(&shared.lock);
                        const cur = intrinsic.atomic.load(&shared.count, Ordering.Relaxed);
                        intrinsic.atomic.store(&shared.count, cur + 1, Ordering.Relaxed);
                        intrinsic.sync.unlock(&shared.lock);
                        i = i + 1;
                    }
                    const done = intrinsic.cpu.run(move running);
                    intrinsic.cpu.shutdown(&mut w);
                    const total = intrinsic.atomic.load(&shared.count);
                    intrinsic.sync.destroy(move shared.lock);
                    if done != 1 || total != 100 { return 2; }
                    return 42;
                }
                Result.Err(future) => {
                    intrinsic.task.discard(move future);
                    intrinsic.sync.destroy(move shared.lock);
                    return 1;
                }
            }
        }
    ",
    );
}

#[test]
fn mutex_compiles_for_single_threaded_no_atomics_target() {
    let work = Workspace::new("zeo-sync");
    let input = work.0.join("input.zeo");
    common::write_source(
        &input,
        r"
        fn main() -> i32 {
            const m = intrinsic.sync.mutex();
            defer intrinsic.sync.destroy(move m);
            intrinsic.sync.lock(&m);
            intrinsic.sync.unlock(&m);
            return 42;
        }
    ",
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
        r"
        fn main() -> i32 {
            const rw = intrinsic.sync.rwlock();
            defer intrinsic.sync.destroy_rwlock(move rw);
            intrinsic.thread.require_send(&rw);
            intrinsic.thread.require_sync(&rw);
            intrinsic.sync.read_lock(&rw);
            intrinsic.sync.read_unlock(&rw);
            intrinsic.sync.write_lock(&rw);
            intrinsic.sync.write_unlock(&rw);

            const rw2 = intrinsic.sync.rwlock();
            intrinsic.sync.destroy(move rw2);
            return 42;
        }
    ",
    );
}

#[test]
fn rwlock_enforces_cleanup_obligation_and_noncopy() {
    for source in [
        "fn main() -> i32 { const rw = intrinsic.sync.rwlock(); intrinsic.sync.read_lock(&rw); intrinsic.sync.read_unlock(&rw); return 0; }",
        "fn main() -> i32 { const rw = intrinsic.sync.rwlock(); const copy = rw; intrinsic.sync.destroy_rwlock(move copy); return 0; }",
        "static RW: RwLock = intrinsic.sync.rwlock(); fn main() -> i32 { return 0; }",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn condvar_enforces_cleanup_obligation_and_noncopy() {
    for source in [
        "fn main() -> i32 { const cv = intrinsic.sync.condvar(); intrinsic.sync.cond_signal(&cv); return 0; }",
        "fn main() -> i32 { const cv = intrinsic.sync.condvar(); const copy = cv; intrinsic.sync.destroy_condvar(move copy); return 0; }",
        "static CV: Condvar = intrinsic.sync.condvar(); fn main() -> i32 { return 0; }",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn thread_enforces_cleanup_obligation_noncopy_and_notsync() {
    for source in [
        r"
        export C fn entry(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            unsafe {
                const t = intrinsic.sync.spawn_thread(intrinsic.ffi.callback(entry), intrinsic.thread.send_raw(intrinsic.mem.raw_from_addr(0)));
            }
            return 0;
        }
        ",
        r"
        export C fn entry(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            unsafe {
                const t = intrinsic.sync.spawn_thread(intrinsic.ffi.callback(entry), intrinsic.thread.send_raw(intrinsic.mem.raw_from_addr(0)));
                const copy = t;
                return intrinsic.sync.join_thread(move copy);
            }
        }
        ",
        r"
        export C fn entry(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            unsafe {
                const t = intrinsic.sync.spawn_thread(intrinsic.ffi.callback(entry), intrinsic.thread.send_raw(intrinsic.mem.raw_from_addr(0)));
                defer intrinsic.sync.join_thread(move t);
                intrinsic.thread.require_sync(&t);
            }
            return 0;
        }
        ",
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn thread_spawn_and_join_with_send_raw_ptr() {
    Workspace::new("zeo-sync").run_program(
        r"
        export C fn worker(arg: RawPointer) -> i32 {
            unsafe {
                const cur = intrinsic.mem.raw_read_u32(arg, 0);
                intrinsic.mem.raw_write_u32(arg, 0, cur + 10);
            }
            return 42;
        }
        fn main() -> i32 {
            var storage: [u8; 32] = [0; 32];
            var allocator = intrinsic.mem.fixed(&mut storage);
            var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 16, 0);
            const base = intrinsic.mem.raw(&mut buffer);
            var aligned_addr: usize = 0;
            unsafe {
                const addr = intrinsic.mem.raw_addr(base);
                const rem = addr % 4;
                aligned_addr = addr;
                if rem != 0 { aligned_addr = addr + (4 - rem); }
                const ptr = intrinsic.mem.raw_from_addr(aligned_addr);
                intrinsic.mem.raw_write_u32(ptr, 0, 32);
                const send_ptr = intrinsic.thread.send_raw(ptr);
                const t = intrinsic.sync.spawn_thread(intrinsic.ffi.callback(worker), send_ptr);
                intrinsic.thread.require_send(&t);
                const res = intrinsic.sync.join_thread(move t);
                const updated = intrinsic.mem.raw_read_u32(ptr, 0);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                if res != 42 || updated != 42 { return 1; }
            }
            return 42;
        }
        ",
    );
}

#[test]
fn condvar_and_rwlock_coordinate_workers() {
    Workspace::new("zeo-sync").run_program(
        r"
        struct Shared {
            mu: Mutex,
            cv: Condvar,
            rw: RwLock,
            ready: AtomicI32,
            value: AtomicI32,
        }
        portable async fn worker(shared: &Shared) -> i32 {
            intrinsic.sync.write_lock(&(*shared).rw);
            intrinsic.atomic.store(&(*shared).value, 21, Ordering.Release);
            intrinsic.sync.write_unlock(&(*shared).rw);

            intrinsic.sync.lock(&(*shared).mu);
            intrinsic.atomic.store(&(*shared).ready, 1, Ordering.Release);
            intrinsic.sync.cond_signal(&(*shared).cv);
            intrinsic.sync.unlock(&(*shared).mu);
            return 1;
        }
        fn main() -> i32 {
            const shared = Shared {
                mu: intrinsic.sync.mutex(),
                cv: intrinsic.sync.condvar(),
                rw: intrinsic.sync.rwlock(),
                ready: intrinsic.atomic.i32(0),
                value: intrinsic.atomic.i32(0),
            };
            intrinsic.thread.require_send(&shared.cv);
            intrinsic.thread.require_sync(&shared.cv);
            var w = intrinsic.cpu.storage(worker);
            const task = worker(&shared);
            match intrinsic.cpu.start(&mut w, move task) {
                Result.Ok(running) => {
                    intrinsic.sync.lock(&shared.mu);
                    while intrinsic.atomic.load(&shared.ready, Ordering.Acquire) == 0 {
                        intrinsic.sync.cond_wait(&shared.cv, &shared.mu);
                    }
                    intrinsic.sync.unlock(&shared.mu);

                    intrinsic.sync.read_lock(&shared.rw);
                    const v = intrinsic.atomic.load(&shared.value, Ordering.Acquire);
                    intrinsic.sync.read_unlock(&shared.rw);

                    const done = intrinsic.cpu.run(move running);
                    intrinsic.cpu.shutdown(&mut w);
                    intrinsic.sync.cond_broadcast(&shared.cv);
                    intrinsic.sync.destroy_condvar(move shared.cv);
                    intrinsic.sync.destroy_rwlock(move shared.rw);
                    intrinsic.sync.destroy(move shared.mu);
                    if done != 1 || v != 21 { return 2; }
                    return 42;
                }
                Result.Err(future) => {
                    intrinsic.task.discard(move future);
                    intrinsic.sync.destroy_condvar(move shared.cv);
                    intrinsic.sync.destroy_rwlock(move shared.rw);
                    intrinsic.sync.destroy(move shared.mu);
                    return 1;
                }
            }
        }
        ",
    );
}

#[test]
fn sync_extensions_compile_for_single_threaded_no_atomics_target() {
    let work = Workspace::new("zeo-sync");
    let input = work.0.join("input.zeo");
    common::write_source(
        &input,
        r"
        export C fn worker(arg: RawPointer) -> i32 { return 0; }
        fn main() -> i32 {
            const rw = intrinsic.sync.rwlock();
            defer intrinsic.sync.destroy_rwlock(move rw);
            intrinsic.sync.read_lock(&rw);
            intrinsic.sync.read_unlock(&rw);
            intrinsic.sync.write_lock(&rw);
            intrinsic.sync.write_unlock(&rw);

            const cv = intrinsic.sync.condvar();
            defer intrinsic.sync.destroy_condvar(move cv);
            intrinsic.sync.cond_signal(&cv);
            intrinsic.sync.cond_broadcast(&cv);
            if false {
                unsafe {
                    const t = intrinsic.sync.spawn_thread(intrinsic.ffi.callback(worker), intrinsic.thread.send_raw(intrinsic.mem.raw_from_addr(0)));
                    const r = intrinsic.sync.join_thread(move t);
                    if r != 0 { return 1; }
                }
            }
            return 42;
        }
    ",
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
fn typed_mutex_guards_try_lock_and_into_inner_with_resource_struct() {
    Workspace::new("zeo-sync").run_program(
        r"
        resource struct Ticket { id: i32 }
        fn close_ticket(t: Ticket) -> i32 {
            const id = t.id;
            unsafe { intrinsic.ownership.assume_released(move t); }
            return id;
        }
        fn main() -> i32 {
            const bare = intrinsic.sync.mutex();
            defer intrinsic.sync.destroy(move bare);
            if !intrinsic.sync.try_lock(&bare) { return 1; }
            if intrinsic.sync.try_lock(&bare) { return 2; }
            intrinsic.sync.unlock(&bare);

            const m: Mutex<Ticket> = intrinsic.sync.mutex(Ticket { id: 20 });
            {
                var g: MutexGuard<Ticket> = intrinsic.sync.lock(&m);
                match intrinsic.sync.try_lock(&m) {
                    Option.Some(extra) => {
                        intrinsic.sync.unlock(move extra);
                        intrinsic.sync.unlock(move g);
                        const leftover = intrinsic.sync.into_inner(move m);
                        _ = close_ticket(move leftover);
                        return 3;
                    }
                    Option.None => {}
                }
                const t_ref = intrinsic.sync.guard_get_mut(&mut g);
                (*t_ref).id = (*t_ref).id + 22;
                intrinsic.sync.unlock(move g);
            }
            match intrinsic.sync.try_lock(&m) {
                Option.Some(g2) => {
                    const read_ref = intrinsic.sync.guard_get(&g2);
                    const v = (*read_ref).id;
                    intrinsic.sync.unlock(move g2);
                    if v != 42 {
                        const bad = intrinsic.sync.into_inner(move m);
                        _ = close_ticket(move bad);
                        return 4;
                    }
                }
                Option.None => {
                    const bad = intrinsic.sync.into_inner(move m);
                    _ = close_ticket(move bad);
                    return 5;
                }
            }
            const out = intrinsic.sync.into_inner(move m);
            return close_ticket(move out);
        }
        ",
    );

    for (source, expected) in [
        (
            "resource struct Ticket { id: i32 } fn main() -> i32 { const m = intrinsic.sync.mutex(Ticket { id: 1 }); intrinsic.sync.destroy(move m); return 0; }",
            "into_inner",
        ),
        (
            "fn main() -> i32 { const m = intrinsic.sync.mutex(1); defer intrinsic.sync.destroy(move m); const g = intrinsic.sync.lock(&m); const r = intrinsic.sync.guard_get(&g); intrinsic.sync.unlock(move g); return *r; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const m = intrinsic.sync.mutex(1); const g = intrinsic.sync.lock(&m); intrinsic.sync.destroy(move m); intrinsic.sync.unlock(move g); return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const m = intrinsic.sync.mutex(1); defer intrinsic.sync.destroy(move m); const g = intrinsic.sync.lock(&m); intrinsic.ownership.leak(move g); return 0; }",
            "complete",
        ),
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(expected),
            "expected {expected} for `{source}`, got: {err}"
        );
    }
}

#[test]
fn rwlock_typed_guards_and_send_sync_permissions() {
    Workspace::new("zeo-sync").run_program(
        r"
        fn main() -> i32 {
            const bare = intrinsic.sync.rwlock();
            defer intrinsic.sync.destroy(move bare);
            if !intrinsic.sync.try_read_lock(&bare) { return 1; }
            if !intrinsic.sync.try_read_lock(&bare) { return 2; }
            if intrinsic.sync.try_write_lock(&bare) { return 3; }
            intrinsic.sync.read_unlock(&bare);
            intrinsic.sync.read_unlock(&bare);
            if !intrinsic.sync.try_write_lock(&bare) { return 4; }
            if intrinsic.sync.try_read_lock(&bare) { return 5; }
            if intrinsic.sync.try_write_lock(&bare) { return 8; }
            intrinsic.sync.write_unlock(&bare);

            const rw: RwLock<i32> = intrinsic.sync.rwlock(10);
            var wg: RwWriteGuard<i32> = intrinsic.sync.write_lock(&rw);
            const wp = intrinsic.sync.guard_get_mut(&mut wg);
            *wp = *wp + 32;
            intrinsic.sync.unlock(move wg);

            const rg1: RwReadGuard<i32> = intrinsic.sync.read_lock(&rw);
            const rg2: RwReadGuard<i32> = intrinsic.sync.read_lock(&rw);
            if *intrinsic.sync.guard_get(&rg1) != 42 || *intrinsic.sync.guard_get(&rg2) != 42 {
                intrinsic.sync.unlock(move rg1);
                intrinsic.sync.unlock(move rg2);
                intrinsic.sync.destroy(move rw);
                return 6;
            }
            match intrinsic.sync.try_write_lock(&rw) {
                Option.Some(bad) => {
                    intrinsic.sync.unlock(move bad);
                    intrinsic.sync.unlock(move rg1);
                    intrinsic.sync.unlock(move rg2);
                    intrinsic.sync.destroy(move rw);
                    return 7;
                }
                Option.None => {}
            }
            intrinsic.sync.unlock(move rg1);
            intrinsic.sync.unlock(move rg2);
            return intrinsic.sync.into_inner(move rw);
        }
        ",
    );

    // `Mutex<CellI32>` is Sync because access is mutually exclusive; `RwLock<CellI32>` is not Sync.
    Workspace::new("zeo-sync").run_program(
        r"
        fn main() -> i32 {
            const m = intrinsic.sync.mutex(intrinsic.cell.i32(42));
            defer intrinsic.sync.destroy(move m);
            intrinsic.thread.require_send(&m);
            intrinsic.thread.require_sync(&m);
            const g = intrinsic.sync.lock(&m);
            const v = intrinsic.cell.get(intrinsic.sync.guard_get(&g));
            intrinsic.sync.unlock(move g);
            return v;
        }
        ",
    );

    for (source, expected) in [
        (
            "fn main() -> i32 { const rw = intrinsic.sync.rwlock(intrinsic.cell.i32(1)); intrinsic.thread.require_sync(&rw); intrinsic.sync.destroy(move rw); return 0; }",
            "concurrent shared access",
        ),
        (
            "fn main() -> i32 { const rw = intrinsic.sync.rwlock(1); defer intrinsic.sync.destroy(move rw); var rg = intrinsic.sync.read_lock(&rw); const p = intrinsic.sync.guard_get_mut(&mut rg); *p = 2; intrinsic.sync.unlock(move rg); return 0; }",
            "cannot mutably borrow through RwReadGuard",
        ),
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(expected),
            "expected {expected} for `{source}`, got: {err}"
        );
    }
}

#[test]
fn condvar_guard_wait_and_timed_wait() {
    Workspace::new("zeo-sync").run_program(
        r"
        struct WaitState {
            mu: Mutex<i32>,
            cv: Condvar,
        }
        fn drop_wait_state(a: Arc<WaitState>) -> void {
            match intrinsic.sync.arc_release(move a) {
                Option.Some(inner) => {
                    intrinsic.sync.destroy_condvar(move inner.cv);
                    intrinsic.sync.destroy(move inner.mu);
                }
                Option.None => {}
            }
        }
        fn waker(a: Arc<WaitState>) -> void {
            const s = intrinsic.sync.arc_get(&a);
            var g = intrinsic.sync.lock(&(*s).mu);
            const vp = intrinsic.sync.guard_get_mut(&mut g);
            *vp = 42;
            intrinsic.sync.cond_signal(&(*s).cv);
            intrinsic.sync.unlock(move g);
            drop_wait_state(move a);
        }
        fn main() -> i32 {
            const bare_mu = intrinsic.sync.mutex();
            defer intrinsic.sync.destroy(move bare_mu);
            const bare_cv = intrinsic.sync.condvar();
            defer intrinsic.sync.destroy_condvar(move bare_cv);
            intrinsic.sync.lock(&bare_mu);
            if intrinsic.sync.cond_wait_timeout(&bare_cv, &bare_mu, 5) {
                intrinsic.sync.unlock(&bare_mu);
                return 1;
            }
            intrinsic.sync.unlock(&bare_mu);

            const st = intrinsic.sync.arc(WaitState {
                mu: intrinsic.sync.mutex(0),
                cv: intrinsic.sync.condvar(),
            });
            const s_ref = intrinsic.sync.arc_get(&st);
            var g = intrinsic.sync.lock(&(*s_ref).mu);
            if intrinsic.sync.cond_wait_timeout(&(*s_ref).cv, &mut g, 5) {
                if *intrinsic.sync.guard_get(&g) != 0 {
                    intrinsic.sync.unlock(move g);
                    drop_wait_state(move st);
                    return 2;
                }
            }
            intrinsic.sync.unlock(move g);

            const cloned = intrinsic.sync.arc_clone(&st);
            const th = intrinsic.sync.spawn(closure [move cloned] waker);
            const s2 = intrinsic.sync.arc_get(&st);
            var g2 = intrinsic.sync.lock(&(*s2).mu);
            while *intrinsic.sync.guard_get(&g2) == 0 {
                intrinsic.sync.cond_wait(&(*s2).cv, &mut g2);
            }
            const out = *intrinsic.sync.guard_get(&g2);
            intrinsic.sync.unlock(move g2);
            intrinsic.sync.join(move th);

            match intrinsic.sync.arc_release(move st) {
                Option.Some(inner) => {
                    intrinsic.sync.destroy_condvar(move inner.cv);
                    intrinsic.sync.destroy(move inner.mu);
                }
                Option.None => { return 3; }
            }
            return out;
        }
        ",
    );

    let bad = r"
        fn main() -> i32 {
            const m = intrinsic.sync.mutex(1);
            defer intrinsic.sync.destroy(move m);
            const cv = intrinsic.sync.condvar();
            defer intrinsic.sync.destroy_condvar(move cv);
            var g = intrinsic.sync.lock(&m);
            const val_ref = intrinsic.sync.guard_get(&g);
            intrinsic.sync.cond_wait(&cv, &mut g);
            const out = *val_ref;
            intrinsic.sync.unlock(move g);
            return out;
        }
    ";
    let output = Workspace::new("zeo-sync").program_command(bad, false);
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("borrow"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn arc_shared_ownership_release_and_borrow_checks() {
    Workspace::new("zeo-sync").run_program(
        r"
        resource struct Token { value: i32 }
        fn close_token(t: Token) -> i32 {
            const v = t.value;
            unsafe { intrinsic.ownership.assume_released(move t); }
            return v;
        }
        fn release_token(a: Arc<Token>) -> i32 {
            match intrinsic.sync.arc_release(move a) {
                Option.Some(t) => { return close_token(move t); }
                Option.None => { return 0; }
            }
        }
        fn main() -> i32 {
            var res: Result<Arc<Token>, Token> = intrinsic.sync.try_arc(Token { value: 42 });
            const a1 = match move res {
                Result.Ok(v) => move v,
                Result.Err(left) => { return close_token(move left); }
            };
            if intrinsic.sync.arc_count(&a1) != 1 {
                _ = release_token(move a1);
                return 1;
            }
            const a2 = intrinsic.sync.arc_clone(&a1);
            if intrinsic.sync.arc_count(&a1) != 2 || intrinsic.sync.arc_count(&a2) != 2 {
                _ = release_token(move a2);
                _ = release_token(move a1);
                return 2;
            }
            match intrinsic.sync.arc_release(move a1) {
                Option.Some(early) => {
                    _ = close_token(move early);
                    _ = release_token(move a2);
                    return 3;
                }
                Option.None => {}
            }
            if intrinsic.sync.arc_count(&a2) != 1 {
                _ = release_token(move a2);
                return 4;
            }
            match intrinsic.sync.arc_release(move a2) {
                Option.Some(last) => { return close_token(move last); }
                Option.None => { return 5; }
            }
        }
        ",
    );

    for (source, expected) in [
        (
            "resource struct Token { id: i32 } fn main() -> i32 { const a = intrinsic.sync.arc(Token { id: 1 }); intrinsic.sync.arc_drop(move a); return 0; }",
            "arc_release",
        ),
        (
            "fn main() -> i32 { const a = intrinsic.sync.arc(42); const r = intrinsic.sync.arc_get(&a); intrinsic.sync.arc_drop(move a); return *r; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const a = intrinsic.sync.arc(intrinsic.sync.mutex(42)); const g = intrinsic.sync.lock(intrinsic.sync.arc_get(&a)); intrinsic.sync.arc_drop(move a); intrinsic.sync.unlock(move g); return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const a = intrinsic.sync.arc(intrinsic.cell.i32(42)); intrinsic.thread.require_sync(&a); intrinsic.sync.arc_drop(move a); return 0; }",
            "concurrent shared access",
        ),
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(expected),
            "expected {expected} for `{source}`, got: {err}"
        );
    }
}

#[test]
fn persistent_worker_pool_with_arc_mutex_condvar_and_spawn() {
    Workspace::new("zeo-sync").run_program(
        r"
        resource struct Packet { value: i32 }
        fn unpack(p: Packet) -> i32 {
            const v = p.value;
            unsafe { intrinsic.ownership.assume_released(move p); }
            return v;
        }
        struct Queue {
            remaining: i32,
            completed: i32,
            sum: i32,
            stop: bool,
        }
        struct Pool {
            queue: Mutex<Queue>,
            work_cv: Condvar,
            done_cv: Condvar,
        }
        fn worker_loop(shared: Arc<Pool>) -> i32 {
            var local_handled: i32 = 0;
            const pool = intrinsic.sync.arc_get(&shared);
            while true {
                var g = intrinsic.sync.lock(&(*pool).queue);
                while (*intrinsic.sync.guard_get(&g)).remaining == 0 && !(*intrinsic.sync.guard_get(&g)).stop {
                    intrinsic.sync.cond_wait(&(*pool).work_cv, &mut g);
                }
                const qp = intrinsic.sync.guard_get_mut(&mut g);
                if (*qp).stop && (*qp).remaining == 0 {
                    intrinsic.sync.unlock(move g);
                    break;
                }
                (*qp).remaining -= 1;
                const val = (*qp).remaining + 1;
                (*qp).sum += val;
                (*qp).completed += 1;
                local_handled += 1;
                intrinsic.sync.cond_signal(&(*pool).done_cv);
                intrinsic.sync.unlock(move g);
            }
            match intrinsic.sync.arc_release(move shared) {
                Option.Some(leftover) => {
                    intrinsic.sync.destroy_condvar(move leftover.work_cv);
                    intrinsic.sync.destroy_condvar(move leftover.done_cv);
                    intrinsic.sync.destroy(move leftover.queue);
                }
                Option.None => {}
            }
            return local_handled;
        }
        fn make_packet(v: i32) -> Packet {
            return Packet { value: v };
        }
        fn main() -> i32 {
            const pv: i32 = 10;
            const ph: JoinHandle<Packet> = intrinsic.sync.spawn(closure [move pv] make_packet);
            const pkt_val = unpack(intrinsic.sync.join(move ph));
            if pkt_val != 10 { return 1; }

            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var handles_res: Result<VectorStorage<JoinHandle<i32>>, AllocError> = intrinsic.storage.heap(&heap, 2);
            var handles = match move handles_res {
                Result.Ok(v) => move v,
                Result.Err(_) => { return 2; }
            };
            defer intrinsic.storage.end(move handles);

            const pool = intrinsic.sync.arc(Pool {
                queue: intrinsic.sync.mutex(Queue { remaining: 0, completed: 0, sum: 0, stop: false }),
                work_cv: intrinsic.sync.condvar(),
                done_cv: intrinsic.sync.condvar(),
            });

            var i: i32 = 0;
            while i < 2 {
                const c = intrinsic.sync.arc_clone(&pool);
                const h = intrinsic.sync.spawn(closure [move c] worker_loop);
                match intrinsic.storage.push(&mut handles, move h) {
                    Result.Ok => {}
                    Result.Err(rejected) => {
                        _ = intrinsic.sync.join(move rejected);
                        while true {
                            match intrinsic.storage.pop(&mut handles) {
                                Option.Some(old) => { _ = intrinsic.sync.join(move old); }
                                Option.None => { break; }
                            }
                        }
                        match intrinsic.sync.arc_release(move pool) {
                            Option.Some(leftover) => {
                                intrinsic.sync.destroy_condvar(move leftover.work_cv);
                                intrinsic.sync.destroy_condvar(move leftover.done_cv);
                                intrinsic.sync.destroy(move leftover.queue);
                            }
                            Option.None => {}
                        }
                        return 3;
                    }
                }
                i += 1;
            }

            const p = intrinsic.sync.arc_get(&pool);
            var batch: i32 = 0;
            while batch < 2 {
                var g = intrinsic.sync.lock(&(*p).queue);
                (*intrinsic.sync.guard_get_mut(&mut g)).remaining = 4;
                (*intrinsic.sync.guard_get_mut(&mut g)).completed = 0;
                intrinsic.sync.cond_broadcast(&(*p).work_cv);
                while (*intrinsic.sync.guard_get(&g)).completed < 4 {
                    intrinsic.sync.cond_wait(&(*p).done_cv, &mut g);
                }
                intrinsic.sync.unlock(move g);
                batch += 1;
            }

            {
                var g = intrinsic.sync.lock(&(*p).queue);
                (*intrinsic.sync.guard_get_mut(&mut g)).stop = true;
                intrinsic.sync.cond_broadcast(&(*p).work_cv);
                intrinsic.sync.unlock(move g);
            }

            var joined_jobs: i32 = 0;
            while true {
                match intrinsic.storage.pop(&mut handles) {
                    Option.Some(h) => { joined_jobs += intrinsic.sync.join(move h); }
                    Option.None => { break; }
                }
            }

            var total_sum: i32 = 0;
            match intrinsic.sync.arc_release(move pool) {
                Option.Some(owned_pool) => {
                    intrinsic.sync.destroy_condvar(move owned_pool.work_cv);
                    intrinsic.sync.destroy_condvar(move owned_pool.done_cv);
                    total_sum = intrinsic.sync.into_inner(move owned_pool.queue).sum;
                }
                Option.None => { return 4; }
            }
            if joined_jobs != 8 || total_sum != 20 { return 5; }
            return 42;
        }
        ",
    );
}

#[test]
fn scoped_threads_borrow_stack_and_enforce_join_before_destroy() {
    Workspace::new("zeo-sync").run_program(
        r"
        fn add_under_lock(mu: &Mutex<i32>, count: &AtomicI32) -> i32 {
            var g = intrinsic.sync.lock(mu);
            const vp = intrinsic.sync.guard_get_mut(&mut g);
            *vp = *vp + 21;
            intrinsic.sync.unlock(move g);
            _ = intrinsic.atomic.wrapping_fetch_add(count, 1, Ordering.SeqCst);
            return 21;
        }
        fn noop() -> void {}
        fn main() -> i32 {
            const mu = intrinsic.sync.mutex(0);
            defer intrinsic.sync.destroy(move mu);
            const count = intrinsic.atomic.i32(0);

            const n: ScopedThread<void> = intrinsic.sync.spawn_scoped(closure [] noop);
            intrinsic.sync.join(move n);

            const t1: ScopedThread<i32> = intrinsic.sync.spawn_scoped(closure [&mu, &count] add_under_lock);
            const t2: ScopedThread<i32> = intrinsic.sync.spawn_scoped(closure [&mu, &count] add_under_lock);
            const a = intrinsic.sync.join(move t1);
            const b = intrinsic.sync.join(move t2);
            if a + b != 42 || intrinsic.atomic.load(&count, Ordering.Acquire) != 2 { return 1; }
            const g = intrinsic.sync.lock(&mu);
            const final_val = *intrinsic.sync.guard_get(&g);
            intrinsic.sync.unlock(move g);
            return final_val;
        }
        ",
    );

    for (source, expected) in [
        (
            "fn work(x: &i32) -> i32 { return *x; } fn main() -> i32 { const x = 1; const h = intrinsic.sync.spawn(closure [&x] work); return intrinsic.sync.join(move h); }",
            "spawn_scoped",
        ),
        (
            "fn work(c: &CellI32) -> i32 { return intrinsic.cell.get(c); } fn main() -> i32 { const c = intrinsic.cell.i32(1); const h = intrinsic.sync.spawn_scoped(closure [&c] work); return intrinsic.sync.join(move h); }",
            "thread-affine",
        ),
        (
            "local struct Local { v: i32 } fn work(l: Local) -> i32 { return l.v; } fn main() -> i32 { const l = Local { v: 1 }; const h = intrinsic.sync.spawn(closure [move l] work); return intrinsic.sync.join(move h); }",
            "thread-affine",
        ),
        (
            "fn work(x: &i32) -> i32 { return *x; } fn main() -> i32 { const x = 42; const t = intrinsic.sync.spawn_scoped(closure [&x] work); intrinsic.ownership.leak(move t); return 0; }",
            "complete",
        ),
        (
            "fn work(x: &mut i32) -> void { *x = 1; } fn main() -> i32 { var x = 0; const t = intrinsic.sync.spawn_scoped(closure [&mut x] work); x = 2; intrinsic.sync.join(move t); return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap); var v: VectorStorage<ScopedThread<i32>> = match intrinsic.storage.heap(&heap, 1) { Result.Ok(x) => move x, Result.Err(_) => { return 1; } }; intrinsic.storage.end(move v); return 0; }",
            "owner slots require",
        ),
    ] {
        let output = Workspace::new("zeo-sync").program_command(source, false);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(expected),
            "expected {expected} for `{source}`, got: {err}"
        );
    }
}

#[test]
fn static_spinlock_coordinates_threads_and_enforces_guard_contracts() {
    Workspace::new("zeo-sync-spinlock").run_program(
        r"
        struct SharedCounter {
            total: u32,
            steps: i32,
        }
        static COUNTER: SpinLock<SharedCounter> = intrinsic.sync.spinlock(SharedCounter {
            total: 0,
            steps: 0,
        });
        static INIT_VALUE: SpinLock<u32> = intrinsic.sync.spinlock(10);

        fn worker(delta: u32) -> i32 {
            var i: i32 = 0;
            while i < 200 {
                var g: SpinGuard<SharedCounter> = intrinsic.sync.lock(&COUNTER);
                const state = intrinsic.sync.guard_get_mut(&mut g);
                (*state).total = (*state).total + delta;
                (*state).steps = (*state).steps + 1;
                intrinsic.sync.unlock(move g);
                i = i + 1;
            }
            return 1;
        }

        resource struct Token { value: i32 }
        fn take_token(t: Token) -> i32 {
            const v = t.value;
            unsafe { intrinsic.ownership.assume_released(move t); }
            return v;
        }

        fn main() -> i32 {
            intrinsic.thread.require_send(&COUNTER);
            intrinsic.thread.require_sync(&COUNTER);

            const d1: u32 = 1;
            const d2: u32 = 2;
            const t1: ScopedThread<i32> = intrinsic.sync.spawn_scoped(closure [move d1] worker);
            const t2: ScopedThread<i32> = intrinsic.sync.spawn_scoped(closure [move d2] worker);
            const a = intrinsic.sync.join(move t1);
            const b = intrinsic.sync.join(move t2);
            if a + b != 2 { return 1; }

            {
                var g = intrinsic.sync.lock(&COUNTER);
                defer intrinsic.sync.unlock(move g);
                match intrinsic.sync.try_lock(&COUNTER) {
                    Option.Some(extra) => {
                        intrinsic.sync.unlock(move extra);
                        return 2;
                    }
                    Option.None => {}
                }
                const snap = intrinsic.sync.guard_get(&g);
                if (*snap).steps != 400 || (*snap).total != 600 { return 3; }
            }

            match intrinsic.sync.try_lock(&INIT_VALUE) {
                Option.Some(g2) => {
                    const p = intrinsic.sync.guard_get(&g2);
                    const v = *p;
                    intrinsic.sync.unlock(move g2);
                    if v != 10 { return 4; }
                }
                Option.None => { return 5; }
            }

            // Plain SpinLock<T> needs no explicit cleanup, while resource-owning T uses into_inner.
            const local_plain = intrinsic.sync.spinlock(5);
            const g_local = intrinsic.sync.lock(&local_plain);
            const lv = *intrinsic.sync.guard_get(&g_local);
            intrinsic.sync.unlock(move g_local);
            if lv != 5 { return 6; }

            const local_res = intrinsic.sync.spinlock(Token { value: 42 });
            return take_token(intrinsic.sync.into_inner(move local_res));
        }
        ",
    );

    for (source, expected) in [
        (
            "fn main() -> i32 { const s = intrinsic.sync.spinlock(1); const g = intrinsic.sync.lock(&s); return *intrinsic.sync.guard_get(&g); }",
            "return",
        ),
        (
            "fn main() -> i32 { const s = intrinsic.sync.spinlock(1); const g = intrinsic.sync.lock(&s); intrinsic.ownership.leak(move g); return 0; }",
            "complete",
        ),
        (
            "fn main() -> i32 { const s = intrinsic.sync.spinlock(1); const g = intrinsic.sync.lock(&s); defer intrinsic.sync.unlock(move g); intrinsic.thread.require_send(&g); return 0; }",
            "thread-affine",
        ),
        (
            "fn main() -> i32 { const s = intrinsic.sync.spinlock(1); const g = intrinsic.sync.lock(&s); defer intrinsic.sync.unlock(move g); intrinsic.thread.require_sync(&g); return 0; }",
            "shared access",
        ),
        (
            "local struct Local { x: i32 } static BAD: SpinLock<Local> = intrinsic.sync.spinlock(Local { x: 1 }); fn main() -> i32 { return 0; }",
            "concurrent shared access",
        ),
        (
            "local struct Local { x: i32 } fn main() -> i32 { const s = intrinsic.sync.spinlock(Local { x: 1 }); intrinsic.thread.require_send(&s); return 0; }",
            "thread-affine",
        ),
        (
            "fn main() -> i32 { const s = intrinsic.sync.spinlock(1); const copy = s; return 0; }",
            "explicit move",
        ),
        (
            "static LOCK: SpinLock<i32> = intrinsic.sync.spinlock(1); fn main() -> i32 { const v = intrinsic.sync.into_inner(move LOCK); return v; }",
            "static",
        ),
        (
            "fn main() -> i32 { const s = intrinsic.sync.spinlock(1); const g = intrinsic.sync.lock(&s); const r = intrinsic.sync.guard_get(&g); intrinsic.sync.unlock(move g); return *r; }",
            "borrow",
        ),
        (
            "resource struct Token { id: i32 } fn main() -> i32 { const s = intrinsic.sync.spinlock(Token { id: 1 }); return 0; }",
            "release",
        ),
        (
            "static LOCK: SpinLock<u32> = intrinsic.sync.spinlock(0); fn main() -> i32 { unsafe { _ = intrinsic.mem.raw_ref(&LOCK); } return 0; }",
            "plain copyable pointee",
        ),
        (
            "static LOCK: SpinLock<u32> = intrinsic.sync.spinlock(0); fn bad() -> &u32 { var g = intrinsic.sync.lock(&LOCK); defer intrinsic.sync.unlock(move g); return intrinsic.sync.guard_get(&g); } fn main() -> i32 { return 0; }",
            "borrow",
        ),
    ] {
        let output = Workspace::new("zeo-sync-spinlock-reject").program_command(source, false);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(expected),
            "expected `{expected}` for `{source}`, got: {err}"
        );
    }
}

#[test]
fn static_spinlock_is_freestanding_and_traps_on_recursive_single_threaded_lock() {
    let work = Workspace::new("zeo-sync-spinlock-freestanding");
    let input = work.0.join("input.zeo");
    common::write_source(
        &input,
        r"
        static LARGE: SpinLock<[u8; 65536]> = intrinsic.sync.spinlock([0; 65536]);
        static FLAG: AtomicBool = intrinsic.atomic.bool(false);
        static COUNT: AtomicU32 = intrinsic.atomic.u32(0);

        export C fn step() -> i32 {
            var g = intrinsic.sync.lock(&LARGE);
            defer intrinsic.sync.unlock(move g);
            const buf = intrinsic.sync.guard_get_mut(&mut g);
            (*buf)[0] = 42;
            intrinsic.atomic.store(&FLAG, true, Ordering.Relaxed);
            _ = intrinsic.atomic.wrapping_fetch_add(&COUNT, 1, Ordering.Relaxed);
            return intrinsic.num.assert_exact(i32, (*buf)[0]);
        }

        fn main() -> i32 { return step(); }
    ",
    )
    .unwrap();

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
    assert!(!c.contains("pthread.h") && !c.contains("windows.h") && !c.contains("zeo_mutex"));
    assert!(c.contains("= {0};"), "{c}");

    // Without atomics or --single-threaded, SpinLock must be rejected cleanly.
    let no_atomics = common::zeo_bin()
        .arg("emit-c")
        .arg(&input)
        .arg("-o")
        .arg(work.0.join("bad.c"))
        .args(["--target-atomics", "none"])
        .output()
        .unwrap();
    assert!(
        !no_atomics.status.success()
            && String::from_utf8_lossy(&no_atomics.stderr).contains("lock-free 32-bit")
    );

    // Recursive single-threaded SpinLock lock must trap rather than alias.
    common::write_source(
        &input,
        r"
        static LOCK: SpinLock<i32> = intrinsic.sync.spinlock(0);
        fn main() -> i32 {
            const g1 = intrinsic.sync.lock(&LOCK);
            const g2 = intrinsic.sync.lock(&LOCK);
            intrinsic.sync.unlock(move g2);
            intrinsic.sync.unlock(move g1);
            return 0;
        }
    ",
    )
    .unwrap();
    let exe = work.0.join(if cfg!(windows) {
        "reenter.exe"
    } else {
        "reenter"
    });
    let build = common::zeo_bin()
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&exe)
        .args(["--profile", "debug"])
        .arg("--single-threaded")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(run.status.code(), Some(101));
    let stderr = String::from_utf8(run.stderr).unwrap();
    let mut lines = stderr.lines();
    assert_eq!(
        lines.next(),
        Some("Zeo panic: recursive single-threaded SpinLock lock")
    );
    assert!(
        lines
            .next()
            .is_some_and(|line| line.ends_with("input.zeo:5")),
        "{stderr}"
    );
}
