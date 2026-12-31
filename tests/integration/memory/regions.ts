import assert from "node:assert/strict";
import { join } from "node:path";
import { read, succeed, root, lines, suffix, writeSource, compileDriver } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    zero_capacity_arena_produces_a_non_null_empty_slice(context) {
        context.workspace().runProgram(`
use intrinsic;
fn main() -> i32 {
    var backing: [u8; 0] = [0; 0];
    var arena = intrinsic.arena.init(&mut backing);
    defer intrinsic.arena.end(move arena);
    var region = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move region);
    match intrinsic.region.allocate(&region, 0, 0) {
        Result.Ok(empty) => {
            if intrinsic.mem.len(empty) != 0 { return 1; }
            unsafe {
                const raw = intrinsic.mem.raw_slice_mut(&empty);
                if intrinsic.mem.raw_is_null(raw) { return 2; }
                intrinsic.mem.raw_copy(raw, intrinsic.mem.raw_null(), 0);
            }
            return 42;
        }
        Result.Err(_) => return 3,
    }
}
`);
    },
    allocates_disjoint_region_bytes_and_resets_after_last_use(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn work() -> Result<i32, AllocError> {
    var backing: [u8; 4] = [0; 4];
    var arena = intrinsic.arena.init(&mut backing);
    defer intrinsic.arena.end(move arena);
    var session = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move session);
    const first = try intrinsic.region.allocate(&session, 2, 0);
    const second = try intrinsic.region.allocate(&session, 2, 0);
    const empty = try intrinsic.region.allocate(&session, 0, 0);
    if intrinsic.mem.len(empty) != 0 { return Result.Ok(1); }
    unsafe {
        if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice_mut(&empty)) { return Result.Ok(1); }
    }
    first[0] = 20;
    second[0] = 22;
    match intrinsic.region.allocate(&session, 1, 0) {
        Result.Ok(unexpected) => { return Result.Ok(1); }
        Result.Err(error) => {}
    }
    const answer = intrinsic.num.assert_exact(i32, first[0]) + intrinsic.num.assert_exact(i32, second[0]);
    intrinsic.region.reset(&mut session);
    const reused = try intrinsic.region.allocate(&session, 4, 7);
    if reused[3] != 7 { return Result.Ok(1); }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
`);
        const executable = workspace.path(`program${suffix}`);
        const output = context.zeo(["build", source, "-o", executable]);
        succeed(output);
        assert.equal(context.run(executable).status, 42);
    },
    reserves_places_borrows_and_takes_region_owners(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
resource struct File { id: i32 }
fn close(file: File) -> i32 { const id = file.id; unsafe { intrinsic.ownership.assume_released(move file); } return id; }
fn work() -> Result<i32, AllocError> {
    var backing = [intrinsic.region.storage(File); 2];
    var arena = intrinsic.arena.owners(&mut backing);
    defer intrinsic.arena.end(move arena);
    var session = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move session);
    const first_slot = try intrinsic.region.reserve_owner(&session);
    const first = intrinsic.region.place(move first_slot, File { id: 20 });
    errdefer { close(intrinsic.region.take(move first)); }
    const second_slot = try intrinsic.region.reserve_owner(&session);
    const second = intrinsic.region.place(move second_slot, File { id: 22 });
    const view = intrinsic.region.borrow(&first);
    if (*view).id != 20 { close(intrinsic.region.take(move first)); close(intrinsic.region.take(move second)); return Result.Ok(1); }
    match intrinsic.region.reserve_owner(&session) {
        Result.Ok(unexpected) => { intrinsic.region.cancel(move unexpected); }
        Result.Err(error) => {}
    }
    const answer = close(intrinsic.region.take(move first)) + close(intrinsic.region.take(move second));
    intrinsic.region.reset(&mut session);
    match intrinsic.region.reserve_owner(&session) { Result.Ok(vacant) => { intrinsic.region.cancel(move vacant); } Result.Err(error) => { return Result.Ok(1); } }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
`);
        const executable = workspace.path(`program${suffix}`);
        const output = context.zeo(["build", source, "-o", executable]);
        succeed(output);
        assert.equal(context.run(executable).status, 42);
    },
    rejects_invalid_region_invalidation_and_view_copies(context) {
        for (const [body, expected] of [
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); intrinsic.region.reset(&mut session); return Result.Ok(intrinsic.num.assert_exact(i32, bytes[0]));",
                "live borrow",
            ],
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); intrinsic.region.end(move session); const x = bytes[0]; intrinsic.arena.end(move arena); return Result.Ok(0);",
                "live borrow",
            ],
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); intrinsic.arena.end(move arena); const x = bytes[0]; intrinsic.region.end(move session); return Result.Ok(0);",
                "live borrow",
            ],
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); backing[0] = 1; const x = bytes[0]; intrinsic.region.end(move session); intrinsic.arena.end(move arena); return Result.Ok(0);",
                "live borrow",
            ],
            [
                "const other = intrinsic.arena.begin(&mut arena); intrinsic.region.end(move other); intrinsic.region.end(move session); intrinsic.arena.end(move arena); return Result.Ok(0);",
                "live borrow",
            ],
            [
                "const result = intrinsic.region.allocate(&session, 2, 0); const duplicate = result;",
                "explicit move",
            ],
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); const duplicate = bytes;",
                "explicit move",
            ],
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); const child = &mut bytes[0]; bytes[0] = 1; const x = *child;",
                "live borrow",
            ],
            [
                "const bytes = try intrinsic.region.allocate(&session, 2, 0); defer { const x = bytes[0]; } intrinsic.region.reset(&mut session);",
                "live borrow",
            ],
        ]) {
            const workspace = context.workspace();
            const output = workspace.programCommand(
                `fn work() -> Result<i32, AllocError> { var backing: [u8; 4] = [0; 4]; var arena = intrinsic.arena.init(&mut backing); errdefer intrinsic.arena.end(move arena); var session = intrinsic.arena.begin(&mut arena); errdefer intrinsic.region.end(move session); ${body} } fn main() -> i32 { return 0; }`,
                false,
            );
            const error = output.stderr;
            assert.ok(
                output.status === 1 && error.includes(expected),
                `${body}: expected ${expected}, got ${error}`,
            );
        }
        const workspace = context.workspace();
        const output = workspace.programCommand(
            "fn escape<'a>(input: &'a i32) -> Result<SliceMut<'a>, AllocError> { var backing: [u8; 4] = [0; 4]; var arena = intrinsic.arena.init(&mut backing); var session = intrinsic.arena.begin(&mut arena); defer intrinsic.region.end(move session); defer intrinsic.arena.end(move arena); return intrinsic.region.allocate(&session, 2, 0); } fn main() -> i32 { return 0; }",
            false,
        );
        assert.ok(output.stderr.includes("input lifetime relationships"));
    },
    rejects_region_resource_loss_and_invalid_handle_access(context) {
        for (const [body, expected] of [
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 }); intrinsic.region.reset(&mut session); close(intrinsic.region.take(move handle));",
                "live borrow",
            ],
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 }); intrinsic.region.end(move session); close(intrinsic.region.take(move handle));",
                "live borrow",
            ],
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 });",
                "unreleased resource owner",
            ],
            ["intrinsic.region.reset(&mut session); intrinsic.region.cancel(move slot);", "live borrow"],
            ["intrinsic.region.borrow(&slot); intrinsic.region.cancel(move slot);", "does not accept"],
            ["intrinsic.region.take(move slot);", "does not accept"],
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 }); intrinsic.region.cancel(move handle);",
                "does not accept",
            ],
            [
                "intrinsic.region.cancel(move slot); const handle = intrinsic.region.place(move slot, File { id: 1 });",
                "moved value",
            ],
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 }); const view = intrinsic.region.borrow(&handle); close(intrinsic.region.take(move handle)); const x = (*view).id;",
                "live borrow",
            ],
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 }); const copy = handle;",
                "explicit move",
            ],
            [
                "const handle = intrinsic.region.place(move slot, File { id: 1 }); const copy = backing; close(intrinsic.region.take(move handle));",
                "live borrow",
            ],
            [
                "const handle = intrinsic.region.place(move slot, try open());",
                "resource temporary would be lost",
            ],
        ]) {
            const workspace = context.workspace();
            const source = `resource struct File { id: i32 } fn close(file: File) -> void { unsafe { intrinsic.ownership.assume_released(move file); } } fn open() -> Result<File, AllocError> { return Result.Err(AllocError.OutOfMemory); } fn work() -> Result<void, AllocError> { var backing = [intrinsic.region.storage(File); 2]; var arena = intrinsic.arena.owners(&mut backing); errdefer intrinsic.arena.end(move arena); var session = intrinsic.arena.begin(&mut arena); errdefer intrinsic.region.end(move session); const slot = try intrinsic.region.reserve_owner(&session); ${body} } fn main() -> i32 { return 0; }`;
            const output = workspace.programCommand(source, false);
            const error = output.stderr;
            assert.ok(
                output.status === 1 && error.includes(expected),
                `${body}: expected ${expected}, got ${error}`,
            );
        }
    },
    preserves_failed_collection_insertions_and_partial_owner_construction(context) {
        const workspace = context.workspace();
        const source = workspace.source(read(join(root, "examples/region_owners.zeo")));
        const executable = workspace.path(`program${suffix}`);
        const generated = workspace.path("generated.c");
        const driver = workspace.path("driver.c");
        for (const checks of ["on", "off"]) {
            const output = context.zeo(["emit-c", source, "-o", generated, "--runtime-checks", checks]);
            succeed(output);
            const code = read(generated);
            const prototype = lines(code).find(
                (line) => line.startsWith("int32_t zeo_") && line.endsWith("(bool zeo_v0);"),
            );
            assert.ok(prototype, code);
            const symbol = prototype.replace(/^int32_t\ /, "").replace(/\(bool\ zeo_v0\);+$/, "");
            writeSource(
                driver,
                `#define main zeo_generated_main
#include "generated.c"
#undef main
int main(int argc, char **argv) { if (argc != 2) return 1; return ${symbol}(argv[1][0] == '1'); }
`,
            );
            for (const optimized of [false, true]) {
                compileDriver(context, workspace, driver, executable, optimized);
                for (const fail of ["0", "1"]) {
                    const run = context.exec(executable, [fail]);
                    assert.equal(
                        run.status,
                        42,
                        `checks=${checks}, optimized=${optimized}, fail=${fail}: ${run.stderr}`,
                    );
                }
            }
        }
    },
    runs_region_exhaustion_and_reuse_with_runtime_inputs(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn scenario(length: usize) -> i32 {
    var backing: [u8; 4] = [0; 4];
    var arena = intrinsic.arena.init(&mut backing);
    defer intrinsic.arena.end(move arena);
    var session = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move session);
    match intrinsic.region.allocate(&session, length, 20) {
        Result.Ok(first) => {
            match intrinsic.region.allocate(&session, 2, 22) {
                Result.Ok(second) => {
                    const answer = intrinsic.num.assert_exact(i32, first[0]) + intrinsic.num.assert_exact(i32, second[0]);
                    intrinsic.region.reset(&mut session);
                    match intrinsic.region.allocate(&session, 4, 7) {
                        Result.Ok(reused) => { if reused[3] == 7 { return answer; } return 1; }
                        Result.Err(error) => { return 2; }
                    }
                }
                Result.Err(error) => { return intrinsic.num.assert_exact(i32, first[0]); }
            }
        }
        Result.Err(error) => {
            match intrinsic.region.allocate(&session, 4, 42) {
                Result.Ok(reused) => { return intrinsic.num.assert_exact(i32, reused[3]); }
                Result.Err(error) => { return 3; }
            }
        }
    }
}
fn main() -> i32 { return 0; }
`);
        const generated = workspace.path("generated.c");
        const driver = workspace.path("driver.c");
        const executable = workspace.path(`driver${suffix}`);
        for (const checks of ["on", "off"]) {
            const emit = context.zeo(["emit-c", source, "-o", generated, "--runtime-checks", checks]);
            succeed(emit);
            const code = read(generated);
            assert.ok(!code.includes("malloc(") && !code.includes("calloc(") && !code.includes("realloc("));
            const prototype = lines(code).find(
                (line) => line.startsWith("int32_t zeo_") && line.endsWith("(uintptr_t zeo_v0);"),
            );
            assert.ok(prototype, code);
            const symbol = prototype.replace(/^int32_t\ /, "").replace(/\(uintptr_t\ zeo_v0\);+$/, "");
            writeSource(
                driver,
                `#define main zeo_generated_main
#include "generated.c"
#undef main
int main(int argc, char **argv) { if (argc != 2) return 1; return ${symbol}((uintptr_t)strtoul(argv[1], 0, 10)); }
`,
            );
            for (const optimized of [false, true]) {
                compileDriver(context, workspace, driver, executable, optimized);
                for (const [length, expected] of [
                    ["2", 42],
                    ["3", 20],
                    ["5", 42],
                ] as const) {
                    const run = context.exec(executable, [length]);
                    assert.equal(
                        run.status,
                        expected,
                        `checks=${checks}, optimized=${optimized}, length=${length}: ${run.stderr}`,
                    );
                }
            }
        }
    },
};
