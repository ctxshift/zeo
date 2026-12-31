import assert from "node:assert/strict";
import { succeed, read, reject } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    jit_exec_alloc_write_protect_and_invoke_native_stub: {
        unavailable: () => (["x64", "arm64"].includes(process.arch) ? undefined : "requires x64 or ARM64"),
        run(context) {
            const stub =
                process.arch === "x64"
                    ? [0xb8, 0x2a, 0x00, 0x00, 0x00, 0xc3] // mov eax, 42; ret
                    : [0x40, 0x05, 0x80, 0x52, 0xc0, 0x03, 0x5f, 0xd6]; // mov w0, #42; ret
            const writes = stub
                .map((byte, offset) => `intrinsic.mem.raw_write(raw, ${offset}, ${byte});`)
                .join("\n");
            const source = `
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                const slice = intrinsic.mem.exec_slice_mut(&mut buf);
                unsafe {
                    const empty = intrinsic.mem.subslice_mut(move slice, 4096, 0);
                    if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice_mut(&empty)) {
                        intrinsic.mem.free_exec(move buf);
                        return 3;
                    }
                    const slice = intrinsic.mem.exec_slice_mut(&mut buf);
                    const raw = intrinsic.mem.raw_slice_mut(&slice);
                    STUB_WRITES
                }
                match intrinsic.mem.protect_exec(&mut buf) {
                    Result.Ok => {}
                    Result.Err(_) => {
                        intrinsic.mem.free_exec(move buf);
                        return 2;
                    }
                }
                const ptr = intrinsic.mem.exec_ptr(&buf);
                var result: i32 = 0;
                unsafe {
                    const cb = intrinsic.mem.raw_to_callback(Callback<i32>, ptr);
                    result = cb();
                }
                intrinsic.mem.free_exec(move buf);
                return result;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    `.replace("STUB_WRITES", writes);
            const workspace = context.workspace();
            succeed(workspace.programCommand(source, false));
            const output = read(workspace.path("output.c"));
            assert.ok(output.includes("(void *)"), output);
            workspace.runProgram(source);
        },
    },
    jit_exec_alloc_zero_returns_err(context) {
        const source = `
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(0) {
            Result.Ok(b) => {
                intrinsic.mem.free_exec(move b);
                return 1;
            }
            Result.Err(_) => {
                return 42;
            }
        }
    }
    `;
        context.workspace().runProgram(source);
    },
    jit_exec_free_exec_cleanup_obligation_noncopy_and_local(context) {
        // Missing free_exec fails resource cleanup check
        const missing_free = `
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    `;
        const output = context.workspace().programCommand(missing_free, false);
        reject(output);
        // Calling free_exec without move fails
        const missing_move = `
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                intrinsic.mem.free_exec(buf);
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    `;
        const invalidMove = context.workspace().programCommand(missing_move, false);
        reject(invalidMove);
        // ExecBuffer is local (non-Send, non-Sync)
        for (const check of ["require_send", "require_sync"]) {
            const local_src = `
            fn main() -> i32 {
                match intrinsic.mem.alloc_exec(4096) {
                    Result.Ok(b) => {
                        var buf = move b;
                        intrinsic.thread.${check}(&buf);
                        intrinsic.mem.free_exec(move buf);
                        return 0;
                    }
                    Result.Err(_) => {
                        return 1;
                    }
                }
            }
            `;
            const output = context.workspace().programCommand(local_src, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(
                stderr.includes("thread-affine") || stderr.includes("concurrent shared access"),
                `${stderr}`,
            );
        }
    },
    jit_exec_raw_to_callback_requires_unsafe_and_callback_type(context) {
        // Requires unsafe
        const no_unsafe = `
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                const ptr = intrinsic.mem.exec_ptr(&buf);
                const cb = intrinsic.mem.raw_to_callback(Callback<i32>, ptr);
                intrinsic.mem.free_exec(move buf);
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    `;
        const output = context.workspace().programCommand(no_unsafe, false);
        reject(output);
        const stderr = output.stderr;
        assert.ok(stderr.includes("unsafe"), `${stderr}`);
        // Requires Callback<A..., R> type argument
        const bad_type = `
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                const ptr = intrinsic.mem.exec_ptr(&buf);
                unsafe {
                    const cb = intrinsic.mem.raw_to_callback(i32, ptr);
                }
                intrinsic.mem.free_exec(move buf);
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    `;
        const invalidType = context.workspace().programCommand(bad_type, false);
        reject(invalidType);
        assert.ok(invalidType.stderr.includes("Callback"), invalidType.stderr);
    },
    jit_exec_rejected_on_wasm_targets(context) {
        const cases = [
            [
                "exec_buffer_type",
                `fn f(b: ExecBuffer) -> i32 { intrinsic.mem.free_exec(move b); return 0; }
export C fn ping() -> i32 { return 0; }
`,
            ],
            [
                "alloc_exec",
                `export C fn ping() -> i32 { match intrinsic.mem.alloc_exec(4096) { Result.Ok(b) => { intrinsic.mem.free_exec(move b); return 0; } Result.Err(_) => { return 1; } } }
`,
            ],
            [
                "raw_to_callback",
                `export C fn ping() -> i32 { unsafe { const p = intrinsic.mem.raw_from_addr(0); const cb = intrinsic.mem.raw_to_callback(Callback<i32>, p); return cb(); } }
`,
            ],
        ];
        for (const [name, source] of cases) {
            const workspace = context.workspace();
            const src_path = workspace.source(source);
            for (const [platform, kind] of [
                ["wasm32-freestanding", "shared-library"],
                ["wasm64-freestanding", "shared-library"],
            ]) {
                const output = context.zeo([
                    "emit-c",
                    src_path,
                    "-o",
                    workspace.path("out.c"),
                    "--platform",
                    platform,
                    "--kind",
                    kind,
                ]);
                reject(output);
                const stderr = output.stderr;
                assert.ok(
                    stderr.includes("WASM"),
                    `expected WASM diagnostic for ${name} on ${platform}, got: ${stderr}`,
                );
            }
        }
    },
};
