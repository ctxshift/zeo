use super::{Workspace, instantiate};

#[test]
fn direct_wasm_returns_and_matches_aligned_enum_payloads() {
    let source = r"
enum Event { Idle, Data { seq: u8, ticks: i64 } }
fn choose(which: i32, count: &mut i32) -> Result<Event, i32> {
    defer { *count += 1; }
    errdefer { *count += 10; }
    if which < 0 { return Result.Err(which); }
    if which == 0 { return Result.Ok(Event.Idle); }
    return Result.Ok(Event.Data { seq: 7, ticks: 9876543210 });
}
fn as_number(which: i32, count: &mut i32) -> Result<i32, i32> {
    errdefer { *count += 20; }
    const item = try choose(which, &mut *count);
    match item {
        Event.Idle => return Result.Ok(0),
        Event.Data { seq: _, ticks: _ } => return Result.Ok(1),
    }
}
fn round_trip(which: i32, log: &mut i32) -> Result<Event, i32> {
    const n = try as_number(which, &mut *log);
    return choose(n, &mut *log);
}
export C fn observed(which: i32) -> i32 {
    var log: i32 = 0;
    const event = round_trip(which, &mut log);
    match event {
        Result.Err(code) => return code * log,
        Result.Ok(item) => {
            match item {
                Event.Idle => return log,
                Event.Data { seq: s, ticks: t } => {
                    if s == 7 && t == 9876543210 { return 42; }
                    return 0;
                }
            }
        }
    }
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("direct-wasm-by-address-enum");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let observed = instance
            .get_typed_func::<i32, i32>(&store, "observed")
            .unwrap();
        for (which, expected) in [(-2, -62), (0, 2), (1, 42)] {
            assert_eq!(observed.call(&mut store, which).unwrap(), expected);
        }
    }
}

#[test]
fn direct_wasm_runs_cleanup_for_the_returned_tag() {
    let source = r"
fn choose(value: i32, log: &mut i32) -> Option<i32> {
    defer { *log += 1; }
    errdefer { *log += 10; }
    if value == 0 { return Option.None; }
    return Option.Some(value);
}
export C fn observed(value: i32) -> i32 {
    var log: i32 = 0;
    const result = choose(value, &mut log);
    match result {
        Option.Some(v) => return log * 100 + v,
        Option.None => return log * 100,
    }
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let workspace = Workspace::new("direct-wasm-return-cleanup");
        let (mut store, _, instance) = instantiate(&workspace, source, backend, true);
        let observed = instance
            .get_typed_func::<i32, i32>(&store, "observed")
            .unwrap();
        assert_eq!(observed.call(&mut store, 0).unwrap(), 1100);
        assert_eq!(observed.call(&mut store, 7).unwrap(), 107);
    }
}

#[test]
fn direct_wasm_copies_aggregate_expression_tails_before_cleanup() {
    let source = r"
struct Cell { value: i32 }
export C fn observed(branch: i32) -> i32 {
    var cell = Cell { value: 4 };
    const first = if branch == 1 {
        defer { cell.value = 7; }
        cell
    } else { cell };
    const second = match branch {
        1 => { defer { cell.value = 9; } cell },
        _ => cell,
    };
    return first.value * 100 + second.value * 10 + cell.value;
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let workspace = Workspace::new("direct-wasm-tail-cleanup");
        let (mut store, _, instance) = instantiate(&workspace, source, backend, true);
        let observed = instance
            .get_typed_func::<i32, i32>(&store, "observed")
            .unwrap();
        assert_eq!(observed.call(&mut store, 1).unwrap(), 479);
        assert_eq!(observed.call(&mut store, 0).unwrap(), 444);
    }
}

#[test]
fn direct_wasm_initializes_empty_aggregate_storage() {
    let source = r"
struct Empty {}
fn bump(counter: RawPtr<u8>) -> u8 {
    unsafe { counter[0] += 1; }
    return 7;
}
export C fn write_empty(record: RawPtr<Empty>, array: RawPtr<[u8; 0]>, repeated: RawPtr<[u8; 0]>, counter: RawPtr<u8>) -> void {
    unsafe {
        record[0] = Empty {};
        array[0] = [];
        repeated[0] = [bump(counter); 0];
    }
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let workspace = Workspace::new("direct-wasm-empty-aggregate");
        let (mut store, _, instance) = instantiate(&workspace, source, backend, true);
        let mem = instance.get_memory(&store, "memory").unwrap();
        mem.data_mut(&mut store).fill(0x55);
        let write_empty = instance
            .get_typed_func::<(i32, i32, i32, i32), ()>(&store, "write_empty")
            .unwrap();
        write_empty.call(&mut store, (256, 257, 258, 259)).unwrap();
        assert_eq!(&mem.data(&store)[256..260], &[0, 0, 0, 0x56]);
    }
}
