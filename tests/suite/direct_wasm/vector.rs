use super::{Workspace, instantiate};

const SOURCE: &str = r"
use intrinsic;

struct Row { marker: u8, stamp: u64 }

export C fn heap_rows(out: RawPtr<Row>, capacity: usize) -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var rows = match intrinsic.storage.heap(Row, &heap, 1) {
        Result.Ok(v) => move v, Result.Err(_) => return -1,
    };
    defer intrinsic.storage.end(move rows);
    defer { intrinsic.storage.clear(&mut rows); }
    // Keep the adjoining allocation live so growth must preserve it and move the rows.
    var neighbor = intrinsic.mem.allocate_heap_or_panic(&heap, 32, 91);
    defer intrinsic.mem.release(move neighbor);
    _ = intrinsic.storage.push(&mut rows, Row { marker: 1, stamp: 4294967297 });
    match intrinsic.storage.grow(&mut rows, capacity) {
        Result.Err(_) => {
            if intrinsic.storage.capacity(&rows) == 1 && intrinsic.storage.len(&rows) == 1
                && intrinsic.storage.get(&rows, 0).stamp == 4294967297 { return -2; }
            return -3;
        }
        Result.Ok => {}
    }
    const sentinel = intrinsic.mem.slice(&neighbor);
    if sentinel[31] != 91 { return -6; }
    match intrinsic.storage.push(&mut rows, Row { marker: 2, stamp: 4294967298 }) {
        Result.Err(r) => {
            if r.stamp == 4294967298 { return 1; }
            return -4;
        }
        Result.Ok => {}
    }
    intrinsic.storage.get_mut(&mut rows, 1).marker = 3;
    unsafe { intrinsic.storage.copy_to_raw(&rows, out); }
    return match intrinsic.storage.pop(&mut rows) {
        Option.Some(r) => intrinsic.num.assert_exact(i32, r.marker),
        Option.None => -5,
    };
}

export C fn narrow(mode: i32) -> i32 {
    var backing = [intrinsic.region.storage(i8); 1];
    var v = intrinsic.storage.fixed(&mut backing);
    defer intrinsic.storage.end(move v);
    if mode == 1 { return intrinsic.num.assert_exact(i32, *intrinsic.storage.get(&v, 0)); }
    match intrinsic.storage.pop(&mut v) {
        Option.Some(_) => return 1, Option.None => {}
    }
    _ = intrinsic.storage.push(&mut v, -100);
    if mode == 2 { return 0; }
    var rejected: i32 = 0;
    match intrinsic.storage.push(&mut v, -7) {
        Result.Err(r) => { rejected = intrinsic.num.assert_exact(i32, r); }
        Result.Ok => {}
    }
    return match intrinsic.storage.pop(&mut v) {
        Option.Some(n) => intrinsic.num.assert_exact(i32, n) + rejected, Option.None => 2,
    };
}

resource struct Handle { id: i32 }
fn release(item: Handle) -> i32 {
    const id = item.id;
    unsafe { intrinsic.ownership.assume_released(move item); }
    return id;
}
export C fn fixed_owner() -> i32 {
    var backing = [intrinsic.region.storage(Handle); 1];
    var slots = intrinsic.storage.fixed(&mut backing);
    defer intrinsic.storage.end(move slots);
    var score: i32 = 0;
    match intrinsic.storage.push(&mut slots, Handle { id: 17 }) {
        Result.Ok => {}
        Result.Err(b) => return release(move b),
    }
    match intrinsic.storage.push(&mut slots, Handle { id: 33 }) {
        Result.Ok => {}
        Result.Err(rejected) => { score += release(move rejected); }
    }
    match intrinsic.storage.pop(&mut slots) {
        Option.None => return -2,
        Option.Some(item) => { score += release(move item); }
    }
    match intrinsic.storage.grow(&mut slots, 2) {
        Result.Ok => return -3, Result.Err(_) => return score,
    }
}
";

#[test]
fn direct_wasm_vectors_preserve_aligned_values_and_ownership() {
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let workspace = Workspace::new("wasm-vector-storage");
        let (mut store, _, instance) = instantiate(&workspace, SOURCE, backend, true);
        let rows = instance
            .get_typed_func::<(i32, i32), i32>(&store, "heap_rows")
            .unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        let out = i32::try_from(memory.grow(&mut store, 1).unwrap() * 65536).unwrap();
        assert_eq!(rows.call(&mut store, (out, -1)).unwrap(), -2);
        // The byte count fits in wasm32, but these pages plus live memory exceed 4 GiB.
        let exhausting_capacity = i32::try_from((65_534_u32 * 65_536) / 24).unwrap();
        assert_eq!(
            rows.call(&mut store, (out, exhausting_capacity)).unwrap(),
            -2
        );
        assert_eq!(rows.call(&mut store, (out, 1)).unwrap(), 1);
        assert_eq!(rows.call(&mut store, (out, 3000)).unwrap(), 3);
        let mut bytes = [0; 32];
        memory
            .read(&store, usize::try_from(out).unwrap(), &mut bytes)
            .unwrap();
        assert_eq!((bytes[0], bytes[16]), (1, 3));
        assert_eq!(&bytes[8..16], &4_294_967_297_u64.to_le_bytes());
        assert_eq!(&bytes[24..32], &4_294_967_298_u64.to_le_bytes());
        let owners = instance
            .get_typed_func::<(), i32>(&store, "fixed_owner")
            .unwrap();
        assert_eq!(owners.call(&mut store, ()).unwrap(), 50);
        let narrow = instance
            .get_typed_func::<i32, i32>(&store, "narrow")
            .unwrap();
        assert_eq!(narrow.call(&mut store, 0).unwrap(), -107);
        assert!(narrow.call(&mut store, 1).is_err());
        assert!(narrow.call(&mut store, 2).is_err());
    }
}

#[test]
fn memory64_vector_growth_moves_and_preserves_slots() {
    use super::wasm64;
    let workspace = Workspace::new("wasm64-vector-storage");
    workspace.write_file("input.zeo", SOURCE);
    for checks in [true, false] {
        wasm64::success(wasm64::compile(
            &workspace,
            "direct-wasm",
            checks,
            &["-o", "module.wasm"],
        ));
        let bytes = std::fs::read(workspace.join("module.wasm")).unwrap();
        let (mut store, instance) = wasm64::instantiate(&bytes);
        let rows = instance
            .get_typed_func::<(i64, i64), i32>(&store, "heap_rows")
            .unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        let out = i64::try_from(memory.grow(&mut store, 1).unwrap() * 65_536).unwrap();
        assert_eq!(rows.call(&mut store, (out, -1)).unwrap(), -2);
        assert_eq!(rows.call(&mut store, (out, 3000)).unwrap(), 3);
        let mut bytes = [0; 32];
        memory
            .read(&store, usize::try_from(out).unwrap(), &mut bytes)
            .unwrap();
        assert_eq!((bytes[0], bytes[16]), (1, 3));
        assert_eq!(&bytes[8..16], &4_294_967_297_u64.to_le_bytes());
        assert_eq!(&bytes[24..32], &4_294_967_298_u64.to_le_bytes());
    }
}
