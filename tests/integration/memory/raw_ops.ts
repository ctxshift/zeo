import assert from "node:assert/strict";
import { join } from "node:path";
import { read, succeed, reject, root, suffix } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    ffi_memory_contract_in_both_runtime_check_modes(context) {
        const source =
            read(join(root, "tests/fixtures/ffi_memory.zeo")) +
            `
fn main() -> i32 { return exercise(); }
`;
        for (const mode of ["on", "off"]) {
            const workspace = context.workspace();
            const input = workspace.source(source);
            const output = context.zeo([
                "build",
                "--runtime-checks",
                mode,
                "--no-cache",
                input,
                "-o",
                workspace.executable(),
            ]);
            succeed(output);
            assert.equal(workspace.runExe().status, 42, `${mode}`);
        }
    },
    lease_rejects_conflicting_access_even_without_runtime_checks(context) {
        const cases = [
            ["const lease = intrinsic.mem.lease(&owner); owner.value = 1; _ = lease;", "borrow"],
            ["const lease = intrinsic.mem.lease(&owner); close(move owner); _ = lease; return 0;", "borrow"],
            [
                "const lease = intrinsic.mem.lease(&owner); const unique = intrinsic.mem.lease_mut(&mut owner); _ = lease; _ = move unique;",
                "borrow",
            ],
            [
                "const lease = intrinsic.mem.lease_mut(&mut owner); const other = intrinsic.mem.lease_mut(&mut owner); _ = move lease; _ = move other;",
                "borrow",
            ],
            [
                "const lease = intrinsic.mem.lease_mut(&mut owner); const copied = lease; _ = move copied; _ = move lease;",
                "move",
            ],
        ];
        for (const [body, expected] of cases) {
            const source = `use intrinsic;
             local resource struct Handle { value: i32 }
             fn close(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } }
             fn main() -> i32 { var owner = Handle { value: 0 }; ${body} close(move owner); return 0; }`;
            for (const mode of ["on", "off"]) {
                const workspace = context.workspace();
                workspace.write("input.zeo", source);
                const output = workspace.zeo([
                    "emit-c",
                    "input.zeo",
                    "-o",
                    "output.c",
                    "--runtime-checks",
                    mode,
                ]);
                const diagnostic = output.stderr;
                assert.ok(
                    output.status === 1 && diagnostic.includes(expected),
                    `${mode} ${body}: ${diagnostic}`,
                );
            }
        }
        const workspace = context.workspace();
        const output = workspace.programCommand(
            `use intrinsic;
         fn escape<'a>(anchor: &'a i32) -> Lease<'a> {
             const local = 0;
             return intrinsic.mem.lease(&local);
         }
         fn main() -> i32 { return 42; }`,
            false,
        );
        const diagnostic = output.stderr;
        assert.ok(output.status === 1 && diagnostic.includes("lifetime"), `${diagnostic}`);
    },
    leases_follow_local_resources_through_result_and_option(context) {
        context.workspace().runProgram(`
use intrinsic;
local resource struct Owner { value: i32 }
local resource struct Child<'a> { lease: LeaseMut<'a> }
enum Failure { Rejected }

fn close(owner: Owner) -> void {
    unsafe { intrinsic.ownership.assume_released(move owner); }
}

fn finish(child: Child) -> void {
    unsafe { intrinsic.ownership.assume_released(move child); }
}

fn maybe_lease<'a>(owner: &'a Owner) -> Option<Lease<'a>> {
    return Option.Some(intrinsic.mem.lease(owner));
}

fn child<'a>(owner: &'a mut Owner, fail: bool) -> Result<Child<'a>, Failure> {
    const token = intrinsic.mem.lease_mut(&mut *owner);
    const child = Child::<'a> { lease: move token };
    errdefer finish(move child);
    if fail { return Result.Err(Failure.Rejected); }
    return Result.Ok(move child);
}

fn main() -> i32 {
    var owner = Owner { value: 0 };
    defer close(move owner);
    match maybe_lease(&owner) {
        Option.Some(token) => { const copied = token; _ = token; _ = copied; }
        Option.None => return 1,
    }
    match child(&mut owner, true) {
        Result.Ok(active) => { finish(move active); return 2; }
        Result.Err(_) => {}
    }
    match child(&mut owner, false) {
        Result.Ok(active) => finish(move active),
        Result.Err(_) => return 3,
    }
    owner.value = 42;
    return owner.value;
}
`);
    },
    raw_addr_roundtrip_and_word_sized_ops(context) {
        context.workspace().runProgram(`
        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var allocator = intrinsic.mem.fixed(&mut storage);
            var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 64, 0);
            const base = intrinsic.mem.raw(&mut buffer);
            unsafe {
                const base_addr = intrinsic.mem.raw_addr(base);
                const rem = base_addr % 8;
                var aligned_addr: usize = base_addr;
                if rem != 0 {
                    aligned_addr = base_addr + (8 - rem);
                }
                const ptr = intrinsic.mem.raw_from_addr(aligned_addr);
                if intrinsic.mem.raw_addr(ptr) != aligned_addr {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 1;
                }
                intrinsic.mem.raw_write_u32(ptr, 0, 305419896);
                intrinsic.mem.raw_write_u64(ptr, 8, 123456789012345);
                const sentinel: usize = aligned_addr + 16;
                intrinsic.mem.raw_write_usize(ptr, 16, sentinel);

                if intrinsic.mem.raw_read_u32(ptr, 0) != 305419896 {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 2;
                }
                if intrinsic.mem.raw_read_u64(ptr, 8) != 123456789012345 {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 3;
                }
                if intrinsic.mem.raw_read_usize(ptr, 16) != sentinel {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 4;
                }
            }
            intrinsic.mem.release(move buffer);
            intrinsic.mem.end(move allocator);
            return 42;
        }
        `);
    },
    raw_addr_and_word_ops_require_unsafe(context) {
        const prefix =
            "fn main() -> i32 { var storage: [u8; 32] = [0; 32]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0); const ptr = intrinsic.mem.raw(&mut buffer); ";
        const suffix = " intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }";
        for (const snippet of [
            "const a = intrinsic.mem.raw_addr(ptr);",
            "const p = intrinsic.mem.raw_from_addr(0);",
            "intrinsic.mem.raw_copy(ptr, ptr, 0);",
            "const x = intrinsic.mem.raw_read_usize(ptr, 0);",
            "intrinsic.mem.raw_write_usize(ptr, 0, 1);",
            "const x = intrinsic.mem.raw_read_u64(ptr, 0);",
            "intrinsic.mem.raw_write_u64(ptr, 0, 1);",
            "const x = intrinsic.mem.raw_read_u32(ptr, 0);",
            "intrinsic.mem.raw_write_u32(ptr, 0, 1);",
        ]) {
            const source = `${prefix}${snippet}${suffix}`;
            const output = context.workspace().programCommand(source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(stderr.includes("unsafe"), `${stderr}`);
        }
    },
};
