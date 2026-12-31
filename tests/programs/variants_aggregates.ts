import assert from "node:assert/strict";
import { byteOffset, expectPanic, lines, read, reject, rejectWithDiagnostic, splitOnce, succeed, suffix, write, type Context, type Suite } from "./support.ts";

function assertNativeArrayReturns(context: Context, firstRow: string, secondRow: string) {
    const workspace = context.workspace();
    const source = workspace.source(`
fn probe(n: u8) -> u8 {
    const values: [u8; 1] = [1];
    const index: usize = 1;
    const array: [[u8; 2]; 2] = [${firstRow}, ${secondRow}];
    const row = array[1];
    return row[0];
}
fn main() -> i32 {
    if probe(1) != 17 { return 1; }
    if probe(2) != 0 { return 2; }
    return 0;
}
`);
    const build = workspace.buildProgram(source);
    succeed(build);
    assert.equal(workspace.runExe().status, 0);
}

export const cases: Suite = {
    calls_by_value_methods_on_unit_variants(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
enum BlockSize { Small, Large }
impl BlockSize {
    fn bytes(self: Self) -> i32 {
        return match self { BlockSize.Small => 1, BlockSize.Large => 42 };
    }
    fn same(self: Self) -> Self { return self; }
}
fn main() -> i32 {
    if BlockSize.Large.bytes() != 42 { return 1; }
    return BlockSize.Large.same().bytes();
}
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    enum_variant_receivers_require_a_local_for_borrowing(context) {
        const workspace = context.workspace();
        const declaration = `
enum Choice { Empty, Full }
impl Choice {
    fn read(self: &Self) -> i32 { return 42; }
    fn clear(self: &mut Self) -> void { *self = Choice.Empty; }
    fn snapshot(self: &Self) -> Self { return *self; }
}
`;
        for (const [call, binding] of [
            ["Choice.Full.read();", "const"],
            ["Choice.Full.clear();", "var"],
            ["Choice.Full.snapshot().read();", "const"],
        ]) {
            const source = workspace.source(`${declaration} fn main() -> i32 { ${call} return 0; }`);
            const check = context.zeo(["check", source]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0
                    && stderr.includes("cannot borrow an enum variant temporary as a method receiver")
                    && stderr.includes("E0302")
                    && stderr.includes(`${binding} value = Choice.Full;`), `${call}: ${stderr}`);
        }

        const source = workspace.source(`${declaration}
fn main() -> i32 {
    const choice = Choice.Full;
    var other = choice;
    other.clear();
    return match other { Choice.Empty => choice.read(), Choice.Full => 1 };
}`);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    matches_tagged_variants_and_nested_options(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
enum Reading { Missing, Value(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    match value {
        Reading.Missing => { return 0; }
        Reading.Value(number) => { return number; }
        Reading.Point { x: a, y: b } => { return a + b; }
    }
}
fn optional(ok: bool) -> Option<Reading> {
    if ok { return Option.Some(Reading.Point { y: 30, x: 12 }); }
    return Option.None();
}
fn main() -> i32 {
    const nested: Option<Option<Reading>> = Option.Some(optional(true));
    match nested {
        Option.Some(inner) => {
            match inner {
                Option.Some(value) => { return read(value); }
                Option.None => { return 1; }
            }
        }
        Option.None => { return 2; }
    }
}
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    match_propagation_isolates_resource_values_between_arms(context) {
        const workspace = context.workspace();
        for (const [arms, integerArms] of [
            [
                "Result.Ok(x) => move x, Result.Err(e) => return Result.Ok(try fail(e)),",
                "0 => Handle { id: 42 }, _ => return Result.Ok(try fail(7)),",
            ],
            [
                "Result.Err(e) => return Result.Ok(try fail(e)), Result.Ok(x) => move x,",
                "1 => return Result.Ok(try fail(7)), _ => Handle { id: 42 },",
            ],
        ]) {
            const source = workspace.source(`
use intrinsic;
resource struct Handle { id: i32 }
fn release(x: Handle) -> i32 {
    const id = x.id;
    unsafe { intrinsic.ownership.assume_released(move x); }
    return id;
}
fn make(ok: bool) -> Result<Handle, i32> {
    if ok { return Result.Ok(Handle { id: 42 }); }
    return Result.Err(7);
}
fn fail(e: i32) -> Result<i32, i32> { return Result.Err(e); }
fn by_variant(ok: bool) -> Result<i32, i32> {
    const x = match make(ok) { ${arms} };
    return Result.Ok(release(move x));
}
fn by_integer(n: i32) -> Result<i32, i32> {
    const x = match n { ${integerArms} };
    return Result.Ok(release(move x));
}
fn main() -> i32 {
    match by_variant(false) {
        Result.Ok(_) => return 1,
        Result.Err(e) => { if e != 7 { return 2; } }
    }
    match by_integer(1) {
        Result.Ok(_) => return 3,
        Result.Err(e) => { if e != 7 { return 4; } }
    }
    const answer = match by_variant(true) {
        Result.Ok(n) => n,
        Result.Err(_) => return 5,
    };
    return match by_integer(0) {
        Result.Ok(n) => if n == answer { n } else { 6 },
        Result.Err(_) => 7,
    };
}
`);
            const build = workspace.buildProgram(source);
            succeed(build);
            assert.equal(workspace.runExe().status, 42);
        }
    },

    match_propagation_preserves_pending_operands_on_the_same_path(context) {
        const workspace = context.workspace();
        for (const expression of [
            "use_both(move outer, try fallible())",
            "use_both(move outer, match 0 { _ => { const ready = 1; try fallible() + ready } })",
            "use_both(move outer, match Option.Some(0) { Option.Some(n) => n, Option.None => try fallible() })",
            "use_both(move outer, match try fallible() { _ => 0 })",
            "use_both(match 0 { _ => move outer }, try fallible())",
        ]) {
            const source = workspace.source(`
use intrinsic;
resource struct Handle { id: i32 }
fn fallible() -> Result<i32, i32> { return Result.Err(7); }
fn use_both(x: Handle, n: i32) -> Result<i32, i32> {
    unsafe { intrinsic.ownership.assume_released(move x); }
    return Result.Ok(n);
}
fn bad() -> Result<i32, i32> {
    const outer = Handle { id: 42 };
    return ${expression};
}
fn main() -> i32 { return 0; }
`);
            const check = context.zeo(["check", source]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0
                    && stderr.includes("resource temporary would be lost on propagation")
                    && stderr.includes("E0302")
                    && stderr.includes(expression), `${expression}: ${stderr}`);
        }
    },

    match_exit_rejects_pending_values_abandoned_by_returns(context) {
        const workspace = context.workspace();
        for (const [take, firstOperand, exit, diagnostic] of [
            [
                "take",
                "match acquire() { Result.Ok(h) => move h, Result.Err(e) => return Result.Err(e), }",
                "return Result.Err(19);",
                "resource temporary would be lost on return",
            ],
            [
                "take",
                "match acquire() { Result.Ok(h) => move h, Result.Err(e) => return Result.Err(e), }",
                "tail return fail();",
                "resource temporary would be lost on return",
            ],
            [
                "take_result",
                "fail()",
                "return Result.Err(19);",
                "unhandled Result temporary on return",
            ],
        ]) {
            const source = workspace.source(`
use intrinsic;
resource struct Handle { id: i32 }
fn acquire() -> Result<Handle, i32> { return Result.Ok(Handle { id: 42 }); }
fn fail() -> Result<i32, i32> { return Result.Err(19); }
fn take(h: Handle, n: i32) -> Result<i32, i32> {
    unsafe { intrinsic.ownership.assume_released(move h); }
    return Result.Ok(n);
}
fn take_result(value: Result<i32, i32>, n: i32) -> Result<i32, i32> {
    _ = value;
    return Result.Ok(n);
}
fn main() -> i32 { _ = witness(); return 0; }
fn witness() -> Result<i32, i32> {
    return ${take}(
        ${firstOperand},
        match fail() { Result.Err(_) => { ${exit} } Result.Ok(n) => n, },
    );
}
`);
            const check = context.zeo(["check", source]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0
                    && stderr.includes(diagnostic)
                    && stderr.includes("E0302")
                    && stderr.includes(firstOperand), `${exit}: ${stderr}`);
        }
    },

    match_exit_rejects_pending_values_abandoned_by_loop_jumps(context) {
        const workspace = context.workspace();
        for (const [loopHeader, jump, keyword] of [
            ["while true", "break 'outer;", "break"],
            ["for _i in 0..1", "continue 'outer;", "continue"],
        ]) {
            const source = workspace.source(`
use intrinsic;
resource struct Handle { id: i32 }
fn take(h: Handle, n: i32) -> i32 {
    unsafe { intrinsic.ownership.assume_released(move h); }
    return n;
}
fn main() -> i32 {
    'outer: ${loopHeader} {
        _ = take(Handle { id: 42 }, match 0 {
            _ => {
                while true { ${jump} }
                0
            }
        });
        break;
    }
    return 0;
}
`);
            const check = context.zeo(["check", source]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0
                    && stderr.includes(`resource temporary would be lost on ${keyword}`)
                    && stderr.includes("E0302")
                    && stderr.includes("Handle { id: 42 }"), `${jump}: ${stderr}`);
        }
    },

    match_exit_allows_returned_values_and_loop_local_jumps(context) {
        const workspace = context.workspace();
        const program = `
use intrinsic;
resource struct Handle { id: i32 }
fn make(id: i32) -> Handle { return Handle { id: id }; }
fn by_return(h: Handle) -> Handle {
    return match h.id { 42 => return move h, _ => move h, };
}
fn by_tail_return() -> Handle { tail return make(42); }
fn take(h: Handle, n: i32) -> i32 {
    const id = h.id;
    unsafe { intrinsic.ownership.assume_released(move h); }
    return id + n;
}
fn identity(n: i32) -> i32 { return n; }
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    const total = take(by_return(by_tail_return()), match 0 {
        _ => {
            'local: for _i in 0..2 { continue 'local; }
            TEST_LOOP
            0
        }
    });
    return total;
}
`;
        for (const loopSource of [
            "while true { return match 0 { _ => break }; }",
            "'inside: for _i in 0..1 { comptime if true { break 'inside; } return identity(99); }",
            "'inside: for _i in 0..1 { comptime if true { continue 'inside; } tail return identity(99); }",
            "'inside: for _i in 0..1 { return identity(match 0 { _ => break 'inside }); }",
            "'inside: for _i in 0..1 { return identity(match 0 { _ => continue 'inside }); }",
            "'inside: for _i in 0..1 { tail return identity(match 0 { _ => break 'inside }); }",
            "'inside: for _i in 0..1 { return pair(match 0 { _ => break 'inside }, match 0 { _ => return 99 }); }",
            "'inside: for _i in 0..1 { pair(match identity(match 0 { _ => break 'inside }) { _ => 2 }, match 0 { _ => return 99 }); }",
            "'inside: for _i in 0..1 { match identity(match 0 { _ => break 'inside }) { _ => return 99, } }",
            "'inside: for _i in 0..1 { _ = make(match 0 { _ => break 'inside }); }",
        ]) {
            const source = workspace.source(program.replaceAll("TEST_LOOP", loopSource));
            const emittedSource = workspace.path("output.c");
            const emit = context.zeo(["emit-c", source, "-o", emittedSource]);
            assert.ok(emit.status === 0, `${loopSource}: ${emit.stderr}`);
            const c = read(emittedSource);
            assert.ok(!lines(c).some((line) => line.trim() === "return ;"), `${loopSource}: an operand that exits the loop must not emit a valueless C return`);
            const build = workspace.buildProgram(source);
            assert.ok(build.status === 0, `${loopSource}: ${build.stderr}`);
            assert.equal(workspace.runExe().status, 42, `${loopSource}`);
        }
    },

    match_exit_checks_reachable_call_operands_and_unreachable_argument_types(context) {
        const workspace = context.workspace();
        for (const [operands, diagnosticCode, diagnostic] of [
            [
                "match 0 { _ => return 99 }, match 0 { _ => break 'inside }",
                "E0302",
                "resource temporary would be lost on return",
            ],
            [
                "match n { 0 => break 'inside, _ => n }, match 0 { _ => return 99 }",
                "E0302",
                "resource temporary would be lost on return",
            ],
            [
                "match 0 { _ => break 'inside }, false",
                "E0301",
                "expected i32, found bool",
            ],
            [
                "match pair(0, match 0 { _ => break 'inside }) { _ => false }, 0",
                "E0301",
                "expected i32, found bool",
            ],
        ]) {
            const source = workspace.source(`
use intrinsic;
resource struct Handle { id: i32 }
fn take(h: Handle, n: i32) -> i32 {
    unsafe { intrinsic.ownership.assume_released(move h); }
    return n;
}
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn witness(n: i32) -> i32 {
    return take(Handle { id: 42 }, match 0 {
        _ => {
            'inside: for _i in 0..1 { return pair(${operands}); }
            42
        }
    });
}
fn main() -> i32 { return witness(0); }
`);
            const check = context.zeo(["check", source]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0
                    && stderr.includes(diagnosticCode)
                    && stderr.includes(diagnostic), `${operands}: ${stderr}`);
        }
    },

    match_exit_discards_loop_edges_from_unreachable_call_operands(context) {
        const workspace = context.workspace();
        workspace.runProgram(
            `
use intrinsic;
resource struct Handle { id: i32 }
fn release(h: Handle) -> i32 {
    const id = h.id;
    unsafe { intrinsic.ownership.assume_released(move h); }
    return id;
}
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    const h = Handle { id: 42 };
    'inside: for _i in 0..1 {
        return pair(
            match 0 { _ => break 'inside },
            match 0 { _ => { _ = release(move h); break 'inside; } },
        );
    }
    return release(move h);
}
`,
        );
        workspace.runProgram(
            `
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    var value = 41;
    const read = &value;
    'inside: for _i in 0..1 {
        return pair(match 0 { _ => { value = 42; break 'inside; } }, *read);
    }
    return value;
}
`,
        );
    },

    match_exit_discarded_operand_keeps_no_unreachable_borrow_live(context) {
        const workspace = context.workspace();
        workspace.runProgram(
            `
fn identity(n: i32) -> i32 { return n; }
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    var value = 41;
    const read = &value;
    value = 42;
    'inside: for _i in 0..1 {
        return pair(match 0 { _ => { _ = identity(match 0 { _ => break 'inside }); } }, *read);
    }
    return value;
}
`,
        );
    },

    match_exit_diverging_subject_leaves_no_branch_result_to_store(context) {
        const workspace = context.workspace();
        for (const value of [
            "if i == 0 { match identity(match 0 { _ => break 'inside }) { _ => 2 } } else { 99 }",
            "match i { 0 => match identity(match 0 { _ => break 'inside }) { _ => 2 }, _ => 99, }",
        ]) {
            workspace.runProgram(`
fn identity(n: i32) -> i32 { return n; }
fn main() -> i32 {
    'inside: for i in 0..1 { return ${value}; }
    return 42;
}
`);
        }
    },

    matches_variant_guards_copies_and_loop_exits(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
enum Choice { Number(i32), Pair { values: [i32; 2], enabled: bool }, Empty }
fn evaluate(choice: Choice) -> i32 {
    const result: i32;
    match choice {
        Choice.Number(n) if n < 0 => { result = -n; }
        Choice.Number(n) => { result = n; }
        Choice.Pair { values: a, enabled: enabled } if enabled => { result = a[0] + a[1]; }
        Choice.Pair { values: _, enabled: _ } => { return 1; }
        Choice.Empty => { result = 0; }
    }
    return result;
}
fn main() -> i32 {
    var choice = Choice.Pair { values: [12, 30], enabled: true };
    const copy = choice;
    choice = Choice.Empty;
    if evaluate(choice) != 0 || evaluate(Choice.Number(-42)) != 42 { return 1; }
    const optional = Option.Some(copy);
    var total = 0; var i = 0;
    while i < 3 {
        i = i + 1;
        match Choice.Number(i) {
            Choice.Number(n) if n == 1 => { continue; }
            Choice.Number(n) if n == 3 => { break; }
            _ => { total = total + 1; }
        }
    }
    if total != 1 { return 2; }
    match optional {
        Option.Some(value) => { return evaluate(value); }
        _ => { return 3; }
    }
}
`,
        );
        for (const profile of ["debug", "shipping"]) {
            for (const checks of ["on", "off"]) {
                const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--runtime-checks", checks]);
                succeed(build);
                assert.equal(workspace.runExe().status, 42);
            }
        }
    },

    rejects_invalid_variant_construction_and_matches(context) {
        const workspace = context.workspace();
        for (const [body, diagnostic] of [
            [
                "match Choice.None { Choice.None => { return 0; } }",
                "non-exhaustive",
            ],
            [
                "match Choice.None { _ if true => { return 0; } }",
                "non-exhaustive",
            ],
            [
                "match Choice.Some(1) { Choice.Some(n) if true => { return n; } Choice.None => { return 0; } }",
                "non-exhaustive",
            ],
            [
                "match Choice.None { Other.None => { return 0; } _ => { return 1; } }",
                "expected",
            ],
            [
                "match Choice.None { Choice.Missing => { return 0; } _ => { return 1; } }",
                "unknown enum variant",
            ],
            [
                "match Choice.None { _ => { return 0; } Choice.None => { return 1; } }",
                "unreachable match arm",
            ],
            [
                "match Choice.None { Choice.Some => { return 0; } _ => { return 1; } }",
                "pattern bindings",
            ],
            [
                "match Choice.None { Choice.None(n) => { return n; } _ => { return 1; } }",
                "pattern bindings",
            ],
            [
                "match Choice.None { Choice.Some(a, b) => { return a; } _ => { return 1; } }",
                "pattern bindings",
            ],
            ["const bad = Choice.Some(); return 0;", "number of variant"],
            ["const bad = Choice.None(1); return 0;", "unit variant"],
            ["const bad = Choice.Some(true); return 0;", "expected i32"],
            ["const bad = Choice.Some; return 0;", "requires payload"],
            ["const bad = Choice.Some(1); return bad.0;", "field access"],
            [
                "var bad: Choice; match bad { _ => { return 0; } }",
                "uninitialized",
            ],
            [
                "var result: i32; match Choice.None { Choice.None => { result = 1; } _ => {} } return result;",
                "uninitialized",
            ],
            [
                "match Choice.None { Choice.Some(n) => {} _ => {} } return n;",
                "unknown binding",
            ],
            [
                "match Choice.None { Choice.Some(n) => { n = 2; } _ => {} } return 0;",
                "cannot assign",
            ],
            [
                "const bad: Option<i32> = Option.Some(true); return 0;",
                "expected i32",
            ],
            [
                "const bad: Option<i32> = Option.Unknown(); return 0;",
                "unknown enum variant",
            ],
            ["match true { _ => { return 0; } }", "expected an enum"],
        ]) {
            const source = workspace.source(`enum Choice { None, Some(i32) } enum Other { None } fn main() -> i32 { ${body} }`);
            const build = workspace.buildProgram(source);
            const stderr = build.stderr;
            assert.ok(build.status !== 0 && stderr.includes(diagnostic), `${body}: ${stderr}`);
        }
        for (const [declaration, diagnostic] of [
            ["enum Bad { X, X }", "duplicate enum variant"],
            ["enum Bad { X(Bad) }", "recursive value type has no finite layout"],
            ["enum Bad {}", "empty enums are not supported"],
            ["enum Bad { X() }", "tuple variant needs at least one payload type"],
            ["enum Bad { X(void) }", "aggregate elements require sized values"],
            ["enum Bad {} struct Bad {}", "unsupported type 'Bad': unknown, duplicate, or inaccessible declaration"],
        ]) {
            const source = workspace.source(`${declaration} fn main() -> i32 { return 0; }`);
            rejectWithDiagnostic(workspace.buildProgram(source), diagnostic);
        }
    },

    preserves_variant_visibility_and_option_shadowing(context) {
        const workspace = context.workspace();
        const declaration = "pub enum Answer { Missing, Number(i32), Pair { pub x: i32, pub y: i32 } } pub fn make() -> Answer { return Answer.Pair { x: 12, y: 30 }; }";
        workspace.write("app/lib/answer.zeo", declaration);
        let source = workspace.write("app/main.zeo", "use lib; fn main() -> i32 { match lib.make() { lib.Answer.Missing => { return 1; } lib.Answer.Number(n) => { return n; } lib.Answer.Pair { x: a, y: b } => { return a + b; } } }");
        let build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
        workspace.write("app/lib/answer.zeo", declaration.replaceAll("pub x", "x"));
        build = workspace.buildProgram(source);
        assert.ok(build.status !== 0 && build.stderr.includes("not visible"));

        source = workspace.source("enum Option { None, Some(bool) } fn main() -> i32 { const value = Option.Some(true); match value { Option.Some(yes) if yes => { return 42; } _ => { return 1; } } }");
        build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
        for (const declaration of ["enum i32 { Bad }", "struct bool {}"]) {
            const source = workspace.source(`${declaration} fn main() -> i32 { return 0; }`);
            const build = workspace.buildProgram(source);
            assert.ok(build.status !== 0
                    && build.stderr.includes("built-in type"));
        }
    },

    executes_variant_selection_with_runtime_c_inputs(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
enum Choice { Missing, Number(i32), Pair { x: i32, y: i32 } }
fn choose(n: i32) -> i32 {
    var value: Choice;
    if n < 0 { value = Choice.Missing; }
    else if n == 100 { value = Choice.Pair { x: 12, y: 30 }; }
    else { value = Choice.Number(n); }
    match value {
        Choice.Missing => { return 5; }
        Choice.Number(v) if v == 42 => { return 42; }
        Choice.Number(v) => { return v + 1; }
        Choice.Pair { x: a, y: b } => { return a + b; }
    }
}
fn main() -> i32 { return 0; }
`,
        );
        const generated = workspace.path("generated.c");
        const emit = context.zeo(["emit-c", source, "-o", generated]);
        succeed(emit);
        const code = read(generated);
        const prototype = lines(code)
            .find(line => line.startsWith("int32_t zeo_") && line.endsWith("(int32_t zeo_v0);"));
        assert.ok(prototype, code);
        const choose = prototype.slice("int32_t ".length, -"(int32_t zeo_v0);".length);
        const driver = workspace.write("driver.c", `#define main zeo_generated_main
#include "generated.c"
#undef main
int main(int argc, char **argv) { if (argc != 2) return 1; return ${choose}((int32_t)strtol(argv[1], 0, 10)); }`);
        for (const optimized of [false, true]) {
            const compile = workspace.compileFloatDriver(driver, optimized);
            succeed(compile);
            for (const [input, expected] of [["-1", 5], ["42", 42], ["7", 8], ["100", 42]] as const) {
                const output = context.run(workspace.executable(), [input]);
                assert.equal(output.status, expected);
            }
        }
    },

    constructs_and_copies_structured_values(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
struct Point { x: i32, y: i32 }
struct Shape { points: [Point; 2], extra: (i7, f32) }
fn copy(value: Shape) -> Shape { return value; }
fn main() -> i32 {
    var p: Point;
    p.x = 10;
    p.y = 20;
    var shape = Shape { extra: (3, 0.5), points: [p, Point { y: 9, x: 8 }] };
    const original = copy(shape);
    shape.points[0].x = 100;
    const borrowed = &original;
    if (*borrowed).extra.0 != 3 || original.extra.1 != 0.5 { return 1; }
    return original.points[0].x + original.points[0].y + original.points[1].x + 4;
}
`,
        );
        const output = workspace.buildProgram(source);
        succeed(output);
        assert.equal(workspace.runExe().status, 42);
    },

    tracks_structured_initialization_across_control_flow(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
struct Pair { x: i32, y: i32 }
struct Empty {}
fn choose(ok: bool) -> Pair {
    const p: Pair;
    if ok { p.x = 10; } else { p.x = 11; }
    p.y = 20;
    return p;
}
fn main() -> i32 {
    var matrix: [[i32; 2]; 2];
    matrix[0][0] = 1; matrix[0][1] = 2;
    matrix[1] = [3, 4];
    var p = choose(true);
    { const r = &p; if (*r).x != 10 { return 1; } }
    p.x = 11;
    const empty: [Empty; 0] = [];
    const copied = empty;
    const repeated: [i7; 3] = [2; 3];
    const tuple: ((i32,), bool) = ((6,), true);
    return p.y + p.x + matrix[1][1] + intrinsic.num.assert_exact(i32, repeated[2]) + tuple.0.0 - 1;
}
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    rejects_invalid_structured_construction_and_initialization(context) {
        const cases = [
            ["return 0; const invalid: i32 = true;", "expected i32"],
            [
                "while flag() { break; const invalid: i32 = true; } return 0;",
                "expected i32",
            ],
            [
                "while flag() { continue; const invalid: i32 = true; } return 0;",
                "expected i32",
            ],
            [
                "if flag() { return 0; } else { return 1; } const invalid: i32 = true;",
                "expected i32",
            ],
            ["var p: Pair; p.x = 1; return p.y;", "uninitialized"],
            [
                "var p: Pair; p.x = 1; const copy = p; return 0;",
                "uninitialized",
            ],
            [
                "var p: Pair; p.x = 1; const r = &p; return 0;",
                "uninitialized",
            ],
            [
                "var p: Pair; if flag() { p.x = 1; } p.y = 2; return p.x;",
                "uninitialized",
            ],
            [
                "var p: Pair; while flag() { p.x = 1; break; } return p.x;",
                "uninitialized",
            ],
            ["var p: Pair; p.x = p.y; return 0;", "uninitialized"],
            [
                "var a: [i32; 2]; a[0] = 1; const i: usize = 0; return a[i];",
                "uninitialized",
            ],
            [
                "var a: [i32; 2]; const i: usize = 0; a[i] = 1; return a[0];",
                "uninitialized",
            ],
            ["const p = Pair { x: 1 }; return 0;", "every field"],
            [
                "const p = Pair { x: 1, x: 2 }; return 0;",
                "duplicate field",
            ],
            ["const p = Pair { x: 1, z: 2 }; return 0;", "unknown field"],
            [
                "const p = Pair { x: 1, y: true }; return 0;",
                "expected i32",
            ],
            [
                "const p: Pair; p.x = 1; p.x = 2; return 0;",
                "cannot assign",
            ],
            [
                "const p: Pair; if flag() { p.x = 1; } p.x = 2; return 0;",
                "cannot assign",
            ],
            [
                "const p: Pair; while flag() { p.x = 1; } return 0;",
                "cannot assign",
            ],
            [
                "var p = Pair { x: 1, y: 2 }; const r = &p; p.x = 2; return (*r).x;",
                "live borrow",
            ],
            ["const t = (1, 2); return t.2;", "out of bounds"],
            ["const a = [1, 2]; return a[2];", "out of bounds"],
            [
                "const a = [1, 2]; return a[true];",
                "index must be an integer",
            ],
            ["var p; return 0;", "explicit type"],
            ["const a = [1, true]; return 0;", "expected i32"],
            ["const a: [i32; 3] = [1, 2]; return 0;", "expected"],
            [
                "const p: Pair = Other { x: 1, y: 2 }; return 0;",
                "expected",
            ],
        ];
        const workspace = context.workspace();
        for (const [body, message] of cases) {
            const source = workspace.source(`struct Pair { x: i32, y: i32 } struct Other { x: i32, y: i32 } fn flag() -> bool { return true; } fn main() -> i32 { ${body} }`);
            const build = workspace.buildProgram(source);
            const stderr = build.stderr;
            assert.ok(build.status !== 0 && stderr.includes(message), `${body}: ${stderr}`);
        }
        for (const [declaration, diagnostic] of [
            ["struct Bad { x: Bad }", "recursive value type has no finite layout"],
            ["struct Bad { x: [Bad; 1] }", "recursive value type has no finite layout"],
            ["struct Bad { x: void }", "aggregate elements require sized values"],
            ["struct Bad { x: i32, x: i32 }", "duplicate record field"],
            ["struct Bad {} struct Bad {}", "unsupported type 'Bad': unknown, duplicate, or inaccessible declaration"],
        ]) {
            const source = workspace.source(`${declaration} fn main() -> i32 { return 0; }`);
            rejectWithDiagnostic(workspace.buildProgram(source), diagnostic);
        }
    },

    enforces_structured_visibility_across_modules(context) {
        const workspace = context.workspace();
        workspace.write("app/lib/point.zeo", "pub struct Point { pub x: i32, pub y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }");
        const source = workspace.write(
            "app/main.zeo",
            "use lib; fn main() -> i32 { const p = lib.Point { x: 12, y: 30 }; return lib.sum(p); }",
        );
        let build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
        workspace.write(
            "app/lib/point.zeo",
            "pub struct Point { pub x: i32, y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }",
        );
        build = workspace.buildProgram(source);
        assert.ok(build.status !== 0 && build.stderr.includes("not visible"));
        workspace.write(
            "app/lib/point.zeo",
            "struct Point { pub x: i32, pub y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }",
        );
        rejectWithDiagnostic(workspace.buildProgram(source), "declaration is not visible");
    },

    native_array_element_returns_before_later_elements(context) {
        assertNativeArrayReturns(context,
            "[if n == 1 { return 17; } else { return 0; }, values[index]]",
            "[values[index], values[index]]",
        );
    },

    native_array_repeat_returns_before_later_elements(context) {
        assertNativeArrayReturns(context,
            "[if n == 1 { return 17; } else { return 0; }; 2]",
            "[values[index], values[index]]",
        );
    },

    native_array_repeat_after_early_return_compiles(context) {
        assertNativeArrayReturns(context,
            "[if n == 1 { return 17; } else { return 0; }, values[index]]",
            "[if n == 1 { return 17; } else { return 0; }; 2]",
        );
    },

    guards_structured_indices_and_can_omit_dynamic_checks(context) {
        const workspace = context.workspace();
        for (const [ty, index] of [
            ["i32", "-1"],
            ["u128", "18446744073709551616"],
            ["usize", "2"],
        ]) {
            const source = workspace.source(`fn at(index: ${ty}) -> i32 { const a = [40, 42]; return a[index]; } fn main() -> i32 { return at(${index}); }`);
            const build = workspace.buildProgram(source);
            succeed(build);
            const run = context.run(workspace.executable(), []);
            assert.equal(run.status, 101);
            assert.ok(run.stderr.includes("array index out of bounds"));
        }
        const source = workspace.source("fn at(index: usize) -> i32 { var a = [40, 1]; a[index] = 42; return a[index]; } fn main() -> i32 { return at(1); }");
        for (const profile of ["debug", "shipping"]) {
            for (const checks of ["on", "off"]) {
                const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile, "--runtime-checks", checks]);
                succeed(build);
                assert.equal(workspace.runExe().status, 42);
            }
        }
    },

    renders_structured_source_diagnostics_and_validated_repairs(context) {
        const workspace = context.workspace();
        const text = "/* café */\r\nfn main() -> i32 {\r\n\treturn true;\r\n}\r\nfn other() -> i32 { return missing; }\r\n";
        const source = workspace.source(text);
        const diagnose = () => {
            return context.zeo(["build", source, "-o", workspace.executable(), "--diagnostic-format=json"], { env: { "CC": "" } });
        };
        const output = diagnose();
        reject(output);
        const report = JSON.parse(output.stderr);
        const errors = report["diagnostics"];
        assert.ok(Array.isArray(errors), output.stderr);
        assert.equal(errors.length, 2, `${report}`);
        assert.equal(errors[0]["code"], "E0301");
        const primary = errors[0]["primary"];
        assert.equal(primary["byte_start"], byteOffset(text, "true"));
        assert.equal(primary["byte_end"], byteOffset(text, "true") + 4);
        assert.equal(primary["line"], 3);
        assert.equal(primary["column"], 9);
        assert.equal(errors[0]["related"][0]["byte_start"], byteOffset(text, "i32"));
        assert.equal(errors[1]["code"], "E0201");
        assert.deepEqual(diagnose().stderrBytes, output.stderrBytes);
        const terminal = workspace.buildProgram(source).stderr;
        assert.ok(terminal.includes("return true;") && terminal.includes("^^^^"), `${terminal}`);
        assert.ok(terminal.includes("return type declared here"), `${terminal}`);
        const broken = "fn main() -> i32 { return 42 }";
        workspace.source(broken);
        const repair = JSON.parse(diagnose().stderr);
        const suggestion = repair["diagnostics"][0]["suggestions"][0];
        assert.equal(suggestion["applicability"], "machine-applicable");
        const bytes = Buffer.from(broken);
        assert.equal(typeof suggestion.replacement, "string");
        const { byte_start: start, byte_end: end } = suggestion;
        assert.ok(Number.isSafeInteger(start) && Number.isSafeInteger(end) && 0 <= start && start <= end && end <= bytes.length);
        const repaired = Buffer.concat([bytes.subarray(0, start), Buffer.from(suggestion.replacement), bytes.subarray(end)]).toString("utf8");
        workspace.source(repaired);
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    validates_structured_layout_and_indices_in_independent_c(context) {
        const workspace = context.workspace();
        const source = workspace.source("struct Value { flag: bool, small: u7, wide: i128 } fn sample() -> Value { return Value { flag: true, small: 42, wide: -170141183460469231731687303715884105728 }; } fn at(index: u128) -> i32 { const a = [40, 42]; return a[index]; } fn main() -> i32 { return 0; }");
        const generated = workspace.path("generated.c");
        for (const checks of ["on", "off"]) {
            const emit = context.zeo(["emit-c", source, "-o", generated, "--runtime-checks", checks]);
            succeed(emit);
            const code = read(generated);
            assert.equal(code.includes("zeo_bounds_failure"), checks === "on");
            const prototype = lines(code).find(line => line.startsWith("zeo_type_") && line.endsWith("(void);"));
            assert.ok(prototype, code);
            const [ty, sample] = splitOnce(prototype.slice(0, -"(void);".length), " ");
            const atPrototype = lines(code).find(line => line.startsWith("int32_t zeo_") && line.endsWith("(zeo_wide zeo_v0);"));
            assert.ok(atPrototype, code);
            const at = atPrototype.slice("int32_t ".length, -"(zeo_wide zeo_v0);".length);
            const driver = workspace.write("driver.c", `
        #define main zeo_generated_main
        #include "generated.c"
        #undef main
        #include <stddef.h>
        _Static_assert(offsetof(${ty}, f2) % _Alignof(zeo_wide) == 0, "wide field alignment");
        _Static_assert(sizeof(${ty}) % _Alignof(${ty}) == 0, "array element alignment");
        int main(int argc, char **argv) {
            if (argc != 3) return 1;
            ${ty} values[2]; values[0] = ${sample}(); values[1] = values[0];
            values[0].f1 = 0;
            if (!values[1].f0 || values[1].f1 != 42 || values[1].f2.lo != 0 || values[1].f2.hi != UINT64_C(9223372036854775808)) return 2;
            zeo_wide index = { strtoull(argv[1], 0, 10), strtoull(argv[2], 0, 10) };
            return ${at}(index);
        }
        `);
            for (const optimized of [false, true]) {
                const compile = workspace.compileFloatDriver(driver, optimized);
                succeed(compile);
                const run = context.run(workspace.executable(), ["1", "0"]);
                assert.equal(run.status, 42);
                if (checks === "on") {
                    for (const index of [["2", "0"], ["1", "1"]]) {
                        const run = context.run(workspace.executable(), [...index]);
                        expectPanic(run, "array index out of bounds");
                    }
                }
            }
        }
    },

    supports_bare_struct_literals_shorthand_and_unreserved_new(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
use intrinsic;
struct Point { x: i32, y: i32 }
struct Pair<T, U> { first: T, second: U }
struct Fixed<T, comptime Enabled: bool> { items: [T; 1] }
struct BoxNew { new: i32 }
enum Expr { Lit(i32), Point { x: i32, y: i32 } }

impl BoxNew {
    pub fn new(v: i32) -> Self { return BoxNew { new: v }; }
}

fn new(v: i32) -> i32 { return v + 1; }

fn eval(e: Expr, flag: bool, limit: i32) -> i32 {
    if flag {
        const x = 1;
        const y = 2;
        const p = Point { x, y: y + 1 };
        const q = Point { x: 4, y };
        var sum = p.x + p.y + q.x + q.y;
        while flag && (Point { x: 1, y: 2 }).x == 0 {
            sum = sum + 1;
        }
        for i in 0..limit {
            sum = sum + i;
        }
        return sum;
    }
    if (Point { x: 1, y: 2 }).y != 2 {
        return 0;
    }
    return match e {
        Expr.Lit(v) => v,
        Expr.Point { x, y } => x + y,
    };
}

fn check_local_new(v: i32) -> i32 {
    const new: i32 = v;
    return new;
}

fn main() -> i32 {
    const val = check_local_new(10);
    const boxed = BoxNew.new(val);
    const pair = Pair::<i32, bool> { first: 5, second: true };
    const fixed = Fixed::<i32, true> { items: [7] };
    const a = eval(Expr.Point { x: 3, y: 4 }, true, 2);
    const b = eval(Expr.Point { x: 3, y: 4 }, false, 0);
    if !pair.second { return 1; }
    if a != 10 + 1 { return 2; }
    if b != 7 { return 3; }
    if new(boxed.new) != 11 { return 4; }
    if fixed.items[0] != 7 { return 5; }
    return 42;
}
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);

        const bad = workspace.source(
            `
use intrinsic;
resource struct Handle { id: i32 }
struct Session { handle: Handle, id: i32 }
fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } }
fn main() -> i32 {
    const handle = Handle { id: 1 };
    const s = Session { handle, id: 2 };
    release(move s.handle);
    return 0;
}
`,
        );
        rejectWithDiagnostic(workspace.buildProgram(bad), "non-copy resource or exclusive reference transfer requires explicit move");

        const headerStruct = workspace.source(
            `
struct Cond { ok: bool }
fn main() -> i32 {
    if Cond { ok: true }.ok { return 1; }
    return 0;
}
`,
        );
        rejectWithDiagnostic(workspace.buildProgram(headerStruct), "expected ';'");
    },

    supports_tuple_structs_visibility_resources_generics_and_c_abi(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
use intrinsic;
struct Marker();
struct Port(u16);
struct Color(u8, u8, u8);
struct Pair<T, U>(T, U);
struct Inner(i32);
struct Outer(Inner);
resource struct Fd(private i32);
local struct ThreadId(u64);
repr(C) struct RawPort(pub u16);

impl Port {
    pub fn raw(self: Self) -> u16 { return self.0; }
}

impl Fd {
    pub fn open(v: i32) -> Self { return Fd(v); }
    pub fn close(self: Self) -> i32 {
        const raw = self.0;
        unsafe { intrinsic.ownership.assume_released(move self); }
        return raw;
    }
}

fn make_pair_explicit<T, U>(a: T, b: U) -> Pair<T, U> {
    return Pair::<T, U>(move a, move b);
}

fn make_pair_inferred<T, U>(a: T, b: U) -> Pair<T, U> {
    return Pair(move a, move b);
}

export C fn c_echo_port(port: RawPort) -> RawPort {
    return port;
}

fn main() -> i32 {
    const m = Marker();
    _ = m;
    var p: Port;
    p.0 = 80;
    if Port(443).raw() != 443 || Port(12).0 != 12 { return 1; }
    const color = Color(1, 2, 3);
    if color.0 + color.1 + color.2 != 6 { return 2; }
    if Outer(Inner(21)).0.0 != 21 { return 3; }
    const g1 = Pair::<i32, bool>(10, true);
    const g2: Pair<i32, bool> = Pair(11, false);
    const g3 = make_pair_explicit::<i32, u16>(5, 6);
    const g4 = make_pair_inferred::<i32, u16>(7, 8);
    if !g1.1 || g2.1 { return 4; }
    if g1.0 + g2.0 + g3.0 + g4.0 != 33 { return 5; }
    const tid = ThreadId(99);
    if tid.0 != 99 { return 6; }
    const raw = RawPort(8080);
    if c_echo_port(raw).0 != 8080 { return 7; }
    const fd = Fd.open(9);
    if Fd.close(move fd) != 9 { return 8; }
    if p.0 == 80 && g3.1 + g4.1 == 14 { return 42; }
    return 9;
}
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);

        const generatedC = workspace.path("tuple_c.c");
        const emit = context.zeo(["emit-c", source, "-o", generatedC]);
        succeed(emit);
        const cText = read(generatedC);
        assert.ok(cText.includes("uint16_t f0;"), `${cText}`);

        for (const [badSource, expected] of [
            [
                "struct Port(u16); fn main() -> i32 { const p = Port { f0: 80 }; return 0; }",
                "tuple struct requires positional construction",
            ],
            [
                "struct Point { x: i32 } fn main() -> i32 { const p = Point(1); return 0; }",
                "named struct requires brace construction",
            ],
            [
                "struct Pair(i32, i32); fn main() -> i32 { const p = Pair(1); return 0; }",
                "expected 2 arguments, found 1",
            ],
            [
                "struct Port(u16); schema S = reflect.fields(Port); fn main() -> i32 { return 0; }",
                "field reflection requires a named record",
            ],
            [
                "use intrinsic; local struct ThreadId(u64); fn main() -> i32 { const t = ThreadId(1); intrinsic.thread.require_send(&t); return 0; }",
                "thread-affine",
            ],
            [
                "resource struct Fd(i32); fn main() -> i32 { const f = Fd(1); return 0; }",
                "Fd",
            ],
        ]) {
            const bad = workspace.source(badSource);
            const fail = workspace.buildProgram(bad);
            const stderr = fail.stderr;
            assert.ok(fail.status !== 0 && stderr.includes(expected), `${badSource}: ${stderr}`);
        }

        workspace.write(
            "pkg/package.toml",
            `manifest-version = 1
[package]
name = "tuple-vis"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
`,
        );
        workspace.write(
            "pkg/src/net/port.zeo",
            `pub struct Port(private u16);
impl Port {
    pub fn new(raw: u16) -> Self { return Port(raw); }
    pub fn raw(self: Self) -> u16 { return self.0; }
}
`,
        );
        workspace.write(
            "pkg/src/net/port_test.zeo",
            `use intrinsic;
test "paired tuple field" {
    const p = Port(80);
    intrinsic.test.expect(p.0 == 80);
}
`,
        );
        workspace.write(
            "pkg/src/app/main.zeo",
            `use net;
fn main() -> i32 {
    const p = net.Port.new(42);
    match p.raw() {
        42 => { return 42; }
        _ => { return 1; }
    }
}
`,
        );
        const manifest = workspace.path("pkg/package.toml");
        const testRun = context.zeo(["test", "package.toml", "--target", "app"], { cwd: workspace.path("pkg") });
        assert.ok(testRun.status === 0, `stdout:
${testRun.stdout}
stderr:
${testRun.stderr}`);
        const exe = workspace.path(`pkg/app${suffix}`);
        const pkgBuild = context.zeo(["build", manifest, "-o", exe, "--target", "app"]);
        succeed(pkgBuild);
        assert.equal(context.run(exe, []).status, 42);

        for (const badMain of [
            `use net;
fn main() -> i32 { const p = net.Port(80); return 0; }
`,
            `use net;
fn main() -> i32 { const p = net.Port.new(80); if p.0 == 80 { return 1; } return 0; }
`,
        ]) {
            workspace.write("pkg/src/app/main.zeo", badMain);
            const check = context.zeo(["check", manifest, "--target", "app"]);
            assert.ok(check.status !== 0
                    && check.stderr.includes("not visible"), `${badMain}: ${check.stderr}`);
        }
    },
};
