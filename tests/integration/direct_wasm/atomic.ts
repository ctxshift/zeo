import assert from "node:assert/strict";
import { existsSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { wasmFunction, wasmEqual, invoke, wasmResult } from "../core-wasm.ts";
import { compileCore, exportedBody, instantiateCore, validateWasm, wasmText } from "../wasm-support.ts";
import { succeed } from "../support.ts";
import { coreModule } from "../core-wasm.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    direct_wasm_single_threaded_atomic_operations(context) {
        const source = `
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
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            const step = wasmFunction(instance, "step", [], ["i32"]);
            wasmEqual(wasmResult(invoke(step)), 42);
        }
    },
    direct_wasm_static_spinlock_bss_operations_and_zero_shadow_stack(context) {
        const source = String.raw`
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
`;
        const trapSource = String.raw`
use intrinsic;
static LOCK: SpinLock<u32> = intrinsic.sync.spinlock(0);
export C fn reenter() -> i32 {
    const g1 = intrinsic.sync.lock(&LOCK);
    const g2 = intrinsic.sync.lock(&LOCK);
    intrinsic.sync.unlock(move g2);
    intrinsic.sync.unlock(move g1);
    return 0;
}
`;
        for (const backend of ["direct-wasm", "c"]) {
            const ws = context.workspace();
            const [, instance] = instantiateCore(context, ws, source, backend, true);
            if (backend === "direct-wasm") {
                const path = ws.path("output.wasm");
                assert.ok(statSync(path).size < 8192, "64 KiB zero SpinLock must not carry a data payload");
                validateWasm(context, path);
                assert.doesNotMatch(
                    exportedBody(wasmText(context, path), "hot_step"),
                    /\bglobal\.(get|set)\b/,
                );
            }
            assert.equal(wasmFunction(instance, "exercise", [], ["i32"])(), 42);
            const [, trapInstance] = instantiateCore(context, context.workspace(), trapSource, backend, true);
            assert.throws(
                () => wasmFunction(trapInstance, "reenter", [], ["i32"])(),
                WebAssembly.RuntimeError,
            );
        }
        const ws = context.workspace();
        ws.write("input.zeo", source);
        succeed(compileCore(context, ws, "wasm64-freestanding", "direct-wasm", true, ["-o", "output.wasm"]));
        const path = ws.path("output.wasm");
        validateWasm(context, path);
        assert.doesNotMatch(exportedBody(wasmText(context, path), "hot_step"), /\bglobal\.(get|set)\b/);
        assert.equal(wasmFunction(new WebAssembly.Instance(coreModule(path)), "exercise", [], ["i32"])(), 42);
    },
    direct_wasm_object_spinlock_bss_links_to_o1_wasm(context) {
        const sdk = context.wasmTool("sdk");
        const runtime = context.wasmTool("runtime");
        const linker = join(dirname(sdk), process.platform === "win32" ? "wasm-ld.exe" : "wasm-ld");
        assert.ok(existsSync(linker), `missing wasm-ld next to ${sdk}`);
        for (const [platform, wide] of [
            ["wasm32-freestanding", false],
            ["wasm64-freestanding", true],
        ] as const) {
            const workspace = context.workspace();
            const sizes: number[] = [];
            for (const [name, size] of [
                ["small", 64],
                ["large", 65536],
            ] as const) {
                workspace.write(
                    "input.zeo",
                    `
use intrinsic;
static BUF: SpinLock<[u8; ${size}]> = intrinsic.sync.spinlock([0; ${size}]);
static SENTINEL: AtomicU32 = intrinsic.atomic.u32(42);
export C fn probe() -> i32 {
    var g = intrinsic.sync.lock(&BUF);
    const buf = intrinsic.sync.guard_get_mut(&mut g);
    (*buf)[${size - 1}] = 7;
    const byte = (*buf)[${size - 1}];
    const sentinel = intrinsic.atomic.load(&SENTINEL);
    intrinsic.sync.unlock(move g);
    if byte == 7 && sentinel == 42 { return 42; }
    return 1;
}
`,
                );
                const object = workspace.path(`${name}.o`);
                const module = workspace.path(`${name}.wasm`);
                succeed(
                    compileCore(context, workspace, platform, "direct-wasm", true, [
                        "--emit-object",
                        "-o",
                        object,
                    ]),
                );
                const architecture = wide ? ["-mwasm64"] : [];
                succeed(
                    context.exec(linker, [
                        ...architecture,
                        "--no-entry",
                        "--export=probe",
                        "--shared-memory",
                        "--max-memory=67108864",
                        object,
                        "-o",
                        module,
                    ]),
                );
                validateWasm(context, module);
                sizes.push(statSync(module).size);
            }
            assert.ok(sizes[1] < 8192, `${platform} linked 64 KiB BSS: ${sizes[1]} bytes`);
            assert.ok(Math.abs(sizes[1] - sizes[0]) < 128, `${platform} linked BSS sizes: ${sizes}`);
            const architecture = wide ? ["-W", "memory64=y"] : [];
            const output = context.exec(runtime, [
                "run",
                "-W",
                "threads=y",
                "-W",
                "shared-memory=y",
                ...architecture,
                "--invoke",
                "probe",
                workspace.path("large.wasm"),
            ]);
            succeed(output);
            assert.equal(output.stdout.trim().split(/\r?\n/).at(-1)?.trim(), "42");
        }
    },
};
