import assert from "node:assert/strict";
import { join } from "node:path";
import {
    read,
    succeed,
    reject,
    root,
    lines,
    suffix,
    writeSource,
    compileDriver,
    expectPanic,
} from "../support.ts";
import type { Suite } from "../run.ts";

const RAW_SLICE_SOURCE = `
use intrinsic;
fn view<'a, T>(owner: &'a T, data: RawPointer, len: usize) -> Slice<'a> {
    unsafe { return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(owner), data, len); }
}
fn main() -> i32 {
    const owner: u8 = 42;
    unsafe {
        const empty = view::<u8>(&owner, intrinsic.mem.raw_null(), 0);
        if intrinsic.mem.len(empty) != 0
            || intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(empty)) { return 1; }
        const bytes = view::<u8>(&owner, intrinsic.mem.raw_ref(&owner), 1);
        return intrinsic.num.assert_exact(i32, bytes[0]);
    }
}
`;

export const cases: Suite = {
    raw_slice_constructor_normalizes_empty_data_and_checks_nonempty_data(context) {
        const work = context.workspace();
        const valid = work.source(RAW_SLICE_SOURCE);
        const built = work.buildProgram(valid);
        succeed(built);
        assert.equal(work.runExe().status, 42);
        const invalid = work.source(
            RAW_SLICE_SOURCE.replaceAll(
                "view::<u8>(&owner, intrinsic.mem.raw_ref(&owner), 1)",
                "view::<u8>(&owner, intrinsic.mem.raw_null(), 1)",
            ),
        );
        succeed(work.buildProgram(invalid));
        expectPanic(context.run(work.executable()), "null data for non-empty slice");
    },
    raw_slice_constructor_requires_unsafe_and_preserves_the_lease_origin(context) {
        const work = context.workspace();
        for (const [body, expected] of [
            [
                "return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(input), intrinsic.mem.raw_null(), 0);",
                "unsafe block",
            ],
            [
                "const local: u8 = 42; unsafe { return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&local), intrinsic.mem.raw_ref(&local), 1); }",
                "returned borrow is not justified",
            ],
        ]) {
            const source = work.source(
                `use intrinsic; pub fn view<'a>(input: &'a u8) -> Slice<'a> { ${body} } fn main() -> i32 { return 0; }`,
            );
            const checked = context.zeo(["check", source]);
            const error = checked.stderr;
            assert.ok(checked.status === 1 && error.includes(expected), `${error}`);
        }
    },
    bare_and_u8_slice_types_are_interchangeable_and_malformed_args_fail(context) {
        const workspace = context.workspace();
        const valid = workspace.source(`
use intrinsic;
fn accept_const(a: Slice, b: Slice<u8>) -> i32 {
    if intrinsic.mem.len(a) != intrinsic.mem.len(b) { return 1; }
    if !intrinsic.mem.slices_equal(a, b) { return 2; }
    return 0;
}
fn accept_mut(a: SliceMut, b: SliceMut<u8>) -> void {
    a[0] = b[0];
}
fn main() -> i32 {
    var alloc = intrinsic.mem.heap();
    defer intrinsic.mem.end(move alloc);
    var b1 = intrinsic.mem.allocate_heap_or_panic(&alloc, 2, 7);
    defer intrinsic.mem.release(move b1);
    var b2 = intrinsic.mem.allocate_heap_or_panic(&alloc, 2, 9);
    defer intrinsic.mem.release(move b2);
    const s1: Slice<u8> = intrinsic.mem.slice(&b1);
    const s2: Slice = intrinsic.mem.slice(&b1);
    if accept_const(s1, s2) != 0 { return 1; }
    var m1: SliceMut<u8> = intrinsic.mem.slice_mut(&mut b1);
    var m2: SliceMut = intrinsic.mem.slice_mut(&mut b2);
    accept_mut(move m1, move m2);
    return if intrinsic.mem.slice(&b1)[0] == 9 { 42 } else { 2 };
}
`);
        const built = workspace.buildProgram(valid);
        succeed(built);
        assert.equal(workspace.runExe().status, 42);
        for (const bad_ty of ["Slice<'a, 'b>", "Slice<u32, u64>", "SliceMut<'a, 'b>", "SliceMut<u32, u64>"]) {
            const source = workspace.source(`fn bad<'a, 'b>(value: ${bad_ty}) -> void { _ = value; }
fn main() -> i32 { return 0; }
`);
            const output = context.zeo(["check", source]);
            const stderr = output.stderr;
            assert.ok(
                output.status === 1 && stderr.includes("optional lifetime and optional element type"),
                `${bad_ty}: ${stderr}`,
            );
        }
    },
    copies_checked_slices_into_mutable_subslices(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
use intrinsic;
fn main() -> i32 {
    var allocator = intrinsic.mem.heap();
    var input = intrinsic.mem.allocate_heap_or_panic(&allocator, 3, 0);
    var output = intrinsic.mem.allocate_heap_or_panic(&allocator, 6, 0);
    { const bytes = intrinsic.mem.slice_mut(&mut input); bytes[0] = 40; bytes[1] = 1; bytes[2] = 1; }
    intrinsic.mem.copy(intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut output), 2, 3), intrinsic.mem.slice(&input));
    const view = intrinsic.mem.slice(&output);
    const result = intrinsic.num.assert_exact(i32, view[2])
        + intrinsic.num.assert_exact(i32, view[3])
        + intrinsic.num.assert_exact(i32, view[4]);
    intrinsic.mem.release(move output);
    intrinsic.mem.release(move input);
    intrinsic.mem.end(move allocator);
    return result;
}
`);
        const executable = workspace.path(`program${suffix}`);
        const output = context.zeo(["build", source, "-o", executable]);
        succeed(output);
        assert.equal(context.run(executable).status, 42);
    },
    reborrows_exclusive_slices_for_sequential_helpers(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn put(output: &mut SliceMut, index: usize, value: u8) -> void {
    (*output)[index] = value;
}
fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0);
    const output = intrinsic.mem.slice_mut(&mut buffer);
    put(&mut output, 0, 40);
    put(&mut output, 1, 2);
    const result = intrinsic.num.assert_exact(i32, output[0]) + intrinsic.num.assert_exact(i32, output[1]);
    intrinsic.mem.release(move buffer);
    intrinsic.mem.end(move allocator);
    return result;
}
`);
        const executable = workspace.path(`program${suffix}`);
        const output = context.zeo(["build", source, "-o", executable]);
        succeed(output);
        assert.equal(context.run(executable).status, 42);
    },
    borrowed_mutable_slice_exposes_raw_storage(context) {
        const workspace = context.workspace();
        const source = workspace.source(`use intrinsic;
fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0);
    var result = 1;
    {
        const bytes = intrinsic.mem.slice_mut(&mut buffer);
        unsafe { intrinsic.mem.raw_write(intrinsic.mem.raw_slice_mut(&bytes), 0, 42); }
        if bytes[0] == 42 { result = 42; }
    }
    intrinsic.mem.release(move buffer);
    intrinsic.mem.end(move allocator);
    return result;
}
`);
        const executable = workspace.path(`program${suffix}`);
        const output = context.zeo(["build", source, "-o", executable]);
        succeed(output);
        assert.equal(context.run(executable).status, 42);
    },
    rejects_overlapping_and_shared_slice_reborrows(context) {
        const setup =
            "var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); const output = intrinsic.mem.slice_mut(&mut buffer);";
        for (const [body, expected] of [
            [
                "const first = &mut output; const second = &mut output; (*first)[0] = 1; (*second)[1] = 2;",
                "access conflicts with a live borrow",
            ],
            ["const shared = &output; (*shared)[0] = 42;", "cannot mutate through a shared reference"],
            [
                "const first = &mut output; output[0] = 1; (*first)[1] = 2;",
                "access conflicts with a live borrow",
            ],
        ]) {
            const source = `fn main() -> i32 { ${setup} ${body} intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }`;
            const output = context.workspace().programCommand(source, false);
            reject(output);
            assert.ok(output.stderr.includes(expected), `${body}: ${output.stderr}`);
        }
    },
    rejects_invalid_memory_lifetimes_and_raw_access(context) {
        for (const [body, expected] of [
            [
                "const bytes = intrinsic.mem.slice(&buffer); intrinsic.mem.release(move buffer); const x = bytes[0];",
                "live borrow",
            ],
            ["intrinsic.mem.end(move allocator); intrinsic.mem.release(move buffer);", "live borrow"],
            [
                "const duplicate = buffer; intrinsic.mem.release(move duplicate); intrinsic.mem.release(move buffer);",
                "explicit move",
            ],
            [
                "const bytes = intrinsic.mem.slice(&buffer); bytes[0] = 2; intrinsic.mem.release(move buffer);",
                "shared reference",
            ],
            [
                "const raw = intrinsic.mem.raw(&mut buffer); const x = intrinsic.mem.raw_read(raw, 0); intrinsic.mem.release(move buffer);",
                "unsafe block",
            ],
            [
                "const raw = intrinsic.mem.raw(&mut buffer); intrinsic.mem.raw_write(raw, 0, 42); intrinsic.mem.release(move buffer);",
                "unsafe block",
            ],
            [
                "const bytes = intrinsic.mem.slice(&buffer); const raw = intrinsic.mem.raw_slice(bytes); intrinsic.mem.release(move buffer);",
                "unsafe block",
            ],
            [
                "const bytes = intrinsic.mem.slice_mut(&mut buffer); const raw = intrinsic.mem.raw_slice_mut(&bytes); intrinsic.mem.release(move buffer);",
                "unsafe block",
            ],
            [
                "const bytes = intrinsic.mem.slice_mut(&mut buffer); const other = bytes; intrinsic.mem.release(move buffer);",
                "explicit move",
            ],
            [
                "const raw = intrinsic.mem.raw(&mut buffer); storage[0] = 2; intrinsic.mem.release(move buffer);",
                "live borrow",
            ],
            [
                "const other = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 0); intrinsic.mem.release(move other); intrinsic.mem.release(move buffer);",
                "live borrow",
            ],
        ]) {
            const workspace = context.workspace();
            const source = `fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); ${body} intrinsic.mem.end(move allocator); return 0; }`;
            const output = workspace.programCommand(source, false);
            const error = output.stderr;
            assert.ok(
                output.status === 1 && error.includes(expected),
                `${body}: expected ${expected}, got ${error}`,
            );
        }
        for (const [source, expected] of [
            [
                "struct Inner { buffer: Buffer } struct Outer { inner: Inner } fn escape<'a>(input: &'a mut i32) -> Buffer<'a> { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const outer = Outer { inner: Inner { buffer: intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0) } }; const b = move outer.inner.buffer; intrinsic.mem.end(move allocator); return move b; }",
                "live borrow",
            ],
            [
                "fn replace(p: &mut Slice, source: Slice) -> void { *p = source; }",
                "borrowed assignment requires a plain value",
            ],
            [
                "fn replace<'a>(one: Slice<'a>) -> Slice<'a> { var bytes: [u8; 4] = [0; 4]; var buffer = intrinsic.mem.fixed(&mut bytes); var allocated = intrinsic.mem.allocate_or_panic(&mut buffer, 2, 0); const local = intrinsic.mem.slice(&allocated); var value = one; value = local; intrinsic.mem.release(move allocated); intrinsic.mem.end(move buffer); return value; }",
                "live borrow",
            ],
            [
                "fn bad<'a>(p: &'a mut i32) -> Buffer<'a> { var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes); return intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); }",
                "input lifetime relationships",
            ],
            [
                "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes); const raw = intrinsic.mem.allocate_uninit_or_panic(&mut allocator, 4); const buffer = intrinsic.mem.assume_init(move raw); intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); }",
                "unsafe block",
            ],
            [
                "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes); var raw = intrinsic.mem.allocate_uninit_or_panic(&mut allocator, 4); const bytes = intrinsic.mem.slice(&raw); intrinsic.mem.release(move raw); intrinsic.mem.end(move allocator); }",
                "expected &Buffer",
            ],
        ]) {
            const workspace = context.workspace();
            const output = workspace.programCommand(`${source} fn main() -> i32 { return 0; }`, false);
            const error = output.stderr;
            assert.ok(output.status === 1 && error.includes(expected), `expected ${expected}, got ${error}`);
        }
    },
    checks_runtime_slice_bounds_and_explicit_allocation_panics(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn scenario(index: usize, fail: bool) -> i32 {
    var storage: [u8; 4] = [0; 4];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    if fail {
        const impossible = intrinsic.mem.allocate_or_panic(&mut allocator, 9, 0);
        intrinsic.mem.release(move impossible);
        return 1;
    }
    const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 2, 21);
    defer intrinsic.mem.release(move buffer);
    const bytes = intrinsic.mem.slice(&buffer);
    return intrinsic.num.assert_exact(i32, bytes[index]) + 21;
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
            assert.equal(code.includes("slice index out of bounds"), checks === "on");
            const prototype = lines(code).find((line) => {
                return line.startsWith("int32_t zeo_") && line.endsWith("(uintptr_t zeo_v0, bool zeo_v1);");
            });
            assert.ok(prototype, code);
            const symbol = prototype
                .replace(/^int32_t\ /, "")
                .replace(/\(uintptr_t\ zeo_v0,\ bool\ zeo_v1\);+$/, "");
            writeSource(
                driver,
                `#define main zeo_generated_main
#include "generated.c"
#undef main
int main(int argc, char **argv) { if (argc != 3) return 1; return ${symbol}((uintptr_t)strtoul(argv[1], 0, 10), argv[2][0] == '1'); }
`,
            );
            for (const optimized of [false, true]) {
                compileDriver(context, workspace, driver, executable, optimized);
                for (const [index, fail, expected] of [
                    ["0", "0", 42],
                    ["0", "1", 101],
                    ["2", "0", 101],
                ] as const) {
                    if (checks === "off" && index === "2") {
                        continue;
                    }
                    const run = context.exec(executable, [index, fail]);
                    assert.equal(
                        run.status,
                        expected,
                        `checks=${checks}, optimized=${optimized}, index=${index}, fail=${fail}: ${run.stderr}`,
                    );
                    if (expected === 101) {
                        const stderr = run.stderr;
                        const [message, site] =
                            fail === "1"
                                ? ["Zeo panic: allocation failed", "input.zeo:7"]
                                : ["Zeo panic: slice index out of bounds", "input.zeo:14"];
                        let diagnosticLines = lines(stderr);
                        assert.equal(diagnosticLines.shift(), message);
                        assert.ok(diagnosticLines.shift()?.endsWith(site), `${stderr}`);
                    }
                }
            }
        }
    },
    forms_bounded_borrowed_subslices_with_checks_on_and_off(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn main() -> i32 {
    const input: [u8; 3] = [65, 195, 169];
    match intrinsic.text.validate(&input) {
        Result.Ok(value) => {
            const tail = intrinsic.mem.subslice(intrinsic.text.bytes(value), 1, 2);
            match intrinsic.text.validate(tail) {
                Result.Ok(valid) => {
                    const bytes = intrinsic.text.bytes(valid);
                    if intrinsic.text.len(valid) != 2 || bytes[0] != 195 { return 1; }
                }
                Result.Err(error) => { return 2; }
            }
            const continuation = intrinsic.mem.subslice(intrinsic.text.bytes(value), 2, 1);
            match intrinsic.text.validate(continuation) {
                Result.Ok(invalid) => { return 3; }
                Result.Err(error) => {
                    match error { TextError.InvalidUtf8 => {} _ => { return 4; } }
                }
            }
            return 42;
        }
        Result.Err(error) => { return 5; }
    }
}
`);
        for (const checks of ["on", "off"]) {
            const executable = workspace.path(`valid-${checks}.exe`);
            const build = context.zeo(["build", source, "-o", executable, "--runtime-checks", checks]);
            succeed(build);
            assert.equal(context.run(executable).status, 42);
        }
        const invalid = workspace.source(`
fn main() -> i32 {
    const input: [u8; 2] = [65, 66];
    match intrinsic.text.validate(&input) {
        Result.Ok(value) => {
            const outside = intrinsic.mem.subslice(intrinsic.text.bytes(value), 2, 1);
            return intrinsic.num.assert_exact(i32, intrinsic.mem.len(outside));
        }
        Result.Err(error) => { return 1; }
    }
}
`);
        for (const checks of ["on", "off"]) {
            const executable = workspace.path(`invalid-${checks}.exe`);
            const build = context.zeo(["build", invalid, "-o", executable, "--runtime-checks", checks]);
            succeed(build);
            const run = context.exec(executable, []);
            assert.equal(run.status, 101);
            assert.ok(run.stderr.includes("subslice out of bounds"));
        }
    },
    rejects_releasing_subslice_storage_while_borrowed(context) {
        const output = context.workspace().programCommand(
            `
fn main() -> i32 {
    var storage: [u8; 2] = [0; 2];
    var allocator = intrinsic.mem.fixed(&mut storage);
    const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 2, 65);
    const part = intrinsic.mem.subslice(intrinsic.mem.slice(&buffer), 0, 1);
    intrinsic.mem.release(move buffer);
    const result = intrinsic.num.assert_exact(i32, part[0]);
    intrinsic.mem.end(move allocator);
    return result;
}
`,
            false,
        );
        reject(output);
        assert.ok(output.stderr.includes("borrow"));
    },
    slices_equal_compares_byte_slices(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
fn main() -> i32 {
    const a = b"hello";
    const b = b"hello";
    const c = b"world";
    const d = b"hell";
    const empty1 = b"";
    const empty2 = intrinsic.mem.subslice(a, 5, 0);

    if !intrinsic.mem.slices_equal(a, b) { return 1; }
    if intrinsic.mem.slices_equal(a, c) { return 2; }
    if intrinsic.mem.slices_equal(a, d) { return 3; }
    if !intrinsic.mem.slices_equal(empty1, empty2) { return 4; }
    if intrinsic.mem.slices_equal(empty1, d) { return 5; }
    if !intrinsic.mem.slices_equal(intrinsic.mem.subslice(a, 1, 3), intrinsic.mem.subslice(b, 1, 3)) { return 6; }
    return 42;
}
`);
        const executable = workspace.path("slices_equal.exe");
        const build = context.zeo(["build", source, "-o", executable]);
        succeed(build);
        assert.equal(context.run(executable).status, 42);
    },
    portable_slice_search_and_fill(context) {
        context.workspace().runProgram(
            `use intrinsic;
` +
                read(join(root, "tests/fixtures/byte_search.zeo")) +
                "fn main() -> i32 { return probe_bytes(97); }",
        );
    },
};
