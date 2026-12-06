use super::{Workspace, build, instantiate, wasm64};
use wasmparser::{Operator, Parser, Payload, Validator};

#[test]
fn direct_wasm_single_threaded_atomic_operations() {
    let source = r"
use intrinsic;
struct Counters { flag: AtomicBool, small: AtomicU32, n: AtomicUsize, wide: AtomicI64, side: CellI32 }
fn ordered(c: &CellI32) -> Ordering {
    intrinsic.cell.set(c, intrinsic.cell.get(c) + 1);
    return Ordering.SeqCst;
}
export C fn step() -> i32 {
    const c = Counters { flag: intrinsic.atomic.bool(false), small: intrinsic.atomic.u32(4294967295),
        n: intrinsic.atomic.usize(4294967295),
        wide: intrinsic.atomic.i64(4294967297), side: intrinsic.cell.i32(0) };
    if intrinsic.atomic.load(&c.flag) { return 20; }
    intrinsic.atomic.store(&c.flag, true, Ordering.Release);
    match intrinsic.atomic.compare_exchange(&c.flag, true, false, Ordering.SeqCst, Ordering.Acquire) {
        Result.Ok(prev) => { if !prev { return 21; } }
        Result.Err(_) => return 22,
    }
    if intrinsic.atomic.load(&c.flag, Ordering.Acquire) { return 23; }
    if intrinsic.atomic.wrapping_fetch_add(&c.small, 2) != 4294967295 { return 24; }
    if intrinsic.atomic.load(&c.small) != 1 { return 25; }
    if intrinsic.atomic.wrapping_fetch_add(&c.n, 2, ordered(&c.side)) != 4294967295 { return 1; }
    match intrinsic.atomic.compare_exchange(&c.n, 1, 9, Ordering.AcqRel, Ordering.Acquire) {
        Result.Ok(x) => { if x != 1 { return 2; } }
        Result.Err(_) => return 3,
    }
    match intrinsic.atomic.compare_exchange_weak(&c.wide, 4, 5, Ordering.SeqCst, ordered(&c.side)) {
        Result.Err(x) => { if x != 4294967297 { return 4; } }
        Result.Ok(_) => return 5,
    }
    if intrinsic.atomic.load(&c.wide, Ordering.Relaxed) != 4294967297 { return 6; }
    intrinsic.atomic.store(&c.wide, -4, Ordering.Release);
    match intrinsic.atomic.compare_exchange(&c.wide, -4, 4294967300, Ordering.SeqCst, Ordering.Acquire) {
        Result.Err(_) => return 7,
        Result.Ok(x) => { if x != -4 { return 8; } }
    }
    if intrinsic.atomic.load(&c.n) != 9 || intrinsic.atomic.load(&c.wide) != 4294967300 { return 9; }
    return intrinsic.cell.get(&c.side) + 40;
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-atomics");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let step = instance.get_typed_func::<(), i32>(&store, "step").unwrap();
        assert_eq!(step.call(&mut store, ()).unwrap(), 42);
    }
}

#[test]
fn direct_wasm_static_spinlock_bss_operations_and_zero_shadow_stack() {
    let source = r"
use intrinsic;
struct Pair { wide: u64, tag: u32 }
static ZERO_BUF: SpinLock<[u8; 65536]> = intrinsic.sync.spinlock([0; 65536]);
static FLAG: AtomicBool = intrinsic.atomic.bool(true);
static PAIR: SpinLock<Pair> = intrinsic.sync.spinlock(Pair { wide: 40, tag: 2 });

export C fn hot_step(delta: u32) -> u32 {
    var g: SpinGuard<Pair> = intrinsic.sync.lock(&PAIR);
    defer intrinsic.sync.unlock(move g);
    const p = intrinsic.sync.guard_get_mut(&mut g);
    (*p).tag = (*p).tag + delta;
    return (*p).tag;
}

export C fn exercise() -> i32 {
    if !intrinsic.atomic.load(&FLAG) { return 1; }
    {
        var g = intrinsic.sync.lock(&ZERO_BUF);
        defer intrinsic.sync.unlock(move g);
        const buf = intrinsic.sync.guard_get_mut(&mut g);
        (*buf)[123] = 9;
        match intrinsic.sync.try_lock(&ZERO_BUF) {
            Option.Some(extra) => {
                intrinsic.sync.unlock(move extra);
                return 2;
            }
            Option.None => {}
        }
        if (*buf)[123] != 9 { return 3; }
    }
    const local_lock = intrinsic.sync.spinlock(Pair { wide: 19, tag: 23 });
    const inner = intrinsic.sync.into_inner(move local_lock);
    if inner.wide + intrinsic.num.assert_exact(u64, inner.tag) != 42 { return 4; }
    const tag = hot_step(38);
    if tag != 40 { return 5; }
    const g2 = intrinsic.sync.lock(&PAIR);
    const r = intrinsic.sync.guard_get(&g2);
    const out = intrinsic.num.assert_exact(i32, (*r).wide) + intrinsic.num.assert_exact(i32, (*r).tag) - 38;
    intrinsic.sync.unlock(move g2);
    return out;
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-spinlock");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        if backend == "direct-wasm" {
            let bytes = std::fs::read(ws.join("output.wasm")).unwrap();
            assert!(
                bytes.len() < 8192,
                "expected O(1) BSS size for 64 KiB zero SpinLock, got {} bytes",
                bytes.len()
            );
            Validator::new().validate_all(&bytes).unwrap();
            let hot_ops = exported_operators(&bytes, "hot_step");
            assert!(
                !hot_ops.iter().any(|op| matches!(
                    op,
                    Operator::GlobalGet { .. } | Operator::GlobalSet { .. }
                )),
                "expected 0 B shadow stack for hot_step, got {hot_ops:?}"
            );
        }
        let exercise = instance
            .get_typed_func::<(), i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, ()).unwrap(), 42);
    }

    let trap_source = r"
use intrinsic;
static LOCK: SpinLock<u32> = intrinsic.sync.spinlock(0);
export C fn reenter() -> i32 {
    const g1 = intrinsic.sync.lock(&LOCK);
    const g2 = intrinsic.sync.lock(&LOCK);
    intrinsic.sync.unlock(move g2);
    intrinsic.sync.unlock(move g1);
    return 0;
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-spinlock-trap");
        let out = build(&ws, trap_source, backend, true);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let (mut store, _, instance) = instantiate(&ws, trap_source, backend, true);
        let reenter = instance
            .get_typed_func::<(), i32>(&store, "reenter")
            .unwrap();
        assert!(reenter.call(&mut store, ()).is_err());
    }

    // Verify Wasm64 SpinLock<T> (including unpacked Option<SpinGuard<T>>, into_inner, and 0 B shadow stack).
    let ws64 = Workspace::new("wasm64-spinlock");
    ws64.write_file("input.zeo", source);
    wasm64::success(wasm64::compile(
        &ws64,
        "direct-wasm",
        true,
        &["-o", "output.wasm"],
    ));
    let wasm64_bytes = std::fs::read(ws64.join("output.wasm")).unwrap();
    Validator::new().validate_all(&wasm64_bytes).unwrap();
    let hot_ops64 = exported_operators(&wasm64_bytes, "hot_step");
    assert!(
        !hot_ops64
            .iter()
            .any(|op| matches!(op, Operator::GlobalGet { .. } | Operator::GlobalSet { .. })),
        "expected 0 B shadow stack for wasm64 hot_step, got {hot_ops64:?}"
    );
    let (mut store64, instance64) = wasm64::instantiate(&wasm64_bytes);
    let exercise64 = instance64
        .get_typed_func::<(), i32>(&store64, "exercise")
        .unwrap();
    assert_eq!(exercise64.call(&mut store64, ()).unwrap(), 42);
}

fn exported_operators<'a>(bytes: &'a [u8], name: &str) -> Vec<Operator<'a>> {
    let mut export = None;
    let mut imports = 0;
    let mut code = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::ImportSection(section) => {
                imports = section
                    .into_imports()
                    .filter(|import| {
                        matches!(import.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_))
                    })
                    .count();
            }
            Payload::ExportSection(section) => {
                export = section
                    .into_iter()
                    .map(Result::unwrap)
                    .find(|export| export.name == name);
            }
            Payload::CodeSectionEntry(body) => code.push(body),
            _ => {}
        }
    }
    code[export.unwrap().index as usize - imports]
        .get_operators_reader()
        .unwrap()
        .into_iter()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn direct_wasm_object_spinlock_bss_links_to_o1_wasm() {
    let Some(tools) = crate::common::wasi::installed_tools() else {
        return;
    };
    let linker = std::path::Path::new(&tools.sdk)
        .with_file_name(format!("wasm-ld{}", std::env::consts::EXE_SUFFIX));
    assert!(linker.is_file(), "missing wasm-ld next to {}", tools.sdk);

    let make_source = |size: usize| {
        let last = size - 1;
        format!(
            r"
use intrinsic;
static BUF: SpinLock<[u8; {size}]> = intrinsic.sync.spinlock([0; {size}]);
static SENTINEL: AtomicU32 = intrinsic.atomic.u32(42);
export C fn probe() -> i32 {{
    var g = intrinsic.sync.lock(&BUF);
    const buf = intrinsic.sync.guard_get_mut(&mut g);
    (*buf)[{last}] = 7;
    const byte = (*buf)[{last}];
    const sentinel = intrinsic.atomic.load(&SENTINEL);
    intrinsic.sync.unlock(move g);
    if byte == 7 && sentinel == 42 {{ return 42; }}
    return 1;
}}
"
        )
    };

    for (platform, wide) in [
        ("wasm32-freestanding", false),
        ("wasm64-freestanding", true),
    ] {
        let mut linked_bytes = Vec::new();
        let ws = Workspace::new("wasm-object-spinlock-bss");
        for (tag, size) in [("small", 64_usize), ("large", 65_536_usize)] {
            let obj_name = format!("{tag}.o");
            let wasm_name = format!("{tag}.wasm");
            ws.write_file("input.zeo", &make_source(size));
            wasm64::success(wasm64::compile_platform(
                &ws,
                platform,
                "direct-wasm",
                true,
                &["--emit-object", "-o", &obj_name],
            ));
            let mut link = std::process::Command::new(&linker);
            if wide {
                link.arg("-mwasm64");
            }
            link.args([
                "--no-entry",
                "--export=probe",
                "--shared-memory",
                "--max-memory=67108864",
            ])
            .arg(ws.join(&obj_name))
            .arg("-o")
            .arg(ws.join(&wasm_name));
            let link_out = link.output().unwrap();
            assert!(
                link_out.status.success(),
                "wasm-ld failed for {platform} ({tag}): {}",
                String::from_utf8_lossy(&link_out.stderr)
            );
            linked_bytes.push((
                wasm_name.clone(),
                std::fs::read(ws.join(&wasm_name)).unwrap(),
            ));
        }

        let (_, linked_64) = &linked_bytes[0];
        let (large_name, linked_64k) = &linked_bytes[1];
        Validator::new().validate_all(linked_64).unwrap();
        Validator::new().validate_all(linked_64k).unwrap();
        assert!(
            linked_64k.len() < 8192,
            "expected O(1) linked wasm size for {platform}, got {} bytes",
            linked_64k.len()
        );
        assert!(
            linked_64k.len().abs_diff(linked_64.len()) < 128,
            "expected O(1) BSS growth between 64 B ({} bytes) and 64 KiB ({} bytes) on {platform}",
            linked_64.len(),
            linked_64k.len()
        );

        let mut run = std::process::Command::new(&tools.runtime);
        run.args(["run", "-W", "threads=y", "-W", "shared-memory=y"]);
        if wide {
            run.args(["-W", "memory64=y"]);
        }
        run.args(["--invoke", "probe"]).arg(ws.join(large_name));
        let run_out = run.output().unwrap();
        assert!(
            run_out.status.success(),
            "wasmtime failed for {platform}: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        let stdout = String::from_utf8_lossy(&run_out.stdout);
        assert_eq!(
            stdout.lines().last().map(str::trim),
            Some("42"),
            "unexpected wasmtime output for {platform}: {stdout}"
        );
    }
}
