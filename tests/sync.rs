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

#[test]
fn typed_mutex_guards_try_lock_and_into_inner_with_resource_struct() {
    Workspace::new("zeo-sync").run_program(
        r#"
        resource struct Ticket { id: i32 }
        fn close_ticket(t: Ticket) -> i32 {
            const id = t.id;
            unsafe { std.ownership.assume_released(move t); }
            return id;
        }
        fn main() -> i32 {
            const bare = std.sync.mutex();
            defer std.sync.destroy(move bare);
            if !std.sync.try_lock(&bare) { return 1; }
            if std.sync.try_lock(&bare) { return 2; }
            std.sync.unlock(&bare);

            const m: Mutex<Ticket> = std.sync.mutex(new Ticket { id: 20 });
            {
                var g: MutexGuard<Ticket> = std.sync.lock(&m);
                match std.sync.try_lock(&m) {
                    Option.Some(extra) => {
                        std.sync.unlock(move extra);
                        std.sync.unlock(move g);
                        const leftover = std.sync.into_inner(move m);
                        _ = close_ticket(move leftover);
                        return 3;
                    }
                    Option.None => {}
                }
                const t_ref = std.sync.guard_get_mut(&mut g);
                (*t_ref).id = (*t_ref).id + 22;
                std.sync.unlock(move g);
            }
            match std.sync.try_lock(&m) {
                Option.Some(g2) => {
                    const read_ref = std.sync.guard_get(&g2);
                    const v = (*read_ref).id;
                    std.sync.unlock(move g2);
                    if v != 42 {
                        const bad = std.sync.into_inner(move m);
                        _ = close_ticket(move bad);
                        return 4;
                    }
                }
                Option.None => {
                    const bad = std.sync.into_inner(move m);
                    _ = close_ticket(move bad);
                    return 5;
                }
            }
            const out = std.sync.into_inner(move m);
            return close_ticket(move out);
        }
        "#,
    );

    for (source, expected) in [
        (
            "resource struct Ticket { id: i32 } fn main() -> i32 { const m = std.sync.mutex(new Ticket { id: 1 }); std.sync.destroy(move m); return 0; }",
            "into_inner",
        ),
        (
            "fn main() -> i32 { const m = std.sync.mutex(1); defer std.sync.destroy(move m); const g = std.sync.lock(&m); const r = std.sync.guard_get(&g); std.sync.unlock(move g); return *r; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const m = std.sync.mutex(1); const g = std.sync.lock(&m); std.sync.destroy(move m); std.sync.unlock(move g); return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const m = std.sync.mutex(1); defer std.sync.destroy(move m); const g = std.sync.lock(&m); std.ownership.leak(move g); return 0; }",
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
        r#"
        fn main() -> i32 {
            const bare = std.sync.rwlock();
            defer std.sync.destroy(move bare);
            if !std.sync.try_read_lock(&bare) { return 1; }
            if !std.sync.try_read_lock(&bare) { return 2; }
            if std.sync.try_write_lock(&bare) { return 3; }
            std.sync.read_unlock(&bare);
            std.sync.read_unlock(&bare);
            if !std.sync.try_write_lock(&bare) { return 4; }
            if std.sync.try_read_lock(&bare) { return 5; }
            std.sync.write_unlock(&bare);

            const rw: RwLock<i32> = std.sync.rwlock(10);
            var wg: RwWriteGuard<i32> = std.sync.write_lock(&rw);
            const wp = std.sync.guard_get_mut(&mut wg);
            *wp = *wp + 32;
            std.sync.unlock(move wg);

            const rg1: RwReadGuard<i32> = std.sync.read_lock(&rw);
            const rg2: RwReadGuard<i32> = std.sync.read_lock(&rw);
            if *std.sync.guard_get(&rg1) != 42 || *std.sync.guard_get(&rg2) != 42 {
                std.sync.unlock(move rg1);
                std.sync.unlock(move rg2);
                std.sync.destroy(move rw);
                return 6;
            }
            match std.sync.try_write_lock(&rw) {
                Option.Some(bad) => {
                    std.sync.unlock(move bad);
                    std.sync.unlock(move rg1);
                    std.sync.unlock(move rg2);
                    std.sync.destroy(move rw);
                    return 7;
                }
                Option.None => {}
            }
            std.sync.unlock(move rg1);
            std.sync.unlock(move rg2);
            return std.sync.into_inner(move rw);
        }
        "#,
    );

    // `Mutex<CellI32>` is Sync because access is mutually exclusive; `RwLock<CellI32>` is not Sync.
    Workspace::new("zeo-sync").run_program(
        r#"
        fn main() -> i32 {
            const m = std.sync.mutex(std.cell.i32(42));
            defer std.sync.destroy(move m);
            std.thread.require_send(&m);
            std.thread.require_sync(&m);
            const g = std.sync.lock(&m);
            const v = std.cell.get(std.sync.guard_get(&g));
            std.sync.unlock(move g);
            return v;
        }
        "#,
    );

    for (source, expected) in [
        (
            "fn main() -> i32 { const rw = std.sync.rwlock(std.cell.i32(1)); std.thread.require_sync(&rw); std.sync.destroy(move rw); return 0; }",
            "concurrent shared access",
        ),
        (
            "fn main() -> i32 { const rw = std.sync.rwlock(1); defer std.sync.destroy(move rw); var rg = std.sync.read_lock(&rw); const p = std.sync.guard_get_mut(&mut rg); *p = 2; std.sync.unlock(move rg); return 0; }",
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
        r#"
        struct WaitState {
            mu: Mutex<i32>,
            cv: Condvar,
        }
        fn drop_wait_state(a: Arc<WaitState>) -> void {
            match std.sync.arc_release(move a) {
                Option.Some(inner) => {
                    std.sync.destroy_condvar(move inner.cv);
                    std.sync.destroy(move inner.mu);
                }
                Option.None => {}
            }
        }
        fn waker(a: Arc<WaitState>) -> void {
            const s = std.sync.arc_get(&a);
            var g = std.sync.lock(&(*s).mu);
            const vp = std.sync.guard_get_mut(&mut g);
            *vp = 42;
            std.sync.cond_signal(&(*s).cv);
            std.sync.unlock(move g);
            drop_wait_state(move a);
        }
        fn main() -> i32 {
            const bare_mu = std.sync.mutex();
            defer std.sync.destroy(move bare_mu);
            const bare_cv = std.sync.condvar();
            defer std.sync.destroy_condvar(move bare_cv);
            std.sync.lock(&bare_mu);
            if std.sync.cond_wait_timeout(&bare_cv, &bare_mu, 5) {
                std.sync.unlock(&bare_mu);
                return 1;
            }
            std.sync.unlock(&bare_mu);

            const st = std.sync.arc(new WaitState {
                mu: std.sync.mutex(0),
                cv: std.sync.condvar(),
            });
            const s_ref = std.sync.arc_get(&st);
            var g = std.sync.lock(&(*s_ref).mu);
            if std.sync.cond_wait_timeout(&(*s_ref).cv, &mut g, 5) {
                if *std.sync.guard_get(&g) != 0 {
                    std.sync.unlock(move g);
                    drop_wait_state(move st);
                    return 2;
                }
            }
            std.sync.unlock(move g);

            const cloned = std.sync.arc_clone(&st);
            const th = std.sync.spawn(closure [move cloned] waker);
            const s2 = std.sync.arc_get(&st);
            var g2 = std.sync.lock(&(*s2).mu);
            while *std.sync.guard_get(&g2) == 0 {
                std.sync.cond_wait(&(*s2).cv, &mut g2);
            }
            const out = *std.sync.guard_get(&g2);
            std.sync.unlock(move g2);
            std.sync.join(move th);

            match std.sync.arc_release(move st) {
                Option.Some(inner) => {
                    std.sync.destroy_condvar(move inner.cv);
                    std.sync.destroy(move inner.mu);
                }
                Option.None => { return 3; }
            }
            return out;
        }
        "#,
    );

    let bad = r#"
        fn main() -> i32 {
            const m = std.sync.mutex(1);
            defer std.sync.destroy(move m);
            const cv = std.sync.condvar();
            defer std.sync.destroy_condvar(move cv);
            var g = std.sync.lock(&m);
            const val_ref = std.sync.guard_get(&g);
            std.sync.cond_wait(&cv, &mut g);
            const out = *val_ref;
            std.sync.unlock(move g);
            return out;
        }
    "#;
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
        r#"
        resource struct Token { value: i32 }
        fn close_token(t: Token) -> i32 {
            const v = t.value;
            unsafe { std.ownership.assume_released(move t); }
            return v;
        }
        fn release_token(a: Arc<Token>) -> i32 {
            match std.sync.arc_release(move a) {
                Option.Some(t) => { return close_token(move t); }
                Option.None => { return 0; }
            }
        }
        fn main() -> i32 {
            var res: Result<Arc<Token>, Token> = std.sync.try_arc(new Token { value: 42 });
            const a1 = match move res {
                Result.Ok(v) => move v,
                Result.Err(left) => { return close_token(move left); }
            };
            if std.sync.arc_count(&a1) != 1 {
                _ = release_token(move a1);
                return 1;
            }
            const a2 = std.sync.arc_clone(&a1);
            if std.sync.arc_count(&a1) != 2 || std.sync.arc_count(&a2) != 2 {
                _ = release_token(move a2);
                _ = release_token(move a1);
                return 2;
            }
            match std.sync.arc_release(move a1) {
                Option.Some(early) => {
                    _ = close_token(move early);
                    _ = release_token(move a2);
                    return 3;
                }
                Option.None => {}
            }
            if std.sync.arc_count(&a2) != 1 {
                _ = release_token(move a2);
                return 4;
            }
            match std.sync.arc_release(move a2) {
                Option.Some(last) => { return close_token(move last); }
                Option.None => { return 5; }
            }
        }
        "#,
    );

    for (source, expected) in [
        (
            "resource struct Token { id: i32 } fn main() -> i32 { const a = std.sync.arc(new Token { id: 1 }); std.sync.arc_drop(move a); return 0; }",
            "arc_release",
        ),
        (
            "fn main() -> i32 { const a = std.sync.arc(42); const r = std.sync.arc_get(&a); std.sync.arc_drop(move a); return *r; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const a = std.sync.arc(std.sync.mutex(42)); const g = std.sync.lock(std.sync.arc_get(&a)); std.sync.arc_drop(move a); std.sync.unlock(move g); return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { const a = std.sync.arc(std.cell.i32(42)); std.thread.require_sync(&a); std.sync.arc_drop(move a); return 0; }",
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
        r#"
        resource struct Packet { value: i32 }
        fn unpack(p: Packet) -> i32 {
            const v = p.value;
            unsafe { std.ownership.assume_released(move p); }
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
            const pool = std.sync.arc_get(&shared);
            while true {
                var g = std.sync.lock(&(*pool).queue);
                while (*std.sync.guard_get(&g)).remaining == 0 && !(*std.sync.guard_get(&g)).stop {
                    std.sync.cond_wait(&(*pool).work_cv, &mut g);
                }
                const qp = std.sync.guard_get_mut(&mut g);
                if (*qp).stop && (*qp).remaining == 0 {
                    std.sync.unlock(move g);
                    break;
                }
                (*qp).remaining -= 1;
                const val = (*qp).remaining + 1;
                (*qp).sum += val;
                (*qp).completed += 1;
                local_handled += 1;
                std.sync.cond_signal(&(*pool).done_cv);
                std.sync.unlock(move g);
            }
            match std.sync.arc_release(move shared) {
                Option.Some(leftover) => {
                    std.sync.destroy_condvar(move leftover.work_cv);
                    std.sync.destroy_condvar(move leftover.done_cv);
                    std.sync.destroy(move leftover.queue);
                }
                Option.None => {}
            }
            return local_handled;
        }
        fn make_packet(v: i32) -> Packet {
            return new Packet { value: v };
        }
        fn main() -> i32 {
            const pv: i32 = 10;
            const ph: JoinHandle<Packet> = std.sync.spawn(closure [move pv] make_packet);
            const pkt_val = unpack(std.sync.join(move ph));
            if pkt_val != 10 { return 1; }

            var heap = std.mem.heap();
            defer std.mem.end(move heap);
            var handles_res: Result<VectorStorage<JoinHandle<i32>>, AllocError> = std.storage.heap(&heap, 2);
            var handles = match move handles_res {
                Result.Ok(v) => move v,
                Result.Err(_) => { return 2; }
            };
            defer std.storage.end(move handles);

            const pool = std.sync.arc(new Pool {
                queue: std.sync.mutex(new Queue { remaining: 0, completed: 0, sum: 0, stop: false }),
                work_cv: std.sync.condvar(),
                done_cv: std.sync.condvar(),
            });

            var i: i32 = 0;
            while i < 2 {
                const c = std.sync.arc_clone(&pool);
                const h = std.sync.spawn(closure [move c] worker_loop);
                match std.storage.push(&mut handles, move h) {
                    Result.Ok => {}
                    Result.Err(rejected) => {
                        _ = std.sync.join(move rejected);
                        while true {
                            match std.storage.pop(&mut handles) {
                                Option.Some(old) => { _ = std.sync.join(move old); }
                                Option.None => { break; }
                            }
                        }
                        match std.sync.arc_release(move pool) {
                            Option.Some(leftover) => {
                                std.sync.destroy_condvar(move leftover.work_cv);
                                std.sync.destroy_condvar(move leftover.done_cv);
                                std.sync.destroy(move leftover.queue);
                            }
                            Option.None => {}
                        }
                        return 3;
                    }
                }
                i += 1;
            }

            const p = std.sync.arc_get(&pool);
            var batch: i32 = 0;
            while batch < 2 {
                var g = std.sync.lock(&(*p).queue);
                (*std.sync.guard_get_mut(&mut g)).remaining = 4;
                (*std.sync.guard_get_mut(&mut g)).completed = 0;
                std.sync.cond_broadcast(&(*p).work_cv);
                while (*std.sync.guard_get(&g)).completed < 4 {
                    std.sync.cond_wait(&(*p).done_cv, &mut g);
                }
                std.sync.unlock(move g);
                batch += 1;
            }

            {
                var g = std.sync.lock(&(*p).queue);
                (*std.sync.guard_get_mut(&mut g)).stop = true;
                std.sync.cond_broadcast(&(*p).work_cv);
                std.sync.unlock(move g);
            }

            var joined_jobs: i32 = 0;
            while true {
                match std.storage.pop(&mut handles) {
                    Option.Some(h) => { joined_jobs += std.sync.join(move h); }
                    Option.None => { break; }
                }
            }

            var total_sum: i32 = 0;
            match std.sync.arc_release(move pool) {
                Option.Some(owned_pool) => {
                    std.sync.destroy_condvar(move owned_pool.work_cv);
                    std.sync.destroy_condvar(move owned_pool.done_cv);
                    total_sum = std.sync.into_inner(move owned_pool.queue).sum;
                }
                Option.None => { return 4; }
            }
            if joined_jobs != 8 || total_sum != 20 { return 5; }
            return 42;
        }
        "#,
    );
}

#[test]
fn scoped_threads_borrow_stack_and_enforce_join_before_destroy() {
    Workspace::new("zeo-sync").run_program(
        r#"
        fn add_under_lock(mu: &Mutex<i32>, count: &AtomicI32) -> i32 {
            var g = std.sync.lock(mu);
            const vp = std.sync.guard_get_mut(&mut g);
            *vp = *vp + 21;
            std.sync.unlock(move g);
            _ = std.atomic.wrapping_fetch_add(count, 1, Ordering.SeqCst);
            return 21;
        }
        fn noop() -> void {}
        fn main() -> i32 {
            const mu = std.sync.mutex(0);
            defer std.sync.destroy(move mu);
            const count = std.atomic.i32(0);

            const n: ScopedThread<void> = std.sync.spawn_scoped(closure [] noop);
            std.sync.join(move n);

            const t1: ScopedThread<i32> = std.sync.spawn_scoped(closure [&mu, &count] add_under_lock);
            const t2: ScopedThread<i32> = std.sync.spawn_scoped(closure [&mu, &count] add_under_lock);
            const a = std.sync.join(move t1);
            const b = std.sync.join(move t2);
            if a + b != 42 || std.atomic.load(&count, Ordering.Acquire) != 2 { return 1; }
            const g = std.sync.lock(&mu);
            const final_val = *std.sync.guard_get(&g);
            std.sync.unlock(move g);
            return final_val;
        }
        "#,
    );

    for (source, expected) in [
        (
            "fn work(x: &i32) -> i32 { return *x; } fn main() -> i32 { const x = 1; const h = std.sync.spawn(closure [&x] work); return std.sync.join(move h); }",
            "spawn_scoped",
        ),
        (
            "fn work(c: &CellI32) -> i32 { return std.cell.get(c); } fn main() -> i32 { const c = std.cell.i32(1); const h = std.sync.spawn_scoped(closure [&c] work); return std.sync.join(move h); }",
            "thread-affine",
        ),
        (
            "local struct Local { v: i32 } fn work(l: Local) -> i32 { return l.v; } fn main() -> i32 { const l = new Local { v: 1 }; const h = std.sync.spawn(closure [move l] work); return std.sync.join(move h); }",
            "thread-affine",
        ),
        (
            "fn work(x: &i32) -> i32 { return *x; } fn main() -> i32 { const x = 42; const t = std.sync.spawn_scoped(closure [&x] work); std.ownership.leak(move t); return 0; }",
            "complete",
        ),
        (
            "fn work(x: &mut i32) -> void { *x = 1; } fn main() -> i32 { var x = 0; const t = std.sync.spawn_scoped(closure [&mut x] work); x = 2; std.sync.join(move t); return 0; }",
            "borrow",
        ),
        (
            "fn main() -> i32 { var heap = std.mem.heap(); defer std.mem.end(move heap); var v: VectorStorage<ScopedThread<i32>> = match std.storage.heap(&heap, 1) { Result.Ok(x) => move x, Result.Err(_) => { return 1; } }; std.storage.end(move v); return 0; }",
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
