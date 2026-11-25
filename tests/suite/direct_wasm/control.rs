use super::{Workspace, instantiate};

#[test]
fn direct_wasm_reads_a_matched_optional_reference_parameter() {
    let source = r"
struct Record { value: i32 }
fn read(opt: Option<&Record>) -> i32 {
    return match opt {
        Option.Some(item) => item.value,
        Option.None => -1,
    };
}
export C fn observed(value: i32) -> i32 {
    const record = Record { value: value };
    if value == 0 { return read(Option.None); }
    return read(Option.Some(&record));
}
";
    for checks in [true, false] {
        let workspace = Workspace::new("direct-wasm-optional-reference");
        let (mut store, _, instance) = instantiate(&workspace, source, "direct-wasm", checks);
        let observed = instance
            .get_typed_func::<i32, i32>(&store, "observed")
            .unwrap();
        assert_eq!(observed.call(&mut store, 0).unwrap(), -1);
        assert_eq!(observed.call(&mut store, 42).unwrap(), 42);
    }
}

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

#[test]
fn direct_wasm_validates_utf8_arrays_and_slices() {
    let source = r#"
use intrinsic;
fn verify(text: Text) -> i32 {
    const bytes = intrinsic.text.bytes(text);
    if intrinsic.text.len(text) == 0 { return 0; }
    return intrinsic.num.assert_exact(i32, bytes[0]);
}
export C fn check(raw: RawPtr<[u8; 4]>) -> i32 {
    unsafe {
        return match intrinsic.text.validate(&*raw) {
            Result.Ok(text) => verify(text),
            Result.Err(error) => match error { TextError.InvalidUtf8 => -1, _ => -2, },
        };
    }
}
export C fn prefix(n: usize) -> i32 {
    const bytes = b"\xF0\x9F\x98\x80";
    return match intrinsic.text.validate(intrinsic.mem.subslice(bytes, 0, n)) {
        Result.Ok(text) => verify(text), Result.Err(_) => -1,
    };
}
"#;
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("direct-wasm-text");
        let (mut store, _, instance) = instantiate(&ws, source, backend, false);
        let memory = instance.get_memory(&store, "memory").unwrap();
        let offset = usize::try_from(memory.grow(&mut store, 1).unwrap() * 65_536).unwrap();
        let check = instance
            .get_typed_func::<i32, i32>(&store, "check")
            .unwrap();
        for bytes in [
            [0, 0x7f, 0xc2, 0x80],
            [0xdf, 0xbf, 1, 2],
            [0xe0, 0xa0, 0x80, 0],
            [0xed, 0x9f, 0xbf, 0],
            [0xf0, 0x90, 0x80, 0x80],
            [0xf4, 0x8f, 0xbf, 0xbf],
            [0xc0, 0x80, 0, 0],
            [0xe0, 0x9f, 0xbf, 0],
            [0xed, 0xa0, 0x80, 0],
            [0xf0, 0x8f, 0xbf, 0xbf],
            [0xf4, 0x90, 0x80, 0x80],
            [0, 0, 0, 0xc2],
            [0xf0, 0x90, 0x80, 0x7f],
            [0xf5, 0x80, 0x80, 0x80],
        ] {
            memory.write(&mut store, offset, &bytes).unwrap();
            let expected = if std::str::from_utf8(&bytes).is_ok() {
                i32::from(bytes[0])
            } else {
                -1
            };
            assert_eq!(
                check
                    .call(&mut store, i32::try_from(offset).unwrap())
                    .unwrap(),
                expected,
                "{bytes:?}"
            );
        }
        let prefix = instance
            .get_typed_func::<i32, i32>(&store, "prefix")
            .unwrap();
        for (n, expected) in [(0, 0), (1, -1), (2, -1), (3, -1), (4, 0xf0)] {
            assert_eq!(prefix.call(&mut store, n).unwrap(), expected);
        }
    }
}
#[test]
fn direct_wasm_dispatch_match_preserves_loop_targets() {
    let source = r"
export C fn step(code: i32) -> i32 {
    var sum: i32 = 0;
    var i = 0;
    while i < 4 {
        i += 1;
        dispatch match code {
            -3 => { sum += 1; continue; }
            -1 => { sum += 4; break; }
            0 => { sum += 10; }
            _ => { return -7; }
        }
        sum += 2;
    }
    return sum;
}
export C fn wide(code: u64) -> i32 {
    dispatch match code {
        4294967297 => return 6,
        _ => return -6,
    }
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-dispatch-match");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let step = instance.get_typed_func::<i32, i32>(&store, "step").unwrap();
        for (arg, result) in [(-3, 4), (-1, 4), (0, 48), (-2, -7), (i32::MAX, -7)] {
            assert_eq!(step.call(&mut store, arg).unwrap(), result);
        }
        let wide = instance.get_typed_func::<i64, i32>(&store, "wide").unwrap();
        assert_eq!(wide.call(&mut store, 4_294_967_297).unwrap(), 6);
        assert_eq!(wide.call(&mut store, 1).unwrap(), -6);
    }
}
#[test]
fn map_err_runs_only_for_the_error_arm_and_supports_void() {
    let source = r"
fn first(ok: bool) -> Result<void, void> {
    if ok { return Result.Ok(); }
    return Result.Err();
}
fn second(ok: bool) -> Result<i32, i32> {
    if ok { return Result.Ok(42); }
    return Result.Err(40);
}
fn from_void() -> i32 { return 42; }
fn to_void(code: i32) -> void {
    if code != 42 { intrinsic.num.assert_exact(u8, code + 256); }
}
fn add_two(code: i32) -> i32 { return code + 2; }
fn work(ok: bool) -> Result<i32, void> {
    try first(ok).map_err(from_void).map_err(to_void);
    return Result.Ok(try second(true).map_err(to_void));
}
export C fn exercise(choice: i32) -> i32 {
    const ok = choice != 0;
    match second(ok).map_err(add_two) {
        Result.Ok(value) => { if value != 42 || !ok { return 1; } }
        Result.Err(code) => { if code != 42 || ok { return 2; } }
    }
    match work(ok) {
        Result.Ok(value) => { if ok { return value; } }
        Result.Err => { if !ok { return 42; } }
    }
    return 3;
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-map-err");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let exercise = instance
            .get_typed_func::<i32, i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, 1).unwrap(), 42);
        assert_eq!(exercise.call(&mut store, 0).unwrap(), 42);
    }
}
