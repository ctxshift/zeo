import { wasmFunction, wasmEqual, invoke, wasmResult, memoryExport } from "../core-wasm.ts";
import { instantiateCore } from "../wasm-support.ts";
import { isUtf8 } from "node:buffer";
import { read } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    direct_wasm_reads_a_matched_optional_reference_parameter(context) {
        const source = `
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
`;
        for (const checks of [true, false]) {
            const workspace = context.workspace();
            const [, instance] = instantiateCore(context, workspace, source, "direct-wasm", checks);
            const observed = wasmFunction(instance, "observed", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(observed, 0)), -1);
            wasmEqual(wasmResult(invoke(observed, 42)), 42);
        }
    },
    direct_wasm_returns_and_matches_aligned_enum_payloads(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const observed = wasmFunction(instance, "observed", ["i32"], ["i32"]);
            for (const [which, expected] of [
                [-2, -62],
                [0, 2],
                [1, 42],
            ]) {
                wasmEqual(wasmResult(invoke(observed, which)), expected);
            }
        }
    },
    direct_wasm_runs_cleanup_for_the_returned_tag(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const workspace = context.workspace();
            const [, instance] = instantiateCore(context, workspace, source, backend, true);
            const observed = wasmFunction(instance, "observed", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(observed, 0)), 1100);
            wasmEqual(wasmResult(invoke(observed, 7)), 107);
        }
    },
    direct_wasm_copies_aggregate_expression_tails_before_cleanup(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const workspace = context.workspace();
            const [, instance] = instantiateCore(context, workspace, source, backend, true);
            const observed = wasmFunction(instance, "observed", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(observed, 1)), 479);
            wasmEqual(wasmResult(invoke(observed, 0)), 444);
        }
    },
    direct_wasm_initializes_empty_aggregate_storage(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const workspace = context.workspace();
            const [, instance] = instantiateCore(context, workspace, source, backend, true);
            const mem = memoryExport(instance, "memory");
            new Uint8Array(mem.buffer).fill(0x55);
            const write_empty = wasmFunction(instance, "write_empty", ["i32", "i32", "i32", "i32"], []);
            wasmResult(invoke(write_empty, 256, 257, 258, 259));
            wasmEqual(Array.from(new Uint8Array(mem.buffer, 256, 4)), [0, 0, 0, 0x56]);
        }
    },
    direct_wasm_validates_utf8_arrays_and_slices(context) {
        const source = `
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
    const bytes = b"\\xF0\\x9F\\x98\\x80";
    return match intrinsic.text.validate(intrinsic.mem.subslice(bytes, 0, n)) {
        Result.Ok(text) => verify(text), Result.Err(_) => -1,
    };
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, false);
            const memory = memoryExport(instance, "memory");
            const offset = Number(memory.grow(1) * 65_536);
            const check = wasmFunction(instance, "check", ["i32"], ["i32"]);
            for (const bytes of [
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
            ]) {
                new Uint8Array(memory.buffer).set(bytes, Number(offset));
                const expected = isUtf8(Uint8Array.from(bytes)) ? Number(bytes[0]) : -1;
                wasmEqual(wasmResult(invoke(check, Number(offset))), expected, `${JSON.stringify(bytes)}`);
            }
            const prefix = wasmFunction(instance, "prefix", ["i32"], ["i32"]);
            for (const [n, expected] of [
                [0, 0],
                [1, -1],
                [2, -1],
                [3, -1],
                [4, 0xf0],
            ]) {
                wasmEqual(wasmResult(invoke(prefix, n)), expected);
            }
        }
    },
    direct_wasm_dispatch_match_preserves_loop_targets(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const step = wasmFunction(instance, "step", ["i32"], ["i32"]);
            for (const [arg, result] of [
                [-3, 4],
                [-1, 4],
                [0, 48],
                [-2, -7],
                [2147483647, -7],
            ]) {
                wasmEqual(wasmResult(invoke(step, arg)), result);
            }
            const wide = wasmFunction(instance, "wide", ["i64"], ["i32"]);
            wasmEqual(wasmResult(invoke(wide, 4_294_967_297)), 6);
            wasmEqual(wasmResult(invoke(wide, 1)), -6);
        }
    },
    map_err_runs_only_for_the_error_arm_and_supports_void(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const exercise = wasmFunction(instance, "exercise", ["i32"], ["i32"]);
            wasmEqual(wasmResult(invoke(exercise, 1)), 42);
            wasmEqual(wasmResult(invoke(exercise, 0)), 42);
        }
    },
};
