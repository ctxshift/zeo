import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { read, succeed, reject, root, cCompiler, isMsvc, suffix, lines, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

function compareManualTable(
    context: Context,
    workspace: ReturnType<Context["workspace"]>,
    generated: string,
): void {
    const declaration = lines(generated).find(
        (line) => line.startsWith("typedef struct {") && line.includes("data; const "),
    );
    assert.ok(declaration, generated);
    const view = declaration.trim().split(/\s+/).at(-1)?.replace(/;$/, "");
    assert.ok(view, declaration);
    const driver = workspace.write(
        "manual.c",
        `
#define main zeo_run
#include "output.c"
#undef main
typedef struct { int32_t (*read)(const void *); int32_t (*bias)(const void *); } ManualTable;
typedef struct { const void *data; const ManualTable *table; } ManualView;
_Static_assert(sizeof(${view}) == sizeof(ManualView), "view equals manual two-pointer storage");
static int32_t manual_first(const void *data) { return *(const int32_t *)data; }
static int32_t manual_second(const void *data) { return *(const int32_t *)data + 1; }
static int32_t manual_bias(const void *data) { (void)data; return 1; }
static const ManualTable first_table = { manual_first, manual_bias };
static const ManualTable second_table = { manual_second, manual_bias };
static int32_t consume(ManualView view) { return view.table->read(view.data) + view.table->bias(view.data); }
int main(void) { int32_t first = 20, second = 19; ManualView a = { &first, &first_table }, b = { &second, &second_table }; return zeo_run() == 42 && consume(a) + consume(b) == 42 ? 42 : 1; }
`,
    );
    const compiler = cCompiler();
    const output = workspace.path(`manual${suffix}`);
    const args = isMsvc(compiler)
        ? ["/nologo", "/std:c11", "/O2", `/Fe${output}`]
        : ["-std=c11", "-pedantic-errors", "-O2", "-o", output];
    succeed(context.exec(compiler, [...args, driver], { cwd: workspace.directory }));
    assert.equal(context.run(output).status, 42);
}

const READERS = `
interface Reader {
    type Output;
    const BIAS: i32 = 1;
    fn read(value: &Self) -> Self.Output;
    fn bias(value: &Self) -> i32 { return Self.BIAS; }
    fn duplicate(value: &Self) -> Self;
}
struct First { value: i32 }
struct Second { value: i32 }
impl Reader for First {
    type Output = i32;
    fn read(value: &Self) -> i32 { return (*value).value; }
    fn duplicate(value: &Self) -> Self { return First { value: (*value).value }; }
}
impl Reader for Second {
    type Output = i32;
    fn read(value: &Self) -> i32 { return (*value).value + 1; }
    fn duplicate(value: &Self) -> Self { return Second { value: (*value).value }; }
}
`;

export const cases: Suite = {
    selects_borrowed_implementations_with_bound_types_and_constant_accessors(context) {
        const work = context.workspace();
        const source = `${READERS}${`
fn choose<'a>(first: bool, a: &'a First, b: &'a Second) -> View<'a, Reader, i32> {
    if first { return dyn Reader(a); }
    return dyn Reader(b);
}
fn use_view(value: View<Reader, i32>) -> i32 { return value.read() + value.bias(); }
fn main() -> i32 {
    const first = First { value: 20 };
    const second = Second { value: 19 };
    return use_view(choose(true, &first, &second)) + use_view(choose(false, &first, &second));
}
`}`;
        work.runProgram(source);
        const output = work.programCommand(source, false);
        succeed(output);
        const c = read(work.path("output.c"));
        assert.ok(c.includes(".table->m0("));
        assert.ok(c.includes("const void * data; const "));
        assert.ok(c.includes("static const zeo_type_"));
        assert.ok(!c.includes("malloc("));
        assert.ok(!c.includes("zeo_fixed_allocate("));
        compareManualTable(context, work, c);
    },
    invokes_exclusive_views_without_copying_or_allocating(context) {
        const work = context.workspace();
        work.runProgram(`
interface Counter {
    fn add(value: &mut Self, amount: i32) -> void;
    fn read(value: &Self) -> i32;
}
struct Number { value: i32 }
impl Counter for Number {
    fn add(value: &mut Self, amount: i32) -> void { (*value).value = (*value).value + amount; }
    fn read(value: &Self) -> i32 { return (*value).value; }
}
fn operate(view: ViewMut<Counter>) -> i32 { view.add(intrinsic.comptime.eval(1 + 1)); return view.read(); }
fn main() -> i32 {
    var number = Number { value: 40 };
    const view = dyn Counter(&mut number);
    return operate(move view);
}
`);
    },
    rejects_view_escapes_conflicts_unbound_types_and_static_only_calls(context) {
        for (const [body, expected] of [
            [
                "interface Recursive { fn call(value: &Self, other: View<Recursive>) -> i32; } fn use_view(view: View<Recursive>) -> i32 { return view.call(view); } fn main() -> i32 { return 0; }",
                "static-only",
            ],
            [
                "fn main() -> i32 { var first = First { value: 20 }; const view = dyn Reader(&mut first); const copied = view; return copied.read(); }",
                "explicit move",
            ],
            [
                "fn main() -> i32 { const first = First { value: 20 }; const view = dyn Reader(&first); return view.BIAS; }",
                "field",
            ],
            [
                "interface Generic { fn work<T>(value: &Self, arg: T) -> i32; } fn main() -> i32 { return 0; }",
                "non-generic",
            ],
            [
                "fn main() -> i32 { var first = First { value: 20 }; const view = dyn Reader(&first); first.value = 2; return view.read(); }",
                "borrow",
            ],
            [
                "fn main() -> i32 { const first = First { value: 20 }; const view = dyn Reader(&first); const copy = view.duplicate(); return 0; }",
                "static-only",
            ],
            [
                "fn consume(view: View<Reader>) -> i32 { return 0; } fn main() -> i32 { return 0; }",
                "every associated type",
            ],
            [
                "fn bad<'a>(outer: &'a First) -> View<'a, Reader, i32> { const local = First { value: 20 }; return dyn Reader(&local); } fn main() -> i32 { return 0; }",
                "borrow",
            ],
            [
                "fn main() -> i32 { const first = First { value: 20 }; const view: View<Reader, u32> = dyn Reader(&first); return 0; }",
                "expected",
            ],
            ["fn main() -> i32 { const view = dyn Reader(42); return 0; }", "checked reference"],
            [
                "fn main() -> i32 { const number = 42; const view = dyn Reader(&number); return 0; }",
                "does not implement",
            ],
        ]) {
            const work = context.workspace();
            const output = work.programCommand(`${READERS}${body}`, false);
            reject(output);
            const diagnostic = output.stderr;
            assert.ok(diagnostic.includes(expected), `expected ${expected}: ${diagnostic}`);
        }
    },
    preserves_runtime_interfaces_across_module_boundaries(context) {
        const work = context.workspace();
        mkdirSync(work.path("api"), { recursive: true });
        work.write(
            "api/api.zeo",
            `
pub interface Read { fn read(value: &Self) -> i32; }
pub struct Number { pub value: i32 }
impl Read for Number { fn read(value: &Self) -> i32 { return (*value).value; } }
`,
        );
        work.runProgram(`
use api;
fn read(view: View<api.Read>) -> i32 { return view.read(); }
fn main() -> i32 { const number = api.Number { value: 42 }; return read(dyn api.Read(&number)); }
`);
    },
    keeps_a_dynamic_receiver_live_while_checking_arguments(context) {
        const work = context.workspace();
        const output = work.programCommand(
            `
interface Sink { fn consume(value: &Self, amount: i32) -> i32; }
struct Number { value: i32 }
impl Sink for Number { fn consume(value: &Self, amount: i32) -> i32 { return amount; } }
fn take(value: ViewMut<Sink>) -> i32 { return 0; }
fn main() -> i32 {
    var number = Number { value: 42 };
    const view = dyn Sink(&mut number);
    return view.consume(take(move view));
}
`,
            false,
        );
        reject(output);
        assert.ok(output.stderr.includes("live borrow"), `${output.stderr}`);
    },
    respects_user_types_shadowing_view_names(context) {
        context.workspace().runProgram(`
        struct View { value: i32 }
        struct ViewMut { value: i32 }
        fn make() -> View { return View { value: 40 }; }
        interface Combine { fn add(value: &Self, other: ViewMut) -> View; }
        struct Number { value: i32 }
        impl Combine for Number {
            fn add(value: &Self, other: ViewMut) -> View {
                return View { value: (*value).value + other.value };
            }
        }
        fn main() -> i32 {
            const value = make();
            const number = Number { value: value.value };
            const view = dyn Combine(&number);
            return view.add(ViewMut { value: 2 }).value;
        }
    `);
    },
    owns_runtime_interfaces_in_explicit_storage_and_cleans_result_paths(context) {
        const work = context.workspace();
        const source = read(join(root, "examples/owned_interfaces.zeo"));
        work.runProgram(source);
        const output = work.programCommand(source, false);
        succeed(output);
        const c = read(work.path("output.c"));
        assert.ok(c.includes(".release("));
        assert.ok(c.includes("(*release)(void *)"));
        assert.ok(!c.includes("malloc("));
        assert.ok(!c.includes("zeo_fixed_allocate("));
    },
    rejects_erased_owner_copies_drops_and_live_borrow_release(context) {
        const original = read(join(root, "examples/owned_interfaces.zeo"));
        const cases = [
            [
                original.replaceAll(
                    "const one = intrinsic.view.borrow(&first);",
                    "const copied = first; const one = intrinsic.view.borrow(&first);",
                ),
                "move",
            ],
            [
                original.replaceAll(
                    `
        intrinsic.view.release(move first);`,
                    "",
                ),
                "resource",
            ],
            [
                original.replaceAll(
                    "answer = one.read() + two.read();",
                    "intrinsic.view.release(move first); answer = one.read() + two.read();",
                ),
                "borrow",
            ],
            [
                original.replaceAll(
                    "const one = intrinsic.view.borrow(&first);",
                    "intrinsic.region.reset(&mut a); const one = intrinsic.view.borrow(&first);",
                ),
                "borrow",
            ],
            [original.replaceAll("errdefer intrinsic.view.release(move owner);", ""), "resource"],
            [
                original.replaceAll("fn release(value: Self) -> void", "fn finish(value: Self) -> void"),
                "requires release",
            ],
            [
                original.replaceAll(
                    "const one = intrinsic.view.borrow(&first);",
                    "const invalid = dyn own Reader(&first); const one = intrinsic.view.borrow(&first);",
                ),
                "RegionOwner",
            ],
        ];
        for (const [source, message] of cases) {
            const output = context.workspace().programCommand(source, false);
            const diagnostic = output.stderr;
            assert.ok(
                output.status === 1 && diagnostic.includes(message),
                `expected ${message}: ${diagnostic}`,
            );
        }
    },
    supports_and_tracks_loans_for_dynamic_methods_returning_references(context) {
        context.workspace().runProgram(`
        interface Slot {
            fn get(value: &Self) -> &i32;
            fn get_mut(value: &mut Self) -> &mut i32;
        }
        struct Cell { value: i32 }
        impl Slot for Cell {
            fn get(value: &Self) -> &i32 { return &(*value).value; }
            fn get_mut(value: &mut Self) -> &mut i32 { return &mut (*value).value; }
        }
        fn borrow_through<'a>(view: View<'a, Slot>) -> &'a i32 { return view.get(); }
        fn main() -> i32 {
            var cell = Cell { value: 40 };
            const mut_view = dyn Slot(&mut cell);
            const rmut = mut_view.get_mut();
            *rmut = *rmut + 2;
            const shared_view = dyn Slot(&cell);
            const r = borrow_through(shared_view);
            return *r;
        }
    `);
        const cases = [
            [
                `
            interface Slot { fn get(value: &Self) -> &i32; }
            struct Cell { value: i32 }
            impl Slot for Cell { fn get(value: &Self) -> &i32 { return &(*value).value; } }
            fn main() -> i32 {
                var cell = Cell { value: 40 };
                const view = dyn Slot(&cell);
                const r = view.get();
                cell.value = 10;
                return *r;
            }
            `,
                "live borrow",
            ],
            [
                `
            interface Slot { fn get_mut(value: &mut Self) -> &mut i32; }
            struct Cell { value: i32 }
            impl Slot for Cell { fn get_mut(value: &mut Self) -> &mut i32 { return &mut (*value).value; } }
            fn main() -> i32 {
                var cell = Cell { value: 40 };
                const view = dyn Slot(&mut cell);
                const a = view.get_mut();
                const b = view.get_mut();
                return *a + *b;
            }
            `,
                "live borrow",
            ],
            [
                `
            interface Slot { fn get(value: &Self) -> &i32; }
            struct Cell { value: i32 }
            impl Slot for Cell { fn get(value: &Self) -> &i32 { return &(*value).value; } }
            fn leak<'a>(other: &'a i32) -> &'a i32 {
                const cell = Cell { value: 40 };
                const view = dyn Slot(&cell);
                return view.get();
            }
            fn main() -> i32 { return 0; }
            `,
                "returned borrow",
            ],
        ];
        for (const [source, expected] of cases) {
            const output = context.workspace().programCommand(source, false);
            const diagnostic = output.stderr;
            assert.ok(
                output.status === 1 && diagnostic.includes(expected),
                `expected ${expected} for:
${source}
got: ${diagnostic}`,
            );
        }
    },
};
