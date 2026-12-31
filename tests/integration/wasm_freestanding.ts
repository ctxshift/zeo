import assert from "node:assert/strict";
import {
    wasmFunction,
    wasmEqual,
    invoke,
    wasmResult,
    memoryExport,
    coreModule,
    growMemory64,
} from "./core-wasm.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { read, write, succeed, reject, root, type Context } from "./support.ts";
import { checkFma, floatBits, floatValue, nativeFma, randomBits } from "./fma-oracle.ts";
import { runListener } from "./listeners.ts";
import { wasmText, type Workspace } from "./wasm-support.ts";
import type { Suite } from "./run.ts";

const CORE_HEADER = Buffer.from([0, 97, 115, 109, 1, 0, 0, 0]);
const platforms = ["wasm32-freestanding", "wasm64-freestanding"] as const;

function instantiateFreestanding(
    context: Context,
    workspace: Workspace,
    source: string,
    platform: string,
    profile: string,
    floatMode: string,
    runtimeChecks: string,
): WebAssembly.Instance {
    const path = workspace.path(`${platform}-${profile}-${floatMode}-${runtimeChecks}.wasm`);
    const build = context.zeo([
        "build",
        source,
        "--platform",
        platform,
        "--kind",
        "shared-library",
        "--profile",
        profile,
        "--float-mode",
        floatMode,
        "--runtime-checks",
        runtimeChecks,
        "-o",
        path,
    ]);
    succeed(build);
    const module = coreModule(path);
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    const instance = new WebAssembly.Instance(module);
    const memory = memoryExport(instance, "memory");
    if (platform === "wasm64-freestanding") growMemory64(memory, 0n);
    else assert.equal(typeof memory.grow(0), "number");
    return instance;
}

function fmaSamples(): Parameters<typeof nativeFma>[1] {
    const samples: Parameters<typeof nativeFma>[1] = [];
    for (const format of [32, 64] as const) {
        const record = (a: number, b: number, c: number) => {
            samples.push({
                format,
                input: [floatBits(format, a), floatBits(format, b), floatBits(format, c)],
            });
        };
        const single = format === 32;
        const tiny = floatValue(format, 1n);
        const normalBits = 1n << (single ? 23n : 52n);
        const normal = floatValue(format, normalBits);
        const largestSubnormal = floatValue(format, normalBits - 1n);
        const max = floatValue(format, single ? 0x7f7f_ffffn : 0x7fef_ffff_ffff_ffffn);
        const epsilon = single ? 2 ** -23 : 2 ** -52;
        const halfUlp = epsilon / 2;
        const overflowHalfUlp = (max - floatValue(format, floatBits(format, max) - 1n)) / 2;
        const belowOverflowHalfUlp = floatValue(format, floatBits(format, overflowHalfUlp) - 1n);
        const special = [
            0,
            -0,
            1,
            -1,
            tiny,
            -tiny,
            normal,
            largestSubnormal,
            max,
            -max,
            Infinity,
            -Infinity,
            NaN,
        ].map((value) => floatBits(format, value));
        special.push(floatBits(format, Infinity) | 1n);
        for (const a of special) {
            for (const b of special) {
                for (const c of special) samples.push({ format, input: [a, b, c] });
            }
        }
        for (const [a, b, c] of [
            [1 + epsilon, 1 - epsilon, -1],
            [1.5, 2, -3],
            [1, halfUlp, 1],
            [1, 3 * halfUlp, 1],
            [1 + epsilon, halfUlp, 1],
            [1 - halfUlp, halfUlp, 1],
            [1.5, 1 + epsilon, tiny],
            [1.5, 1 + epsilon, -tiny],
            [tiny, 0.5, 0],
            [-tiny, 0.5, 0],
            [tiny, 1.5, 0],
            [tiny, 0.5, largestSubnormal],
            [tiny, 0.5 - halfUlp, largestSubnormal],
            [normal, 0.5, 0],
            [1, max, belowOverflowHalfUlp],
            [1, max, overflowHalfUlp],
            [max, 2, -max],
            [max, 2, -Infinity],
            [-max, 2, Infinity],
        ])
            record(a, b, c);
        const next = randomBits(0x9e37_79b9_7f4a_7c15n);
        const random = () => BigInt.asUintN(format, next());
        for (let i = 0; i < 10_000; i++) samples.push({ format, input: [random(), random(), random()] });
    }
    return samples;
}

export const cases: Suite = {
    freestanding_wasm_fma_matches_native_single_rounding(context) {
        const workspace = context.workspace();
        const source = workspace.source(`use intrinsic;
export C fn fused32(x: f32, y: f32, z: f32) -> f32 { return intrinsic.num.fma(x, y, z); }
export C fn fused64(x: f64, y: f64, z: f64) -> f64 { return intrinsic.num.fma(x, y, z); }
`);
        const expected = nativeFma(context, fmaSamples());
        for (const platform of platforms) {
            for (const [profile, floatMode] of [
                ["debug", "strict"],
                ["shipping", "fast"],
            ]) {
                for (const checks of ["on", "off"]) {
                    const instance = instantiateFreestanding(
                        context,
                        workspace,
                        source,
                        platform,
                        profile,
                        floatMode,
                        checks,
                    );
                    checkFma(
                        instance,
                        { 32: "fused32", 64: "fused64" },
                        expected,
                        true,
                        `${platform} ${profile} ${floatMode} checks ${checks}`,
                    );
                }
            }
        }
    },
    freestanding_wasm_builds_core_module_with_exports_and_imports(context) {
        const workspace = context.workspace();
        const source = workspace.source(`extern C fn host_add(x: i32) -> i32;
export C fn compute(a: i32, b: i32) -> i32 {
    unsafe {
        return host_add(a + b);
    }
}
`);
        for (const platform of platforms) {
            const output = workspace.path(`${platform}.wasm`);
            succeed(
                context.zeo([
                    "build",
                    source,
                    "--platform",
                    platform,
                    "--kind",
                    "shared-library",
                    "-o",
                    output,
                ]),
            );
            assert.ok(readFileSync(output).subarray(0, 8).equals(CORE_HEADER), platform);
            const wat = wasmText(context, output);
            assert.match(wat, /\(import "env" "host_add"/);
            assert.match(wat, /\(export "compute"/);
        }
    },
    freestanding_wasm64_executes_cpu_engine_primitives(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
        use intrinsic;

        repr(C) struct Cpu {
            word: u64,
            registers: [u64; 2],
        }

        fn step(cpu: RawPtr<Cpu>, index: usize, value: u64, count: u32) -> u64 {
            dispatch match count {
                0 => {
                    unsafe { return (*cpu).registers[index]; }
                }
                1 => {
                    unsafe {
                        (*cpu).word = intrinsic.num.wrapping_add((*cpu).word, value);
                        const previous = (*cpu).registers[index];
                        const doubled = intrinsic.num.wrapping_mul(previous, 2);
                        (*cpu).registers[index] = intrinsic.num.wrapping_sub(doubled, (*cpu).word);
                    }
                    tail return step(cpu, index, value, 0);
                }
                _ => { return 0; }
            }
        }

        export C fn execute(cpu: RawPtr<Cpu>, index: usize, value: u64) -> u64 {
            tail return step(cpu, index, value, 1);
        }

        export C fn bitops(one: u64, zero: u64, amount: u32) -> bool {
            const high = intrinsic.num.rotate_right(one, amount);
            return intrinsic.num.leading_zeros(zero) == 64
                && intrinsic.num.leading_zeros(one) == 63
                && intrinsic.num.trailing_zeros(high) == 63
                && intrinsic.num.count_ones(high | one) == 2
                && intrinsic.num.byte_swap(one) == 72057594037927936
                && intrinsic.num.rotate_left(high, amount) == one
                && intrinsic.num.wrapping_shl(one, 63) == high
                && intrinsic.num.wrapping_shr(high, 63) == one;
        }

        export C fn unsigned_product(index: u64, amount: u32) -> u64 {
            const limb = intrinsic.num.assert_exact(u128, index);
            const magnitude = (limb << 64) | limb;
            const product = intrinsic.num.wrapping_mul(magnitude, magnitude);
            return intrinsic.num.truncate(u64, product >> amount);
        }

        export C fn signed_product(index: i64, amount: u32) -> i64 {
            const limb = intrinsic.num.assert_exact(i128, index);
            const magnitude = (limb << 64) | limb;
            const product = intrinsic.num.wrapping_mul(magnitude, -3);
            return intrinsic.num.truncate(i64, product >> amount);
        }
        `);
        for (const runtime_checks of ["on", "off"]) {
            const instance = instantiateFreestanding(
                context,
                workspace,
                source,
                "wasm64-freestanding",
                "debug",
                "strict",
                runtime_checks,
            );
            const memory = memoryExport(instance, "memory");
            const address = memory.buffer.byteLength;
            growMemory64(memory, 1n);
            const data = new DataView(memory.buffer, address, 24);
            for (const [index, value] of [0xffff_ffff_ffff_ffffn, 7n, 21n].entries()) {
                data.setBigUint64(index * 8, value, true);
            }
            const execute = wasmFunction(instance, "execute", ["u64", "u64", "u64"], ["u64"]);
            wasmEqual(wasmResult(invoke(execute, address, 1, 1)), 42, `checks ${runtime_checks}`);
            assert.deepEqual(
                [0, 8, 16].map((offset) => data.getBigUint64(offset, true)),
                [0n, 7n, 42n],
                runtime_checks,
            );
            const bitops = wasmFunction(instance, "bitops", ["u64", "u64", "u32"], ["i32"]);
            wasmEqual(wasmResult(invoke(bitops, 1, 0, 1)), 1);
            const unsigned_product = wasmFunction(instance, "unsigned_product", ["u64", "u32"], ["u64"]);
            wasmEqual(wasmResult(invoke(unsigned_product, 3, 64)), 18);
            const signed_product = wasmFunction(instance, "signed_product", ["i64", "u32"], ["i64"]);
            wasmEqual(wasmResult(invoke(signed_product, 3, 64)), -10);
        }
    },
    freestanding_wasm_emit_c_maps_exports_imports_and_pointer_width(context) {
        const directory = context.workspace().directory;
        const source = join(directory, "core.zeo");
        write(
            source,
            `extern C fn host_log(code: i32) -> i32;
export C fn add_and_log(a: i32, b: i32) -> i32 {
    const sum = a + b;
    unsafe {
        return host_log(sum);
    }
}
`,
        );
        const out32 = join(directory, "core32.c");
        const emit32 = context.zeo([
            "emit-c",
            source,
            "-o",
            out32,
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ]);
        succeed(emit32);
        const c32 = read(out32);
        assert.ok(c32.includes('__attribute__((visibility("default")))'), `${c32}`);
        assert.ok(c32.includes("ZEO_EXPORT int32_t add_and_log("), `${c32}`);
        assert.ok(c32.includes("int32_t host_log("), `${c32}`);
        assert.ok(c32.includes("#define memcpy __builtin_memcpy"), `${c32}`);
        const out64 = join(directory, "core64.c");
        const emit64 = context.zeo([
            "emit-c",
            source,
            "-o",
            out64,
            "--platform",
            "wasm64-freestanding",
            "--kind",
            "shared-library",
        ]);
        succeed(emit64);
        const c64 = read(out64);
        assert.ok(c64.includes("ZEO_EXPORT int32_t add_and_log("), `${c64}`);
    },
    freestanding_wasm_cli_rejects_invalid_pointer_bits_and_static_library(context) {
        const directory = context.workspace().directory;
        const source = join(directory, "mod.zeo");
        write(
            source,
            `export C fn ping() -> i32 { return 7; }
`,
        );
        const bad_kind = context.zeo([
            "emit-c",
            source,
            "-o",
            join(directory, "out.c"),
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "static-library",
        ]);
        reject(bad_kind);
        assert.ok(
            bad_kind.stderr.includes("must use kind = 'executable' or 'shared-library'"),
            `${bad_kind.stderr}`,
        );
        const bad_bits32 = context.zeo([
            "emit-c",
            source,
            "-o",
            join(directory, "out.c"),
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
            "--target-pointer-bits",
            "64",
        ]);
        reject(bad_bits32);
        assert.ok(
            bad_bits32.stderr.includes("wasm32-freestanding requires 32-bit pointers"),
            `${bad_bits32.stderr}`,
        );
        const bad_bits64 = context.zeo([
            "emit-c",
            source,
            "-o",
            join(directory, "out.c"),
            "--platform",
            "wasm64-freestanding",
            "--kind",
            "shared-library",
            "--target-pointer-bits",
            "32",
        ]);
        reject(bad_bits64);
        assert.ok(
            bad_bits64.stderr.includes("wasm64-freestanding requires 64-bit pointers"),
            `${bad_bits64.stderr}`,
        );
    },
    freestanding_wasm_elides_atomics_without_fences(context) {
        const directory = context.workspace().directory;
        const source = join(directory, "atomics.zeo");
        write(
            source,
            `
        use intrinsic;
        struct Counters {
            a32: AtomicI32,
            ausize: AtomicUsize,
            a64: AtomicI64,
            au64: AtomicU64,
        }
        export C fn step(delta: i32) -> i32 {
            const c = Counters {
                a32: intrinsic.atomic.i32(10),
                ausize: intrinsic.atomic.usize(20),
                a64: intrinsic.atomic.i64(30),
                au64: intrinsic.atomic.u64(40),
            };
            const prev = intrinsic.atomic.wrapping_fetch_add(&c.a32, delta, Ordering.SeqCst);
            intrinsic.atomic.store(&c.ausize, 25, Ordering.Release);
            _ = intrinsic.atomic.compare_exchange(&c.a64, 30, 35, Ordering.AcqRel, Ordering.Acquire);
            _ = intrinsic.atomic.compare_exchange_weak(&c.au64, 40, 45, Ordering.SeqCst, Ordering.Relaxed);
            return prev + intrinsic.atomic.load(&c.a32, Ordering.Acquire);
        }
        `,
        );
        for (const [platform, c_name, wasm_name] of [
            ["wasm32-freestanding", "atomics32.c", "atomics32.wasm"],
            ["wasm64-freestanding", "atomics64.c", "atomics64.wasm"],
        ]) {
            const out_c = join(directory, c_name);
            const emit = context.zeo([
                "emit-c",
                source,
                "-o",
                out_c,
                "--platform",
                platform,
                "--kind",
                "shared-library",
            ]);
            succeed(emit);
            const c = read(out_c);
            assert.ok(c.includes("#define ZEO_SINGLE_THREADED 1"), `${c}`);
            assert.ok(!c.includes("__atomic") && !c.includes("_Interlocked"), `${c}`);
            const out_wasm = join(directory, wasm_name);
            const built = context.zeo([
                "build",
                source,
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "-o",
                out_wasm,
            ]);
            succeed(built);
            const bytes = readFileSync(out_wasm);
            assert.ok(bytes.subarray(0, 8).equals(CORE_HEADER), out_wasm);
        }
    },
    freestanding_wasm_heap_allocator_and_vector_storage(context) {
        const directory = context.workspace().directory;
        const source = join(directory, "heap.zeo");
        write(
            source,
            `
        use intrinsic;
        fn test_buffer_heap() -> Result<i32, AllocError> {
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var first = try intrinsic.mem.allocate_heap(&heap, 4, 7);
            var second = intrinsic.mem.allocate_heap_or_panic(&heap, 80000, 9);
            match intrinsic.mem.resize(&mut first, 128, 4) {
                Result.Ok => {}
                Result.Err(_) => {
                    intrinsic.mem.release(move first);
                    intrinsic.mem.release(move second);
                    return Result.Ok(2);
                }
            }
            const left = intrinsic.mem.slice(&first);
            const right = intrinsic.mem.slice(&second);
            if intrinsic.mem.len(left) != 128 || left[0] != 7 || left[127] != 4 || intrinsic.mem.len(right) != 80000 || right[79999] != 9 {
                intrinsic.mem.release(move first);
                intrinsic.mem.release(move second);
                return Result.Ok(3);
            }
            intrinsic.mem.release(move first);
            intrinsic.mem.release(move second);
            var third = intrinsic.mem.allocate_heap_or_panic(&heap, 32, 5);
            const third_slice = intrinsic.mem.slice(&third);
            const ok = intrinsic.mem.len(third_slice) == 32 && third_slice[0] == 5 && third_slice[31] == 5;
            intrinsic.mem.release(move third);
            if !ok { return Result.Ok(4); }
            return Result.Ok(0);
        }

        fn test_vector_storage() -> Result<i32, AllocError> {
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var values = try intrinsic.storage.heap(i32, &heap, 1);
            defer intrinsic.storage.end(move values);
            match intrinsic.storage.push(&mut values, 20) {
                Result.Ok => {}
                Result.Err(value) => { return Result.Ok(value); }
            }
            try intrinsic.storage.grow(&mut values, 3);
            match intrinsic.storage.push(&mut values, 22) {
                Result.Ok => {}
                Result.Err(value) => { return Result.Ok(value); }
            }
            if intrinsic.storage.len(&values) != 2 || intrinsic.storage.capacity(&values) != 3 {
                return Result.Ok(1);
            }
            const first = intrinsic.storage.get(&values, 0);
            if *first != 20 { return Result.Ok(2); }
            var sum = 0;
            match intrinsic.storage.pop(&mut values) {
                Option.Some(v) => { sum = sum + v; }
                Option.None => { return Result.Ok(3); }
            }
            match intrinsic.storage.pop(&mut values) {
                Option.Some(v) => { sum = sum + v; }
                Option.None => { return Result.Ok(4); }
            }
            return Result.Ok(sum);
        }

        export C fn run_heap_checks() -> i32 {
            match test_buffer_heap() {
                Result.Ok(buf_status) => {
                    if buf_status != 0 { return buf_status; }
                }
                Result.Err(_) => { return 98; }
            }
            match test_vector_storage() {
                Result.Ok(v) => { return v; }
                Result.Err(_) => { return 99; }
            }
        }
        `,
        );
        const runtime = context.wasmTool("runtime");
        for (const [platform, c_name, wasm_name] of [
            ["wasm32-freestanding", "heap32.c", "heap32.wasm"],
            ["wasm64-freestanding", "heap64.c", "heap64.wasm"],
        ]) {
            const out_c = join(directory, c_name);
            const emit = context.zeo([
                "emit-c",
                source,
                "-o",
                out_c,
                "--platform",
                platform,
                "--kind",
                "shared-library",
            ]);
            succeed(emit);
            const c = read(out_c);
            assert.ok(c.includes("__builtin_wasm_memory_grow"), `${c}`);
            assert.ok(c.includes("zeo_heap_alloc"), `${c}`);
            const out_wasm = join(directory, wasm_name);
            const built = context.zeo([
                "build",
                source,
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "-o",
                out_wasm,
            ]);
            succeed(built);
            const bytes = readFileSync(out_wasm);
            assert.ok(bytes.subarray(0, 8).equals(CORE_HEADER), out_wasm);
            if (platform === "wasm32-freestanding") {
                const run = context.exec(runtime, ["run", "--invoke", "run_heap_checks", out_wasm]);
                succeed(run);
                const stdout = run.stdout;
                wasmEqual(stdout.trim(), "42", `unexpected output: ${stdout}`);
            }
        }
    },
    comptime_if_shares_one_source_between_host_and_freestanding_wasm(context) {
        const directory = context.workspace().directory;
        const source = join(directory, "shared.zeo");
        const existing = join(directory, "probe.txt");
        write(existing, "ok");
        const existing_str = existing.replaceAll("\\", "/");
        const shared_src = `use intrinsic;

fn host_probe(path: Text) -> i32 {
    comptime if intrinsic.comptime.is_host() {
        if intrinsic.fs.exists(path) {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(listener) => {
                    const port = intrinsic.net.listener_port(&listener);
                    intrinsic.net.close_listener(move listener);
                    if port != 0 {
                        return 42;
                    }
                }
                Result.Err(_) => {}
            }
        }
        return 1;
    } else {
        return 42;
    }
}

fn generic_target<T: Copy>(x: T) -> i32 {
    comptime if intrinsic.comptime.is_wasm() {
        _ = x;
        return 42;
    } else {
        _ = x;
        if intrinsic.fs.exists("${existing_str}") {
            return 42;
        }
        return 2;
    }
}

export C fn shared_entry() -> i32 {
    const g = generic_target::<i32>(1);
    const p = comptime if intrinsic.comptime.is_wasm() {
        42
    } else if intrinsic.comptime.is_host() {
        host_probe("${existing_str}")
    } else {
        0
    };
    if g == 42 && p == 42 {
        return 42;
    }
    return 1;
}

fn main() -> i32 {
    return shared_entry();
}
`;
        write(source, shared_src);
        const host_exe = join(directory, process.platform === "win32" ? "shared_host.exe" : "shared_host");
        const host_build = context.zeo(["build", source, "-o", host_exe]);
        succeed(host_build);
        assert.equal(runListener(context, host_exe, "tcp").status, 42);
        const runtime = context.wasmTool("runtime");
        for (const [platform, c_name, wasm_name] of [
            ["wasm32-freestanding", "shared32.c", "shared32.wasm"],
            ["wasm64-freestanding", "shared64.c", "shared64.wasm"],
        ]) {
            const out_c = join(directory, c_name);
            const emit = context.zeo([
                "emit-c",
                source,
                "-o",
                out_c,
                "--platform",
                platform,
                "--kind",
                "shared-library",
            ]);
            succeed(emit);
            const c = read(out_c);
            assert.ok(c.includes("ZEO_EXPORT int32_t shared_entry("), `${c}`);
            assert.ok(!c.includes("zeo_net_bind"), `host net code leaked to ${platform}: ${c}`);
            assert.ok(!c.includes("zeo_fs_exists"), `host fs code leaked to ${platform}: ${c}`);
            const out_wasm = join(directory, wasm_name);
            const built = context.zeo([
                "build",
                source,
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "-o",
                out_wasm,
            ]);
            succeed(built);
            const bytes = readFileSync(out_wasm);
            assert.ok(bytes.subarray(0, 8).equals(CORE_HEADER), out_wasm);
            if (platform === "wasm32-freestanding") {
                const run = context.exec(runtime, ["run", "--invoke", "shared_entry", out_wasm]);
                succeed(run);
                const stdout = run.stdout;
                wasmEqual(stdout.trim(), "42", `unexpected output: ${stdout}`);
            }
        }
    },
    freestanding_wasm_supports_typed_sync_locks_and_arc(context) {
        const directory = context.workspace().directory;
        const source = join(directory, "sync_wasm.zeo");
        write(
            source,
            `
        use intrinsic;
        struct Shared {
            mu: Mutex<i32>,
            rw: RwLock<i32>,
        }
        fn drop_shared(a: Arc<Shared>) -> void {
            match intrinsic.sync.arc_release(move a) {
                Option.Some(owned) => {
                    intrinsic.sync.destroy(move owned.mu);
                    intrinsic.sync.destroy(move owned.rw);
                }
                Option.None => {}
            }
        }
        export C fn run_sync_checks() -> i32 {
            const arc_val: Arc<Shared> = intrinsic.sync.arc(Shared {
                mu: intrinsic.sync.mutex(10),
                rw: intrinsic.sync.rwlock(12),
            });
            const clone_val = intrinsic.sync.arc_clone(&arc_val);
            if intrinsic.sync.arc_count(&arc_val) != 2 {
                drop_shared(move clone_val);
                drop_shared(move arc_val);
                return 1;
            }
            {
                const s = intrinsic.sync.arc_get(&arc_val);
                var g = intrinsic.sync.lock(&(*s).mu);
                var contended = false;
                match intrinsic.sync.try_lock(&(*s).mu) {
                    Option.Some(extra) => {
                        intrinsic.sync.unlock(move extra);
                        contended = true;
                    }
                    Option.None => {}
                }
                if contended {
                    intrinsic.sync.unlock(move g);
                    drop_shared(move clone_val);
                    drop_shared(move arc_val);
                    return 2;
                }
                *intrinsic.sync.guard_get_mut(&mut g) = 30;
                intrinsic.sync.unlock(move g);
            }
            {
                const s = intrinsic.sync.arc_get(&arc_val);
                const rg = intrinsic.sync.read_lock(&(*s).rw);
                const bad_rw = *intrinsic.sync.guard_get(&rg) != 12;
                intrinsic.sync.unlock(move rg);
                if bad_rw {
                    drop_shared(move clone_val);
                    drop_shared(move arc_val);
                    return 3;
                }
            }
            match intrinsic.sync.arc_release(move clone_val) {
                Option.Some(early) => {
                    intrinsic.sync.destroy(move early.mu);
                    intrinsic.sync.destroy(move early.rw);
                    drop_shared(move arc_val);
                    return 4;
                }
                Option.None => {}
            }
            match intrinsic.sync.arc_release(move arc_val) {
                Option.Some(owned) => {
                    const mval = intrinsic.sync.into_inner(move owned.mu);
                    const rval = intrinsic.sync.into_inner(move owned.rw);
                    return mval + rval;
                }
                Option.None => { return 5; }
            }
        }
        `,
        );
        const runtime = context.wasmTool("runtime");
        for (const [platform, c_name, wasm_name] of [
            ["wasm32-freestanding", "sync32.c", "sync32.wasm"],
            ["wasm64-freestanding", "sync64.c", "sync64.wasm"],
        ]) {
            const out_c = join(directory, c_name);
            const emit = context.zeo([
                "emit-c",
                source,
                "-o",
                out_c,
                "--platform",
                platform,
                "--kind",
                "shared-library",
            ]);
            succeed(emit);
            const c = read(out_c);
            assert.ok(c.includes("#define ZEO_SINGLE_THREADED 1"), `${c}`);
            assert.ok(c.includes("zeo_heap_alloc"), `${c}`);
            assert.ok(!c.includes("__atomic") && !c.includes("_Interlocked"), `${c}`);
            const out_wasm = join(directory, wasm_name);
            const built = context.zeo([
                "build",
                source,
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "-o",
                out_wasm,
            ]);
            succeed(built);
            const bytes = readFileSync(out_wasm);
            assert.ok(bytes.subarray(0, 8).equals(CORE_HEADER), out_wasm);
            if (platform === "wasm32-freestanding") {
                const run = context.exec(runtime, ["run", "--invoke", "run_sync_checks", out_wasm]);
                succeed(run);
                const stdout = run.stdout;
                wasmEqual(stdout.trim(), "42", `unexpected output: ${stdout}`);
            }
        }
    },
    freestanding_wasm32_and_wasm64_execute_raw_ptr_and_heap_in_node(context) {
        const ws = context.workspace();
        const source = ws.source(
            read(join(root, "tests/fixtures/byte_search.zeo")) +
                read(join(root, "tests/fixtures/text_search.zeo")) +
                String.raw`
        use intrinsic;

        export C fn ptr_bits() -> i32 {
            return intrinsic.comptime.pointer_bits();
        }

        export C fn sum_raw(ptr: RawPtr<i64>, count: usize) -> i64 {
            var total: i64 = 0;
            var i: usize = 0;
            unsafe {
                while i < count {
                    total = total + ptr[i];
                    i = i + 1;
                }
            }
            return total;
        }

        export C fn heap_sum(n: usize) -> i64 {
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var buf = intrinsic.mem.allocate_heap_or_panic(&heap, n, 3);
            defer intrinsic.mem.release(move buf);
            const s = intrinsic.mem.slice(&buf);
            var total: i64 = 0;
            var i: usize = 0;
            while i < intrinsic.mem.len(s) {
                total = total + intrinsic.num.assert_exact(i64, s[i]);
                i = i + 1;
            }
            return total;
        }
        `,
        );
        for (const [platform, bits] of [
            ["wasm32-freestanding", 32],
            ["wasm64-freestanding", 64],
        ] as const) {
            const output = ws.path(`exec${bits}.wasm`);
            succeed(
                context.zeo([
                    "build",
                    source,
                    "--platform",
                    platform,
                    "--kind",
                    "shared-library",
                    "--profile",
                    "shipping",
                    "-o",
                    output,
                ]),
            );
            const instance = new WebAssembly.Instance(coreModule(output));
            assert.equal(wasmFunction(instance, "ptr_bits", [], ["i32"])(), bits);
            assert.equal(wasmFunction(instance, "probe_bytes", ["i32"], ["i32"])(97), 42);
            assert.equal(wasmFunction(instance, "probe_text", ["i32"], ["i32"])(169), 42);
            const memory = memoryExport(instance, "memory");
            const page = memory.buffer.byteLength;
            if (bits === 64) growMemory64(memory, 1n);
            else memory.grow(1);
            const data = new DataView(memory.buffer, page, 32);
            for (const [i, value] of [10n, 20n, 30n, -18n].entries()) data.setBigInt64(i * 8, value, true);
            const addressType = bits === 64 ? "i64" : "i32";
            const sum = wasmFunction(instance, "sum_raw", [addressType, addressType], ["i64"]);
            const heap = wasmFunction(instance, "heap_sum", [addressType], ["i64"]);
            assert.equal(sum(page, 4), 42n);
            assert.equal(heap(14), 42n);
        }
    },
};
