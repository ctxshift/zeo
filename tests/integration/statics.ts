import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { read, succeed, reject, root, writeSource, range, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

type Workspace = ReturnType<Context["workspace"]>;

function staticCommand(context: Context, workspace: Workspace, source: string, build: boolean) {
    const input = workspace.source(source);
    return build
        ? context.zeo(["build", input, "-o", workspace.path("app.exe"), "--no-cache"])
        : context.zeo([
              "emit-c",
              input,
              "-o",
              workspace.path("out.c"),
              "--cache-dir",
              workspace.path("cache"),
          ]);
}

function runStatic(context: Context, workspace: Workspace, source: string): void {
    succeed(staticCommand(context, workspace, source, true));
    assert.equal(context.run(workspace.path("app.exe")).status, 42);
}

export const cases: Suite = {
    initializes_static_tables_and_atomics_with_explicit_application_owners(context) {
        const workspace = context.workspace();
        const source = read(join(root, "examples/static-state.zeo"));
        runStatic(context, workspace, source);
        const output = staticCommand(context, workspace, source, false);
        succeed(output);
        const c = read(workspace.path("out.c"));
        assert.ok(!c.includes("constructor"));
        assert.ok(!c.includes("atexit("));
    },
    module_constants_inline_into_values_and_array_lengths(context) {
        const workspace = context.workspace();
        const source =
            "const CAPACITY: usize = 3; const DOUBLE: usize = CAPACITY * 2; const LETTER: u8 = b'A'; const ENABLED: bool = true && !false; const MIN: i8 = -128; fn main() -> i32 { var values: [u8; DOUBLE] = [0; DOUBLE]; values[5] = LETTER; if ENABLED && values[5] == b'A' && DOUBLE == 6 && MIN == -128 { return 42; } return 1; }";
        runStatic(context, workspace, source);
        const output = staticCommand(context, workspace, source, false);
        succeed(output);
        const c = read(workspace.path("out.c"));
        assert.ok(!c.includes("CAPACITY"), `${c}`);
        assert.ok(!c.includes("DOUBLE"), `${c}`);
    },
    module_constants_reject_cycles_runtime_values_and_bad_lengths(context) {
        for (const [source, expected] of [
            ["const A: usize = B; const B: usize = A; fn main() -> i32 { return 0; }", "cycle"],
            [
                "fn runtime() -> usize { return 3; } const A: usize = runtime(); fn main() -> i32 { return 0; }",
                "nonconstant",
            ],
            ["const A: u8 = 256; fn main() -> i32 { return 0; }", "outside u8 range"],
            [
                "const A: bool = true; fn main() -> i32 { const x: [u8; A] = [0; A]; return 0; }",
                "integer compile-time constant required",
            ],
            [
                "const A: usize = 1; const A: usize = 2; fn main() -> i32 { return 0; }",
                "duplicate compile-time constant",
            ],
        ]) {
            const output = staticCommand(context, context.workspace(), source, false);
            reject(output);
            assert.ok(output.stderr.includes(expected), `${source}: ${output.stderr}`);
        }
    },
    local_compile_time_values_drive_array_types_and_repetitions(context) {
        runStatic(
            context,
            context.workspace(),
            "const CAPACITY: usize = 8; fn main() -> i32 { const HALF: usize = CAPACITY / 2 - 1; const CAPACITY: usize = HALF * 2; var values: [u8; CAPACITY] = [0; CAPACITY]; values[5] = b'*'; if values[5] == b'*' { return 42; } return 1; }",
        );
    },
    local_lengths_reject_runtime_mutable_and_out_of_scope_values(context) {
        for (const [source, expected] of [
            [
                "fn capacity() -> usize { return 2; } fn main() -> i32 { const N: usize = capacity(); const values: [u8; N] = [0; N]; return 0; }",
                "compile-time integer constant",
            ],
            [
                "fn main() -> i32 { var N: usize = 2; const values: [u8; N] = [0; N]; return 0; }",
                "compile-time integer constant",
            ],
            [
                "fn main() -> i32 { { const N: usize = 2; } const values: [u8; N] = [0; N]; return 0; }",
                "compile-time constant",
            ],
        ]) {
            const output = staticCommand(context, context.workspace(), source, false);
            reject(output);
            assert.ok(output.stderr.includes(expected), `${source}: ${output.stderr}`);
        }
    },
    raw_mutable_static_access_still_checks_aliasing(context) {
        runStatic(
            context,
            context.workspace(),
            "static mut VALUE: i32 = 20; fn main() -> i32 { unsafe { VALUE = VALUE + 22; return VALUE; } }",
        );
        const cases = [
            [
                "extern C fn read() -> i32; fn fetch() -> i32 { unsafe { return read(); } } static VALUE: i32 = fetch(); fn main() -> i32 { return VALUE; }",
                "comptime",
            ],
            [
                "static VALUE: [[i32; 100000]; 100000] = [[1; 100000]; 100000]; fn main() -> i32 { return 42; }",
                "comptime memory limit",
            ],
            [
                "static mut VALUE: i32 = 42; fn main() -> i32 { return VALUE; }",
                "mutable-static access requires unsafe",
            ],
            [
                "static VALUE: i32 = 42; fn main() -> i32 { unsafe { VALUE = 1; } return VALUE; }",
                "cannot assign to a const",
            ],
            [
                "static VALUE: AtomicI32 = intrinsic.atomic.i32(42); fn main() -> i32 { const copy = move VALUE; return intrinsic.atomic.load(&copy); }",
                "cannot move a non-copy value out of static",
            ],
            [
                "static VALUE: CellI32 = intrinsic.cell.i32(42); fn main() -> i32 { return intrinsic.cell.get(&VALUE); }",
                "concurrent shared access",
            ],
            [
                "static mut VALUE: i32 = 42; fn main() -> i32 { unsafe { const borrow = &mut VALUE; const read = VALUE; return *borrow + read; } }",
                "conflicts with a live borrow",
            ],
            ["static VALUE: i32 = 1 / 0; fn main() -> i32 { return VALUE; }", "comptime division by zero"],
            [
                "resource struct Owner { value: i32 } static VALUE: Owner = Owner { value: 42 }; fn main() -> i32 { return 42; }",
                "static storage cannot own resources",
            ],
            [
                "extern C fn read() -> i32; static VALUE: i32 = read(); fn main() -> i32 { return VALUE; }",
                "unsafe",
            ],
        ];
        const workspace = context.workspace();
        for (const [source, message] of cases) {
            const output = staticCommand(context, workspace, source, false);
            reject(output);
            assert.ok(output.stderr.includes(message), `${source}: ${output.stderr}`);
        }
    },
    shares_one_static_across_modules_and_invalidates_initializer_changes(context) {
        const workspace = context.workspace();
        mkdirSync(workspace.path("state"), { recursive: true });
        const state = workspace.path("state/data.zeo");
        writeSource(
            state,
            "pub static VALUE: AtomicI32 = intrinsic.atomic.i32(20); pub fn read() -> i32 { return intrinsic.atomic.load(&VALUE); }",
        );
        runStatic(
            context,
            workspace,
            "use state; fn main() -> i32 { _ = intrinsic.atomic.wrapping_fetch_add(&state.VALUE, 22); return state.read(); }",
        );
        writeSource(
            state,
            "pub static VALUE: AtomicI32 = intrinsic.atomic.i32(21); pub fn read() -> i32 { return intrinsic.atomic.load(&VALUE); }",
        );
        runStatic(
            context,
            workspace,
            "use state; fn main() -> i32 { _ = intrinsic.atomic.wrapping_fetch_add(&state.VALUE, 21); return state.read(); }",
        );
    },
    initializes_structured_and_wide_data_without_runtime_calls(context) {
        runStatic(
            context,
            context.workspace(),
            "struct Data { count: i128, fraction: f32 } static VALUE: Data = Data { count: -42, fraction: 0.5 }; static COPIES: [i32; 3] = [14; 3]; fn main() -> i32 { if VALUE.count != -42 || VALUE.fraction != 0.5 { return 1; } return COPIES[0] + COPIES[1] + COPIES[2]; }",
        );
    },
    lends_static_origins_through_named_lifetimes_and_async_workers(context) {
        const workspace = context.workspace();
        runStatic(
            context,
            workspace,
            "static VALUE: i32 = 42; fn choose<'a>(input: &'a i32) -> &'a i32 { const result: &'a i32 = &VALUE; return result; } fn main() -> i32 { const value = 1; return *choose(&value); }",
        );
        runStatic(
            context,
            workspace,
            `
        static VALUE: i32 = 20;
        static TOTAL: AtomicI32 = intrinsic.atomic.i32(22);
        portable async fn job(value: &i32) -> i32 { await intrinsic.task.suspend(); return *value + intrinsic.atomic.load(&TOTAL); }
        async fn launch() -> i32 {
            var executor = intrinsic.cpu.storage(job);
            match intrinsic.cpu.start(&mut executor, job(&VALUE)) {
                Result.Ok(worker) => { const result = await intrinsic.cpu.join(move worker); intrinsic.cpu.shutdown(&mut executor); return result; }
                Result.Err(future) => { return await move future; }
            }
        }
        fn main() -> i32 { var storage = intrinsic.task.storage(launch); const running = intrinsic.task.start(&mut storage, launch()); return intrinsic.task.run(move running); }
    `,
        );
    },
    static_callback_dispatch_tables_and_tail_return_compile_and_run(context) {
        const workspace = context.workspace();
        const source = `
        use intrinsic;
        fn op_add(x: i32) -> i32 { return x + 10; }
        export C fn op_mul(x: i32) -> i32 { return x * 2; }
        fn op_nop(x: i32) -> i32 { return x; }

        static DISPATCH: [Callback<i32, i32>; 2] = [op_add, intrinsic.ffi.callback(op_mul)];
        static BIG_TABLE: [Callback<i32, i32>; 256] = [op_nop; 256];

        fn step(op: usize, x: i32) -> i32 {
            tail return DISPATCH[op](x);
        }

        fn finish(x: i32) -> i32 {
            tail return op_add(x);
        }

        fn forward(x: i32) -> i32 {
            tail return BIG_TABLE[255](x);
        }

        fn adapt(enabled: bool) -> i32 {
            tail return op_nop(if enabled { 2 } else { 0 });
        }

        fn nop_void() -> void { return; }
        fn tail_void() -> void { tail return nop_void(); }

        fn main() -> i32 {
            const tail: usize = 1;
            tail_void();
            const local_table: [Callback<i32, i32>; 2] = [op_add, op_nop];
            const a = step(0, 5);
            const b = step(tail, a);
            const c = forward(b);
            const d = local_table[1](c);
            return finish(d) + adapt(true);
        }
    `;
        runStatic(context, workspace, source);
        const output = staticCommand(context, workspace, source, false);
        succeed(output);
        const c = read(workspace.path("out.c"));
        assert.ok(!c.includes("constructor"), `${c}`);
        assert.ok(c.includes("__has_attribute(musttail)"), `${c}`);
        assert.ok(c.includes("__attribute__((musttail))"), `${c}`);
        assert.equal(c.split("ZEO_MUSTTAIL return").slice(1).length, 3, `${c}`);
    },
    tail_returns_in_loops_match_static_pointer_types(context) {
        const workspace = context.workspace();
        const source = `
        static NARROW: u7 = 40;
        static WIDE: u8 = 42;

        fn from_narrow(value: &u7, remaining: u32) -> i32 {
            if remaining == 0 {
                if *value == 40 { return 42; }
                return 1;
            }
            while remaining > 0 {
                tail return from_wide(&WIDE, remaining - 1);
            }
            return 3;
        }

        fn from_wide(value: &u8, remaining: u32) -> i32 {
            if remaining == 0 {
                if *value == 42 { return 42; }
                return 2;
            }
            tail return from_narrow(&NARROW, remaining - 1);
        }

        fn main() -> i32 {
            return from_narrow(&NARROW, 3);
        }
    `;
        runStatic(context, workspace, source);
        const output = staticCommand(context, workspace, source, false);
        succeed(output);
        const c = read(workspace.path("out.c"));
        assert.equal(c.split("ZEO_MUSTTAIL return").slice(1).length, 2, `${c}`);
    },
    tail_returns_keep_local_referents_live_through_calls(context) {
        const workspace = context.workspace();
        const source = `
        use intrinsic;

        fn consume(value: &i32) -> i32 { return *value + 47; }

        fn forward(input: &i32) -> i32 { tail return consume(input); }

        fn from_local(input: &i32) -> i32 {
            const value: i32 = *input + 2;
            const reference = &value;
            tail return consume(reference);
        }

        struct ByteView { bytes: Slice }

        fn consume_view(view: ByteView) -> i32 {
            if view.bytes[0] == 42 { return 89; }
            return 1;
        }

        fn from_local_view(_input: ByteView) -> i32 {
            const bytes: [u8; 1] = [42];
            tail return consume_view(ByteView { bytes: intrinsic.mem.slice_from_array(&bytes) });
        }

        fn consume_slice(view: &mut SliceMut) -> i32 {
            if (*view)[0] == 42 { return 89; }
            return 1;
        }

        fn from_local_slice(input: &mut SliceMut) -> i32 {
            var descriptor = intrinsic.mem.slice_as_mut(&mut *input);
            tail return consume_slice(&mut descriptor);
        }

        fn main() -> i32 {
            const input: i32 = 40;
            if forward(&input) != 87 { return 2; }
            if from_local(&input) != 89 { return 3; }
            const bytes: [u8; 1] = [0];
            const view = ByteView { bytes: intrinsic.mem.slice_from_array(&bytes) };
            if from_local_view(view) != 89 { return 4; }
            var writable: [u8; 1] = [42];
            var slice = intrinsic.mem.slice_mut_from_array(&mut writable);
            if from_local_slice(&mut slice) != 89 { return 5; }
            return 42;
        }
    `;
        runStatic(context, workspace, source);
        const output = staticCommand(context, workspace, source, false);
        succeed(output);
        const c = read(workspace.path("out.c"));
        assert.equal(c.split("ZEO_MUSTTAIL return").slice(1).length, 1, `${c}`);
    },
    tail_return_and_callback_tables_reject_invalid_uses(context) {
        const cases = [
            [
                "fn f() -> i32 { tail return 42; } fn main() -> i32 { return f(); }",
                "tail return requires a direct or callback function call",
            ],
            [
                "fn f() -> i32 { tail return; } fn main() -> i32 { return f(); }",
                "tail return requires a call expression",
            ],
            [
                "fn g() -> i64 { return 1; } fn f() -> i32 { tail return g(); } fn main() -> i32 { return f(); }",
                "expected i32, found i64",
            ],
            [
                "fn g() -> i32 { return 42; } async fn f() -> i32 { tail return g(); } fn main() -> i32 { return 0; }",
                "tail return is not supported in async functions",
            ],
            [
                "fn g() -> i32 { return 42; } fn cleanup() -> void { return; } fn f() -> i32 { defer cleanup(); tail return g(); } fn main() -> i32 { return f(); }",
                "tail return cannot be used with deferred cleanup",
            ],
            [
                "fn bad(x: i64) -> i32 { return 0; } static T: [Callback<i32, i32>; 1] = [bad]; fn main() -> i32 { return 0; }",
                "expected C callback",
            ],
        ];
        const workspace = context.workspace();
        for (const [source, expected] of cases) {
            const output = staticCommand(context, workspace, source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(stderr.includes(expected), `${source}: ${stderr}`);
        }
    },
    comptime_eval_builds_static_and_local_callback_dispatch_tables(context) {
        const workspace = context.workspace();
        const source = `
        use intrinsic;
        fn op_nop(x: i32) -> i32 { return x; }
        fn op_add10(x: i32) -> i32 { return x + 10; }
        export C fn op_mul2(x: i32) -> i32 { return x * 2; }
        fn op_sub3(x: i32) -> i32 { return x - 3; }

        fn build_table() -> [Callback<i32, i32>; 256] {
            var table: [Callback<i32, i32>; 256] = [op_nop; 256];
            var i: usize = 0;
            while i < 256 {
                if i == 1 {
                    table[i] = op_add10;
                } else if i == 2 {
                    table[i] = intrinsic.ffi.callback(op_mul2);
                } else if i == 255 {
                    table[i] = op_sub3;
                }
                i = i + 1;
            }
            table[3] = table[1];
            return table;
        }

        static DISPATCH: [Callback<i32, i32>; 256] = intrinsic.comptime.eval(build_table());

        fn dispatch(op: usize, x: i32) -> i32 {
            tail return DISPATCH[op](x);
        }

        fn main() -> i32 {
            const local_const: [Callback<i32, i32>; 256] = intrinsic.comptime.eval(build_table());
            var local_var: [Callback<i32, i32>; 256] = intrinsic.comptime.eval(build_table());
            local_var[4] = op_add10;
            const a = dispatch(1, 5);
            const b = dispatch(2, a);
            const c = local_const[3](b);
            const d = local_var[255](c);
            return local_var[4](d) - 5;
        }
    `;
        runStatic(context, workspace, source);
        const output = staticCommand(context, workspace, source, false);
        succeed(output);
        const c = read(workspace.path("out.c"));
        assert.ok(!c.includes("constructor"), `${c}`);
        assert.ok(!c.includes("atexit("), `${c}`);
    },
    comptime_eval_builds_scalar_lookup_tables(context) {
        const workspace = context.workspace();
        const source = `
        fn build_squares() -> [i32; 16] {
            var table: [i32; 16] = [0; 16];
            var i: usize = 0;
            while i < 16 {
                const n: i32 = intrinsic.num.assert_exact(i32, i);
                table[i] = n * n;
                i = i + 1;
            }
            return table;
        }

        fn build_prefix() -> [u8; 6] {
            var lut: [u8; 6] = [1; 6];
            var i: usize = 1;
            while i < 6 {
                lut[i] = lut[i - 1] + intrinsic.num.assert_exact(u8, i);
                i = i + 1;
            }
            return lut;
        }

        fn build_flags() -> [bool; 4] {
            var flags: [bool; 4] = [false; 4];
            flags[2] = true;
            return flags;
        }

        static SQUARES: [i32; 16] = intrinsic.comptime.eval(build_squares());

        fn main() -> i32 {
            const prefix: [u8; 6] = intrinsic.comptime.eval(build_prefix());
            var flags: [bool; 4] = intrinsic.comptime.eval(build_flags());
            const literal: [u64; 3] = intrinsic.comptime.eval([1, 2, 3]);
            if !flags[2] || flags[0] || literal[2] != 3 {
                return 1;
            }
            return SQUARES[5] + intrinsic.num.assert_exact(i32, prefix[5]) + 1;
        }
    `;
        runStatic(context, workspace, source);
    },
    comptime_eval_rejects_out_of_bounds_array_access(context) {
        const cases = [
            [
                "fn bad() -> [i32; 4] { var t: [i32; 4] = [0; 4]; t[4] = 1; return t; } static T: [i32; 4] = intrinsic.comptime.eval(bad()); fn main() -> i32 { return T[0]; }",
                "out of bounds",
            ],
            [
                "fn bad() -> i32 { var t: [i32; 4] = [1; 4]; return t[4]; } fn main() -> i32 { return intrinsic.comptime.eval(bad()); }",
                "out of bounds",
            ],
            [
                "fn bad() -> [i32; 4] { var t: [i32; 4] = [0; 4]; var i: usize = 0; while i <= 4 { t[i] = 1; i = i + 1; } return t; } fn main() -> i32 { const t: [i32; 4] = intrinsic.comptime.eval(bad()); return t[0]; }",
                "out of bounds",
            ],
        ];
        const workspace = context.workspace();
        for (const [source, expected] of cases) {
            const output = staticCommand(context, workspace, source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(stderr.includes(expected), `${source}: ${stderr}`);
        }
    },
    large_zero_repeat_static_lowers_in_c_and_direct_wasm(context) {
        const workspace = context.workspace();
        const source = `
        static mut BIG: [u64; 131072] = [0; 131072];
        export C fn sum_edge() -> u64 {
            unsafe {
                BIG[0] = 20;
                BIG[131071] = 22;
                return BIG[0] + BIG[131071];
            }
        }
        fn main() -> i32 {
            return intrinsic.num.truncate(i32, sum_edge());
        }
    `;
        runStatic(context, workspace, source);
        const c_out = staticCommand(context, workspace, source, false);
        succeed(c_out);
        const emitted = read(workspace.path("out.c"));
        assert.ok(emitted.includes("= {0};"), `expected O(1) {0} initializer in emitted C`);
        workspace.write("input.zeo", source);
        const wasm_out = context.zeo([
            "build",
            workspace.path("input.zeo"),
            "-o",
            workspace.path("out.o"),
            "--platform",
            "wasm64-freestanding",
            "--kind",
            "shared-library",
            "--backend",
            "direct-wasm",
            "--emit-object",
            "--no-cache",
        ]);
        succeed(wasm_out);
    },
};
