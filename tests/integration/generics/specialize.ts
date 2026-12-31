import assert from "node:assert/strict";
import { read, succeed, reject, compileGeneric } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    specializes_generic_value_records(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
struct Pair<T, U> { first: T, second: U }
fn make_pair<T, U>(first: T, second: U) -> Pair<T, U> {
    return Pair::<T, U> { first: move first, second: move second };
}
fn main() -> i32 {
    const first = make_pair::<i32, bool>(42, true);
    const second = Pair::<bool, i32> { first: false, second: 9 };
    if !first.second || second.first { return 1; }
    return first.first;
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    specializes_generic_value_enums(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
enum Maybe<T> { None, Some(T) }
fn main() -> i32 {
    const value: Maybe<i32> = Maybe.Some(42);
    match value {
        Maybe.Some(number) => { return number; }
        Maybe.None => { return 1; }
    }
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    rejects_invalid_generic_value_specializations(context) {
        for (const [source, message] of [
            [
                "struct Box<T> { value: T } fn main() -> i32 { const item = Box { value: 1 }; return 0; }",
                "expects 1 type arguments",
            ],
            [
                "struct Box<T> { value: T } fn main() -> i32 { const item = Box::<i32, bool> { value: 1 }; return 0; }",
                "expects 1 type arguments",
            ],
            ["struct Box<T, T> { value: T } fn main() -> i32 { return 0; }", "duplicate type parameter"],
        ]) {
            const workspace = context.workspace();
            const output = compileGeneric(context, workspace, source, "emit-c");
            reject(output);
            assert.ok(output.stderr.includes(message));
        }
    },
    specializes_constrained_functions_and_value_parameters(context) {
        const workspace = context.workspace();
        const result = compileGeneric(
            context,
            workspace,
            `
interface Measure { fn measure(value: &Self) -> i32; }
impl Measure for i32 { fn measure(value: &Self) -> i32 { return *value; } }
struct Count { value: i32 }
impl Measure for Count { fn measure(value: &Self) -> i32 { return (*value).value; } }
fn score<T: Measure, comptime Bonus: i32>(value: &T) -> i32 {
    return T.measure(value) + Bonus;
}


fn main() -> i32 {
    const number = 20;
    const count = Count { value: 21 };
    return score::<i32, comptime 1>(&number) + score::<Count, comptime 0>(&count);
}
`,
            "build",
        );
        succeed(result);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    checks_unused_generic_bodies_and_explicit_contracts(context) {
        for (const [source, expected] of [
            ["fn bad<T>(value: &T) -> i32 { return T.secret(value); }", "not declared"],
            ["fn bad<T>(value: &T) -> i32 { return (*value).hidden; }", "field"],
            ["fn bad<T>(value: T) -> T { return value; }", "explicit move"],
            ["fn bad<T>(value: T) -> void {}", "resource"],
            ["fn bad<T>(value: &T) -> i32 { return *value + 1; }", "non-copy"],
            [
                "interface I { fn read(value: &Self) -> i32; } impl I for i32 { fn read(value: &Self) -> bool { return true; } }",
                "signature",
            ],
            ["interface I { fn read(value: &Self) -> i32; } impl I for i32 {}", "missing"],
            ["interface I {} impl I for i32 {} impl I for i32 {}", "overlapping"],
            ["fn bad<T, T>(value: &T) -> void {}", "duplicate generic"],
            ["fn same<T>() -> void {} fn same<U>() -> void {}", "duplicate function"],
            ["fn same<T>() -> void {} fn same() -> void {}", "duplicate function"],
            ["interface I {} interface I {}", "duplicate interface"],
            ["interface I { fn missing(value: &Self) -> Unknown; }", "Unknown"],
            [
                "interface I { fn pick<'a, 'b>(a: &'a Self, b: &'b Self) -> &'a Self; } impl I for i32 { fn pick<'a, 'b>(a: &'a Self, b: &'b Self) -> &'b Self { return b; } }",
                "signature",
            ],
            ["fn bad<comptime N: i32>() -> void { const N = 1; }", "shadow"],
            [
                "fn callee<comptime N: i32>() -> void {} fn bad<T>(runtime: i32) -> void { callee::<comptime runtime>(); }",
                "declared comptime",
            ],
        ]) {
            const workspace = context.workspace();
            const result = compileGeneric(
                context,
                workspace,
                `${source} fn main() -> i32 { return 0; }`,
                "emit-c",
            );
            const error = result.stderr;
            assert.ok(result.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
    specializes_nested_calls_with_resource_and_borrow_contracts(context) {
        const workspace = context.workspace();
        const result = compileGeneric(
            context,
            workspace,
            `
resource struct Handle { value: i32 }
interface Finish { fn finish(value: Self) -> i32; }
impl Finish for Handle {
    fn finish(value: Self) -> i32 {
        const result = value.value;
        unsafe { intrinsic.ownership.assume_released(move value); }
        return result;
    }
}
fn identity<T>(value: T) -> T { return move value; }
fn borrow<'a, T>(value: &'a T) -> &'a T { return value; }
fn finish<T: Finish>(value: T) -> i32 { return T.finish(move value); }
fn forward<T: Finish>(value: T) -> i32 { return finish::<T>(move value); }
fn add<comptime Amount: u8>(value: u8) -> u8 { return value + Amount; }
fn more<comptime Amount: u8>(value: u8) -> u8 { return add::<comptime Amount>(value); }
fn main() -> i32 {
    if more::<comptime 1>(40) != 41 { return 1; }
    const h = identity::<Handle>(Handle { value: 41 });
    const value = 1;
    const p = borrow::<i32>(&value);
    return forward::<Handle>(move h) + *p;
}
`,
            "build",
        );
        succeed(result);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    rejects_unsatisfied_or_invalid_specializations(context) {
        for (const [declarations, body, expected] of [
            [
                "interface I {} fn use_it<T: I>(x: &T) -> i32 { return 0; }",
                "const x = 1; return use_it::<i32>(&x);",
                "required interface",
            ],
            [
                "fn value<comptime N: u8>() -> i32 { return 0; }",
                "return value::<comptime 256>();",
                "literal matching",
            ],
            [
                "fn value<comptime N: bool>() -> i32 { return 0; }",
                "return value::<comptime 1>();",
                "literal matching",
            ],
            [
                "fn value<comptime N: i32>() -> i32 { return N; }",
                "const n = 1; return value::<comptime n>();",
                "literal matching",
            ],
            ["fn value<T>() -> i32 { return 0; }", "return value::<comptime 1>();", "argument kind"],
            ["fn value<T>() -> i32 { return 0; }", "return value::<i32, i64>();", "argument count"],
            [
                "interface I {} fn target<T: I>(x: &T) -> void {} fn bad<T>(x: &T) -> void { target::<T>(x); }",
                "return 0;",
                "required interface",
            ],
            [
                "fn target<comptime N: u8>() -> void {} fn bad<comptime N: i32>() -> void { target::<comptime N>(); }",
                "return 0;",
                "argument type",
            ],
        ]) {
            const workspace = context.workspace();
            const result = compileGeneric(
                context,
                workspace,
                `${declarations} fn main() -> i32 { ${body} }`,
                "emit-c",
            );
            const error = result.stderr;
            assert.ok(result.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
    specializes_structural_values_and_order_independent_implementations(context) {
        const workspace = context.workspace();
        const result = compileGeneric(
            context,
            workspace,
            `
interface I { fn get(value: &Self) -> i32; }
fn constant<T: I>(value: &T) -> i32 { return 42; }
impl I for i32 { fn get(value: &Self) -> i32 { return constant::<i32>(value); } }
fn read<T: I>(value: &T) -> i32 { return T.get(value); }
fn identity<T>(value: T) -> T { return move value; }
fn main() -> i32 {
    const pair = identity::<(i32, i32)>((19, 23));
    const array = identity::<[i32; 2]>([19, 23]);
    if pair.0 + array[1] != 42 { return 1; }
    return read::<i32>(&pair.0);
}
`,
            "build",
        );
        succeed(result);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    rejects_changed_capability_lifetimes_and_shadowed_comptime_parameters(context) {
        for (const [source, expected] of [
            [
                "interface Pick { fn pick<'a, 'b>(value: &Self, a: Slice<'a>, b: Slice<'b>) -> Slice<'a>; } impl Pick for i32 { fn pick<'a, 'b>(value: &Self, a: Slice<'a>, b: Slice<'b>) -> Slice<'b> { return b; } } fn main() -> i32 { return 0; }",
                "signature",
            ],
            [
                "fn get<comptime N: i32>() -> i32 { return N; } fn f<comptime N: i32>(x: Option<i32>) -> i32 { match x { Option.Some(N) => { return get::<comptime N>(); } Option.None => { return 0; } } } fn main() -> i32 { return f::<comptime 1>(Option.Some(42)); }",
                "shadow",
            ],
        ]) {
            const workspace = context.workspace();
            const result = compileGeneric(context, workspace, source, "emit-c");
            const error = result.stderr;
            assert.ok(result.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
};
