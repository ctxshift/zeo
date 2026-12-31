import assert from "node:assert/strict";
import { lines, read, rejectWithDiagnostic, succeed, suffix, write, type Suite } from "./support.ts";

export const cases: Suite = {
    executes_resource_transfer_with_runtime_c_inputs(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
resource struct Handle { id: i32 }
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { intrinsic.ownership.assume_released(move handle); }
    return id;
}
fn work(fail: bool) -> Result<Handle, i32> {
    var released = 0;
    defer {
        if fail { if released != 42 { intrinsic.num.assert_exact(i8, 1000); } }
        else { if released != 0 { intrinsic.num.assert_exact(i8, 1000); } }
    }
    const handle = Handle { id: 42 };
    errdefer { released = release(move handle); }
    if fail { return Result.Err(7); }
    return Result.Ok(move handle);
}
fn scenario(input: i32) -> i32 {
    match work(input != 0) {
        Result.Ok(handle) => { return release(move handle); }
        Result.Err(code) => { return code; }
    }
}
fn main() -> i32 { return 0; }
`,
        );
        for (const checks of ["on", "off"]) {
            const generated = workspace.path("generated.c");
            const emit = context.zeo(["emit-c", source, "-o", generated, "--runtime-checks", checks]);
            succeed(emit);
            const code = read(generated);
            const prototype = lines(code)
                .find((line) => line.startsWith("int32_t zeo_") && line.endsWith("(int32_t zeo_v0);"));
            assert.ok(prototype, code);
            const scenario = prototype.slice("int32_t ".length, -"(int32_t zeo_v0);".length);
            const driver = workspace.write("driver.c", `#define main zeo_generated_main
#include "generated.c"
#undef main
int main(int argc, char **argv) { if (argc != 2) return 1; return ${scenario}((int32_t)strtol(argv[1], 0, 10)); }`);
            for (const optimized of [false, true]) {
                const compile = workspace.compileFloatDriver(driver, optimized);
                succeed(compile);
                for (const [input, expected] of [["0", 42], ["1", 7], ["2", 7]] as const) {
                    const run = context.run(workspace.executable(), [input]);
                    assert.equal(run.status, expected, `${checks}/${optimized}: ${run.stderr}`);
                }
            }
        }
    },

    transfers_resources_and_runs_explicit_release(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
resource struct Handle { id: i32 }
struct Pair { first: Handle, second: Handle }
fn acquire(id: i32) -> Handle { return Handle { id: id }; }
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { intrinsic.ownership.assume_released(move handle); }
    return id;
}

fn transfer(handle: Handle) -> Handle { return move handle; }
fn return_from_loop(stop: bool) -> i32 {
    const handle = acquire(9);
    while stop { release(move handle); return 9; }
    return release(move handle);
}
fn main() -> i32 {
    var order = 0;
    {
        const pair = Pair { first: acquire(1), second: transfer(acquire(2)) };
        defer { order = order * 10 + release(move pair.first); }
        defer { order = order * 10 + release(move pair.second); }
        if pair.first.id != 1 || pair.second.id != 2 { return 1; }
    }
    const intentionally_leaked = acquire(3);
    intrinsic.ownership.leak(move intentionally_leaked);
    var initialized: Handle;
    initialized.id = 8;
    initialized.id = 9;
    if release(move initialized) != 9 { return 3; }
    if order != 21 { return 2; }
    if return_from_loop(true) != 9 || return_from_loop(false) != 9 { return 4; }
    var repeated = acquire(4);
    var iteration = 0;
    while iteration < 2 {
        release(move repeated);
        repeated = acquire(4);
        iteration = iteration + 1;
    }
    release(move repeated);
    return 42;
}
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    releases_partial_resources_and_preserves_retry_owners(context) {
        const workspace = context.workspace();
        const source = workspace.source(`
resource struct Handle { id: i32 }
struct Pair { first: Handle, second: Handle }
struct Retry { code: i32, handle: Handle }
fn acquire(id: i32, fail: bool) -> Result<Handle, i32> {
    if fail { return Result.Err(id); }
    return Result.Ok(Handle { id: id });
}
fn release(handle: Handle) -> i32 {
    const id = handle.id;
    unsafe { intrinsic.ownership.assume_released(move handle); }
    return id;
}
fn prepare(fail_second: bool) -> Result<Pair, i32> {
    var order = 0;
    defer {
        if fail_second { if order != 1 { intrinsic.num.assert_exact(i8, 1000); } }
        else { if order != 0 { intrinsic.num.assert_exact(i8, 1000); } }
    }
    var pair: Pair;
    pair.first = try acquire(1, false);
    errdefer { order = order * 10 + release(move pair.first); }
    pair.second = try acquire(2, fail_second);
    errdefer { order = order * 10 + release(move pair.second); }
    return Result.Ok(move pair);
}
fn close_consuming(handle: Handle) -> Result<void, i32> {
    const id = release(move handle);
    return Result.Err(id);
}
fn close_retry(handle: Handle, fail: bool) -> Result<void, Retry> {
    if fail { return Result.Err(Retry { code: 7, handle: move handle }); }
    release(move handle);
    return Result.Ok();
}
fn main() -> i32 {
    match prepare(true) {
        Result.Err(code) => { if code != 2 { return 1; } }
        Result.Ok(pair) => { release(move pair.first); release(move pair.second); return 2; }
    }
    const prepared = prepare(false);
    match move prepared {
        Result.Err(_) => { return 3; }
        Result.Ok(pair) => {
            match close_consuming(move pair.first) { Result.Err(code) => { if code != 1 { release(move pair.second); return 4; } } Result.Ok => {} }
            match close_retry(move pair.second, true) {
                Result.Ok => { return 5; }
                Result.Err(retry) => {
                    if retry.code != 7 { release(move retry.handle); return 6; }
                    match close_retry(move retry.handle, false) {
                        Result.Ok => { return 42; }
                        Result.Err(again) => { release(move again.handle); return 7; }
                    }
                }
            }
        }
    }
}
`);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    rejects_lost_copied_reserved_and_moved_resources(context) {
        const prefix = "resource struct Handle { id: i32 } struct Pair { a: Handle, b: Handle } fn acquire() -> Handle { return Handle { id: 1 }; } fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } } fn fail() -> Result<void,i32> { return Result.Err(7); } ";
        for (const [body, expected] of [
            [
                "fn main() -> i32 { var h = acquire(); var i = 0; while i < 2 { release(move h); i = i + 1; } h.id = 1; release(move h); return 0; }",
                "later loop iteration",
            ],
            [
                "fn main() -> i32 { const h = acquire(); return 0; }",
                "unreleased resource",
            ],
            [
                "fn main() -> i32 { var h = acquire(); h.id = 2; return 0; }",
                "unreleased resource",
            ],
            [
                "fn main() -> i32 { var h: Handle; h.id = 1; return 0; }",
                "unreleased resource",
            ],
            [
                "fn main() -> i32 { var pair: Pair; pair.a.id = 1; pair.b.id = 2; release(move pair.a); return 0; }",
                "unreleased resource",
            ],
            [
                "fn main() -> i32 { const h = acquire(); const copy = h; release(move copy); release(move h); return 0; }",
                "explicit move",
            ],
            [
                "fn main() -> i32 { const h = acquire(); release(move h); return h.id; }",
                "moved value",
            ],
            [
                "fn main() -> i32 { const h = acquire(); release(move h); release(move h); return 0; }",
                "moved value",
            ],
            [
                "fn bad() -> Handle { const h = acquire(); defer release(move h); return move h; } fn main() -> i32 { return 0; }",
                "reserved by unconditional",
            ],
            [
                "fn bad() -> Result<Handle,i32> { const h = acquire(); errdefer release(move h); const transferred = move h; try fail(); return Result.Ok(move transferred); } fn main() -> i32 { return 0; }",
                "moved value",
            ],
            [
                "fn main() -> i32 { var h = acquire(); h = acquire(); release(move h); return 0; }",
                "overwrite an unreleased",
            ],
            [
                "fn main() -> i32 { const h = acquire(); _ = move h; return 0; }",
                "cannot discard a resource",
            ],
            [
                "fn main() -> i32 { const value: Option<Handle> = Option.Some(acquire()); match move value { Option.Some(_) => {} Option.None => {} } return 0; }",
                "owning payload",
            ],
            [
                "fn main() -> i32 { const pair = Pair { a: acquire(), b: acquire() }; release(move pair.a); release(move pair.b); return pair.a.id; }",
                "moved value",
            ],
            [
                "fn main() -> i32 { const h = acquire(); const borrowed = &h; release(move h); return (*borrowed).id; }",
                "live borrow",
            ],
            [
                "fn main() -> i32 { const h = acquire(); intrinsic.ownership.assume_released(move h); return 0; }",
                "requires an unsafe block",
            ],
            [
                "fn main() -> i32 { const h = acquire(); const copies = [move h; 2]; intrinsic.ownership.leak(move copies); return 0; }",
                "cannot be copied",
            ],
        ]) {
            const workspace = context.workspace();
            const source = workspace.source(`${prefix}${body}`);
            const emit = context.zeo(["emit-c", source, "-o", workspace.path("bad.c")]);
            const diagnostic = emit.stderr;
            assert.ok(emit.status !== 0 && diagnostic.includes(expected), `${body}
Expected ${expected}: ${diagnostic}`);
        }
    },

    loose_intrinsics_respect_bindings_and_resource_flow(context) {
        const workspace = context.workspace();
        const source = workspace.path("main.zeo");
        const check = (program: string, diagnostic?: string) => {
            write(source, program);
            const output = context.zeo(["check", source]);
            if (diagnostic === undefined) succeed(output);
            else rejectWithDiagnostic(output, diagnostic);
        };
        const release = `
use intrinsic;
resource struct R { x: i32 }
fn close(v: R) -> void { unsafe { intrinsic.ownership.assume_released(move v); } }
fn main() -> i32 { close(R { x: 1 }); return 42; }
`;
        const requiresUnsafe = "ownership.assume_released requires an unsafe block";
        check(release);
        check(release.replaceAll("use intrinsic;", ""), "unknown function 'intrinsic.ownership.assume_released'");
        check(
            release.replaceAll("unsafe", "const intrinsic = 5; unsafe"),
            "field access requires a record or tuple",
        );
        check(release.replaceAll("unsafe", ""), requiresUnsafe);
        check(
            release.replaceAll("move v);", "move v); intrinsic.ownership.leak(move v);"),
            "use of a moved value or field",
        );
        for (const [importName, name] of [
            ["intrinsic as i", "i.ownership"],
            ["intrinsic.ownership", "ownership"],
            ["intrinsic.ownership as own", "own"],
        ]) {
            const code = release
                .replaceAll("intrinsic.ownership.", `${name}.`)
                .replaceAll("use intrinsic;", `use ${importName};`);
            check(code);
            check(code.replaceAll("unsafe", ""), requiresUnsafe);
        }
        const fixed = `
use intrinsic;
fn main() -> i32 {
    var storage: [u8; 64] = [0; 64];
    var alloc = intrinsic.mem.fixed(&mut storage);
    intrinsic.ownership.leak(move alloc);
    return if intrinsic.text.len("hi") == 2 { 42 } else { 1 };
}
`;
        check(fixed);
        const aliases = fixed
            .replaceAll("intrinsic.mem.", "storage_api.")
            .replaceAll("intrinsic.text.", "strings.")
            .replaceAll(
                "use intrinsic;",
                "use intrinsic; use intrinsic.mem as storage_api; use intrinsic.text as strings;",
            );
        check(aliases);
        const image = workspace.path(`example${suffix}`);
        const build = context.zeo(["build", source, "-o", image]);
        succeed(build);
        assert.equal(context.run(image, []).status, 42);
        check(fixed.replaceAll("&mut storage", "42"), "fixed allocator requires an exclusive reference to a byte array");
        check(fixed.replaceAll("\"hi\"", "42"), "expected Text, found i32");
    },
};
