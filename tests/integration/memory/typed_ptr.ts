import assert from "node:assert/strict";
import { read, write, succeed, reject, suffix, compileDriver } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    raw_ref_rejects_interior_mutable_pointees(context) {
        const ws = context.workspace();
        let accepted = [];
        for (const value of [
            "intrinsic.cell.i32(1)",
            "intrinsic.atomic.i32(1)",
            "Wrapped { cell: intrinsic.cell.i32(1) }",
        ]) {
            for (const [op, reference] of [
                ["raw_ref", "&value"],
                ["raw_ref_mut", "&mut value"],
            ]) {
                const output = ws.programCommand(
                    `struct Wrapped { cell: CellI32 } fn main() -> i32 { var value = ${value}; unsafe { const ptr = intrinsic.mem.${op}(${reference}); } return 0; }`,
                    false,
                );
                if (output.status === 0) {
                    accepted.push([op, value]);
                } else {
                    const stderr = output.stderr;
                    assert.ok(stderr.includes("plain copyable pointee"), `${op}(${value}): ${stderr}`);
                }
            }
        }
        assert.ok(accepted.length === 0, `accepted interior-mutable pointees: ${JSON.stringify(accepted)}`);
    },
    raw_ref_passes_native_stack_storage_to_a_c_out_parameter(context) {
        const ws = context.workspace();
        const source = `
repr(C) struct Answer { value: i32, }
extern C fn write_answer(output: RawPointer) -> void;
fn main() -> i32 {
    var output = Answer { value: 0 };
    unsafe { write_answer(intrinsic.mem.raw_ref_mut(&mut output)); }
    unsafe {
        const ptr = intrinsic.mem.raw_ptr_from_raw(Answer, intrinsic.mem.raw_ref(&output));
        return intrinsic.mem.raw_ptr_read(ptr).value;
    }
}
`;
        const output = ws.programCommand(source, false);
        succeed(output);
        ws.write(
            "driver.c",
            `
#include "output.c"
void write_answer(uint8_t *output) {
    struct { int32_t value; } answer = {42};
    memcpy(output, &answer, sizeof(answer));
}
`,
        );
        const executable = ws.path("driver.exe");
        compileDriver(context, ws, ws.path("driver.c"), executable, true);
        assert.equal(context.run(executable).status, 42);
    },
    raw_ref_rejects_unchecked_or_non_plain_sources(context) {
        const ws = context.workspace();
        for (const [body, diagnostic] of [
            ["var x = 1; const ptr = intrinsic.mem.raw_ref(&x);", "require an unsafe block"],
            ["var x = 1; unsafe { const ptr = intrinsic.mem.raw_ref(&mut x); }", "raw_ref requires &T"],
            [
                "var x = 1; unsafe { const ptr = intrinsic.mem.raw_ref_mut(&x); }",
                "raw_ref_mut requires &mut T",
            ],
            [
                "var x = Packed { value: 1 }; unsafe { const ptr = intrinsic.mem.raw_ref_mut(&mut x.value); }",
                "packed",
            ],
            [
                "var x = intrinsic.mem.heap(); unsafe { const ptr = intrinsic.mem.raw_ref(&x); } intrinsic.mem.end(move x);",
                "plain copyable pointee",
            ],
            ['const x = "text"; unsafe { const ptr = intrinsic.mem.raw_ref(&x); }', "plain copyable pointee"],
            [
                "const x: Result<i32, i32> = Result.Ok(1); unsafe { const ptr = intrinsic.mem.raw_ref(&x); } _ = x;",
                "plain copyable pointee",
            ],
            ["var x: i32; unsafe { const ptr = intrinsic.mem.raw_ref_mut(&mut x); }", "uninitialized"],
            ["const value = intrinsic.comptime.eval(read());", "comptime"],
        ]) {
            const output = ws.programCommand(
                `
repr(C, packed) struct Packed { value: i32, }
fn read() -> u8 {
    const byte: u8 = 1;
    unsafe { return intrinsic.mem.raw_read(intrinsic.mem.raw_ref(&byte), 0); }
}
fn main() -> i32 { ${body} return 0; }
`,
                false,
            );
            const stderr = output.stderr;
            reject(output);
            assert.ok(stderr.includes(diagnostic), `${body}: ${stderr}`);
        }
    },
    typed_ptr_repr_c_read_write_offset_cast_and_raw_roundtrip(context) {
        const source = `
    repr(C) struct Pair {
        pub first: u32,
        pub second: u32,
    }

    repr(C) struct Node {
        pub tag: u32,
        pub next: RawPtr<Pair>,
    }

    fn main() -> i32 {
        var storage: [u8; 64] = [0; 64];
        var allocator = intrinsic.mem.fixed(&mut storage);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 64, 0);
        const base_raw = intrinsic.mem.raw(&mut buffer);
        unsafe {
            const null_p = intrinsic.mem.raw_ptr_null(Pair);
            if !intrinsic.mem.raw_ptr_is_null(null_p) {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 1;
            }

            const base_addr = intrinsic.mem.raw_addr(base_raw);
            const rem = base_addr % 8;
            var aligned_addr: usize = base_addr;
            if rem != 0 {
                aligned_addr = base_addr + (8 - rem);
            }

            const p0 = intrinsic.mem.raw_ptr_from_addr(Pair, aligned_addr);
            if intrinsic.mem.raw_ptr_is_null(p0) {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 2;
            }
            if intrinsic.mem.raw_ptr_addr(p0) != aligned_addr {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 3;
            }

            const p1 = intrinsic.mem.raw_ptr_offset(p0, 1);
            if intrinsic.mem.raw_ptr_addr(p1) != aligned_addr + 8 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 4;
            }
            const back = intrinsic.mem.raw_ptr_offset(p1, -1);
            if intrinsic.mem.raw_ptr_addr(back) != aligned_addr {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 5;
            }

            intrinsic.mem.raw_ptr_write(p0, Pair { first: 10, second: 20 });
            intrinsic.mem.raw_ptr_write(p1, Pair { first: 30, second: 40 });

            const r0 = intrinsic.mem.raw_ptr_read(p0);
            const r1 = intrinsic.mem.raw_ptr_read(p1);
            if r0.first != 10 || r0.second != 20 || r1.first != 30 || r1.second != 40 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 6;
            }

            const u32_ptr = intrinsic.mem.raw_ptr_cast(u32, p1);
            const second_u32_ptr = intrinsic.mem.raw_ptr_offset(u32_ptr, 1);
            if intrinsic.mem.raw_ptr_read(u32_ptr) != 30 || intrinsic.mem.raw_ptr_read(second_u32_ptr) != 40 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 7;
            }

            const as_raw = intrinsic.mem.raw_ptr_to_raw(p1);
            const back_from_raw = intrinsic.mem.raw_ptr_from_raw(Pair, as_raw);
            if intrinsic.mem.raw_ptr_read(back_from_raw).second != 40 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 8;
            }

            const node = Node { tag: 7, next: p0 };
            if node.tag != 7 || intrinsic.mem.raw_ptr_read(node.next).first != 10 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 9;
            }
        }
        intrinsic.mem.release(move buffer);
        intrinsic.mem.end(move allocator);
        return 42;
    }
    `;
        const workspace = context.workspace();
        const emitted = workspace.programCommand(source, false);
        succeed(emitted);
        const c_output = read(workspace.path("output.c"));
        assert.ok(
            c_output.includes("*zeo_type_"),
            `expected RawPtr<T> to lower to T * typedef in C:
${c_output}`,
        );
        workspace.runProgram(source);
    },
    typed_ptr_ops_require_unsafe(context) {
        const prefix =
            "fn main() -> i32 { var storage: [u8; 32] = [0; 32]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0); const raw = intrinsic.mem.raw(&mut buffer); var ptr: RawPtr<u32> = unsafe { intrinsic.mem.raw_ptr_null(u32) }; ";
        const suffix = " intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }";
        for (const snippet of [
            "const p = intrinsic.mem.raw_ptr_from_addr(u32, 0);",
            "const a = intrinsic.mem.raw_ptr_addr(ptr);",
            "const p = intrinsic.mem.raw_ptr_null(u32);",
            "const b = intrinsic.mem.raw_ptr_is_null(ptr);",
            "const v = intrinsic.mem.raw_ptr_read(ptr);",
            "intrinsic.mem.raw_ptr_write(ptr, 1);",
            "const p = intrinsic.mem.raw_ptr_offset(ptr, 1);",
            "const p = intrinsic.mem.raw_ptr_cast(u8, ptr);",
            "const r = intrinsic.mem.raw_ptr_to_raw(ptr);",
            "const p = intrinsic.mem.raw_ptr_from_raw(u32, raw);",
        ]) {
            const source = `${prefix}${snippet}${suffix}`;
            const output = context.workspace().programCommand(source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(stderr.includes("unsafe"), `${stderr}`);
        }
    },
    typed_ptr_is_local_non_send_and_non_sync(context) {
        for (const check of ["require_send", "require_sync"]) {
            const source = `fn main() -> i32 { unsafe { const p = intrinsic.mem.raw_ptr_null(u32); intrinsic.thread.${check}(&p); } return 0; }`;
            const output = context.workspace().programCommand(source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(
                stderr.includes("thread-affine") || stderr.includes("concurrent shared access"),
                `${stderr}`,
            );
        }
    },
    typed_ptr_rejects_resource_read_write(context) {
        const source = `
    fn main() -> i32 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(Buffer);
            const b = intrinsic.mem.raw_ptr_read(p);
            intrinsic.mem.release(move b);
        }
        return 0;
    }
    `;
        const output = context.workspace().programCommand(source, false);
        reject(output);
        const stderr = output.stderr;
        assert.ok(stderr.includes("copyable value type"), `${stderr}`);
    },
    typed_ptr_deref_field_and_index_in_place(context) {
        const source = `
    repr(C) struct Pair {
        pub first: u32,
        pub second: u32,
    }

    struct Ordinary {
        pub a: u64,
        pub b: u64,
    }

    fn main() -> i32 {
        var storage: [u8; 128] = [0; 128];
        var allocator = intrinsic.mem.fixed(&mut storage);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 128, 0);
        const base_raw = intrinsic.mem.raw(&mut buffer);

        var vec_backing = [intrinsic.region.storage(Pair); 2];
        var vec = intrinsic.storage.fixed(&mut vec_backing);
        match intrinsic.storage.push(&mut vec, Pair { first: 11, second: 22 }) {
            Result.Ok => {}
            Result.Err(_) => { intrinsic.storage.end(move vec); intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 1; }
        }
        match intrinsic.storage.push(&mut vec, Pair { first: 33, second: 44 }) {
            Result.Ok => {}
            Result.Err(_) => { intrinsic.storage.end(move vec); intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 2; }
        }

        unsafe {
            const base_addr = intrinsic.mem.raw_addr(base_raw);
            const rem = base_addr % 8;
            var aligned_addr: usize = base_addr;
            if rem != 0 {
                aligned_addr = base_addr + (8 - rem);
            }

            const p = intrinsic.mem.raw_ptr_from_addr(Pair, aligned_addr);
            (*p).first = 10;
            (*p).second = 20;
            if (*p).first != 10 || (*p).second != 20 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 3;
            }

            p[1] = Pair { first: 30, second: 40 };
            p[1].first = 35;
            if p[1].first != 35 || p[1].second != 40 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 4;
            }

            const p1 = intrinsic.mem.raw_ptr_offset(p, 1);
            const neg: isize = -1;
            if p1[neg].first != 10 || p1[-1].second != 20 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 5;
            }

            const ord = intrinsic.mem.raw_ptr_from_addr(Ordinary, aligned_addr + 32);
            (*ord).a = 100;
            (*ord).b = 200;
            if (*ord).a != 100 || (*ord).b != 200 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 6;
            }

            const u32_p = intrinsic.mem.raw_ptr_cast(u32, p);
            *u32_p = 77;
            if *u32_p != 77 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 7;
            }

            intrinsic.storage.copy_to_raw(&vec, p);
            if p[0].first != 11 || p[0].second != 22 || p[1].first != 33 || p[1].second != 44 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 8;
            }
        }

        while intrinsic.storage.len(&vec) > 0 {
            match intrinsic.storage.pop(&mut vec) {
                Option.Some(_) => {}
                Option.None => {}
            }
        }
        intrinsic.storage.end(move vec);

        var slice_mut = intrinsic.mem.slice_mut(&mut buffer);
        unsafe {
            const mp = intrinsic.mem.slice_mut_as_raw_ptr(u8, &mut slice_mut);
            mp[0] = 99;
        }
        const slice_ro = intrinsic.mem.slice(&buffer);
        unsafe {
            const rp = intrinsic.mem.slice_as_raw_ptr(u8, slice_ro);
            if rp[0] != 99 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 9;
            }
        }

        intrinsic.mem.release(move buffer);
        intrinsic.mem.end(move allocator);
        return 42;
    }
    `;
        const workspace = context.workspace();
        const emitted = workspace.programCommand(source, false);
        succeed(emitted);
        const c_output = read(workspace.path("output.c"));
        assert.ok(
            c_output.includes(")->"),
            `expected (*ptr).field to lower to -> in C:
${c_output}`,
        );
        workspace.runProgram(source);
    },
    typed_ptr_deref_index_and_storage_require_unsafe(context) {
        const prefix = `
    repr(C) struct Pair { pub first: u32, pub second: u32 }
    fn main() -> i32 {
        var storage: [u8; 32] = [0; 32];
        var allocator = intrinsic.mem.fixed(&mut storage);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0);
        var vec_backing = [intrinsic.region.storage(u32); 1];
        var vec = intrinsic.storage.fixed(&mut vec_backing);
        var ptr: RawPtr<u32> = unsafe { intrinsic.mem.raw_ptr_null(u32) };
        var pair_ptr: RawPtr<Pair> = unsafe { intrinsic.mem.raw_ptr_null(Pair) };
    `;
        const suffix = `
        intrinsic.storage.end(move vec);
        intrinsic.mem.release(move buffer);
        intrinsic.mem.end(move allocator);
        return 0;
    }
    `;
        for (const snippet of [
            "const x = *ptr;",
            "*ptr = 1;",
            "const f = (*pair_ptr).first;",
            "(*pair_ptr).first = 1;",
            "const x = ptr[0];",
            "ptr[0] = 1;",
            "const slice = intrinsic.mem.slice(&buffer); const rp = intrinsic.mem.slice_as_raw_ptr(u8, slice);",
            "var slice = intrinsic.mem.slice_mut(&mut buffer); const mp = intrinsic.mem.slice_mut_as_raw_ptr(u8, &mut slice);",
            "intrinsic.storage.copy_to_raw(&vec, ptr);",
        ]) {
            const source = `${prefix}${snippet}${suffix}`;
            const output = context.workspace().programCommand(source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(stderr.includes("unsafe"), `${stderr}`);
        }
    },
    typed_ptr_index_rejects_non_index_type(context) {
        const source = `
    fn main() -> i32 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(u32);
            const idx: i32 = 0;
            const v = p[idx];
            _ = v;
        }
        return 0;
    }
    `;
        const output = context.workspace().programCommand(source, false);
        reject(output);
        const stderr = output.stderr;
        assert.ok(stderr.includes("usize or isize"), `${stderr}`);
    },
    loose_raw_pointer_calls_respect_imports_types_and_unsafe_scope(context) {
        const ws = context.workspace();
        const source = ws.path("main.zeo");
        const program = `
use intrinsic.mem as memory;
fn main() -> i32 {
    var value = 42;
    const memory = 1;
    if !memory.raw_is_null(memory.raw_null()) { return 1; }
    unsafe {
        if memory.raw_is_null(memory.raw_ref(&value)) { return 2; }
        if memory.raw_is_null(memory.raw_ref_mut(&mut value)) { return 3; }
        var dest: u8 = 0;
        const src: u8 = 42;
        memory.raw_copy(memory.raw_ref_mut(&mut dest), memory.raw_ref(&src), 1);
        memory.raw_copy(memory.raw_null(), memory.raw_null(), 0);
        if dest != 42 || memory.raw_addr(memory.raw_null()) != 0 { return 4; }
    }
    return value;
}`;
        write(source, program);
        const build = ws.buildProgram(source);
        succeed(build);
        assert.equal(ws.runExe().status, 42);
        for (const [old, replacement] of [
            ["use intrinsic.mem as memory;", ""],
            ["unsafe", ""],
            ["raw_ref(&value)", "raw_ref(&mut value)"],
            ["raw_ref_mut(&mut value)", "raw_ref_mut(&value)"],
            ["memory.raw_null()", "42"],
            ["memory.raw_ref(&src)", "42"],
            ["memory.raw_ref(&src), 1", "memory.raw_ref(&src), false"],
            ["return value;", "memory.raw_copy(memory.raw_null(), memory.raw_null(), 0); return value;"],
            ["return value;", "const addr = memory.raw_addr(memory.raw_null()); return value;"],
            ["use intrinsic.mem as memory;", "use intrinsic.mem as other;"],
        ]) {
            write(source, program.replaceAll(old, replacement));
            const result = context.zeo(["check", source]);
            reject(result);
        }
        for (const [value, cleanup] of [
            ["intrinsic.mem.heap()", "intrinsic.mem.end(move item);"],
            ['"text"', ""],
        ]) {
            const result = ws.programCommand(
                `fn main() -> i32 { const item = ${value}; unsafe { const p = intrinsic.mem.raw_ref(&item); } ${cleanup} return 0; }`,
                false,
            );
            assert.equal(result.status, 1);
            assert.ok(result.stderr.includes("plain copyable pointee"));
        }
    },
};
