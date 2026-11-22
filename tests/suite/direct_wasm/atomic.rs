use super::{Workspace, instantiate};

#[test]
fn direct_wasm_single_threaded_atomic_operations() {
    let source = r"
use intrinsic;
struct Counters { n: AtomicUsize, wide: AtomicI64, side: CellI32 }
fn ordered(c: &CellI32) -> Ordering {
    intrinsic.cell.set(c, intrinsic.cell.get(c) + 1);
    return Ordering.SeqCst;
}
export C fn step() -> i32 {
    const c = Counters { n: intrinsic.atomic.usize(4294967295),
        wide: intrinsic.atomic.i64(4294967297), side: intrinsic.cell.i32(0) };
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
