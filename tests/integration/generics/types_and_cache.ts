import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { read, succeed, lines, compileGeneric, writeSource, range } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    async shares_specialization_artifacts_across_processes_and_source_edits(context) {
        const workspace = context.workspace();
        const text =
            "fn identity<T>(value: T) -> T { return move value; }\nfn other() -> i32 { return 0; }\nfn main() -> i32 { return identity::<i32>(19) + identity::<i32>(23) + other(); }";
        const source = workspace.write("main.zeo", text);
        const build = (output: string) => ["build", source, "-o", workspace.path(output), "--explain"];
        const reports = (await context.concurrentBuilds([build("first.exe"), build("second.exe")])).join("");
        assert.equal(context.run(workspace.path("second.exe")).status, 42);
        assert.ok(!reports.includes("reuse disabled"), reports);
        const sections = lines(reports).filter((line) => line.startsWith("specialization "));
        assert.equal(sections.filter((line) => line.includes(": compiled")).length, 1, reports);
        assert.equal(sections.filter((line) => line.includes(": reused")).length, 1, reports);

        workspace.write("main.zeo", text.replace("return 0;", "return 1;"));
        const changed = context.zeo(build("changed.exe"));
        succeed(changed);
        assert.ok(
            lines(changed.stderr).some(
                (line) => line.startsWith("specialization ") && line.includes(": reused"),
            ),
            changed.stderr,
        );
        assert.equal(context.run(workspace.path("changed.exe")).status, 43);
    },
    invalidates_generic_dependencies_and_erases_lifetime_names(context) {
        const workspace = context.workspace();
        for (const moduleIndex of ["a", "b", "g"]) {
            mkdirSync(workspace.path(moduleIndex), { recursive: true });
        }
        const generic = `pub interface Read { fn read(value: &Self) -> i32; fn score(value: &Self) -> i32 { return Self.read(value) + 0; } }
impl Read for i32 { fn read(value: &Self) -> i32 { return *value; } }
pub fn score<T: Read>(value: &T) -> i32 { return T.score(value); }
pub fn retain<'a, T>(value: &'a T) -> &'a T { return value; }`;
        const generic_path = workspace.path("g/lib.zeo");
        writeSource(generic_path, generic);
        for (const [moduleIndex, value] of [
            ["a", 19],
            ["b", 23],
        ] as const) {
            writeSource(
                join(workspace.path(moduleIndex), "lib.zeo"),
                `use g; pub fn run() -> i32 { const value = ${value}; return g.score::<i32>(g.retain::<i32>(&value)); }`,
            );
        }
        workspace.write("main.zeo", "use a; use b; fn main() -> i32 { return a.run() + b.run(); }");
        const build = () => {
            const output = context.zeo([
                "build",
                workspace.directory,
                "-o",
                workspace.path("out.exe"),
                "--explain",
            ]);
            succeed(output);
            return output.stderr;
        };
        const cold = build();
        assert.equal(lines(cold).filter((line) => line.startsWith("specialization ")).length, 2, `${cold}`);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
        writeSource(generic_path, generic.replaceAll("'a", "'life"));
        const erased = build();
        assert.ok(!erased.includes("reuse disabled"), erased);
        assert.equal(
            lines(erased).filter((line) => line.startsWith("specialization ") && line.includes(": reused")).length,
            2,
            erased,
        );
        for (const [replacement, expected] of [
            [generic.replaceAll("+ 0", "+ 1"), 44],
            [generic.replaceAll("return *value;", "return *value + 2;"), 46],
            [generic.replaceAll("return T.score(value);", "return T.score(value) + 3;"), 48],
        ] as const) {
            writeSource(generic_path, replacement);
            build();
            assert.equal(context.run(workspace.path("out.exe")).status, expected);
        }
    },
    parses_nested_generic_angle_closers(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
struct Wrap<T> { value: T }
enum Maybe<T> { None, Some(T) }
fn id<T>(value: T) -> T { return move value; }
fn peel(value: Maybe<Maybe<i32>>) -> i32 {
    match value {
        Maybe.Some(inner) => {
            match inner {
                Maybe.Some(n) => { return n; }
                Maybe.None => { return 0; }
            }
        }
        Maybe.None => { return 0; }
    }
}
fn main() -> i32 {
    const deep: Wrap<Wrap<Wrap<Wrap<i32>>>> = Wrap::<Wrap<Wrap<Wrap<i32>>>> {
        value: Wrap::<Wrap<Wrap<i32>>> {
            value: Wrap::<Wrap<i32>> {
                value: Wrap::<i32> { value: 20 },
            },
        },
    };
    const nested: Result<Maybe<Maybe<i32>>, Maybe<i32>> =
        Result.Ok(id::<Maybe<Maybe<i32>>>(Maybe.Some(Maybe.Some(22))));
    match nested {
        Result.Ok(value) => { return deep.value.value.value.value + peel(value); }
        Result.Err(_) => { return 1; }
    }
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    generalizes_generics_bounds_comptime_and_lifetimes_on_types_and_impls(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
use intrinsic;

interface Measure {
    type Tag;
    fn measure(value: &Self) -> i32;
}

interface FixedInfo {
    const LEN: usize;
    fn fixed_len(value: &Self) -> usize;
}

struct Metric {
    value: i32,
}

struct TagInfo {
    id: i32,
}

impl Measure for Metric {
    type Tag = TagInfo;
    fn measure(value: &Self) -> i32 {
        return (*value).value;
    }
}

struct BoundedBox<T: Measure> {
    inner: T,
    tag: T.Tag,
}

enum BoundedChoice<T: Measure> {
    Empty,
    Present(T),
}

struct OuterBox<U: Measure> {
    boxed: BoundedBox<U>,
}

struct Fixed<T, comptime N: usize> {
    items: [T; N],
}

enum Mode<T, comptime Tagged: bool> {
    Plain(T),
    Marked(T),
}

struct RefBox<'a, T> {
    slice: Slice<'a>,
    item: T,
}

enum RefChoice<'a> {
    View(Slice<'a>),
    None,
}

impl<T: Measure> Measure for BoundedBox<T> {
    type Tag = T.Tag;
    fn measure(value: &Self) -> i32 {
        return T.measure(&(*value).inner);
    }
}

impl<T, comptime N: usize> FixedInfo for Fixed<T, N> {
    const LEN: usize = N;
    fn fixed_len(value: &Self) -> usize {
        return N;
    }
}

impl<'a, T: Measure> Measure for RefBox<'a, T> {
    type Tag = T.Tag;
    fn measure(value: &Self) -> i32 {
        return T.measure(&(*value).item);
    }
}

fn read_measured<M: Measure>(value: &M) -> i32 {
    return M.measure(value);
}

fn first_fixed<'a, T, comptime N: usize>(fixed: &'a Fixed<T, N>) -> &'a T {
    return &(*fixed).items[0];
}

fn wrap_ref<'a, T>(slice: Slice<'a>, item: T) -> RefBox<'a, T> {
    return RefBox::<'a, T> { slice: slice, item: move item };
}

fn pick_ref<'a>(flag: bool, slice: Slice<'a>) -> RefChoice<'a> {
    if flag {
        return RefChoice.View(slice);
    }
    return RefChoice.None;
}

fn main() -> i32 {
    const boxed = BoundedBox::<Metric> {
        inner: Metric { value: 10 },
        tag: TagInfo { id: 5 },
    };
    const outer = OuterBox::<Metric> { boxed: boxed };
    const choice: BoundedChoice<Metric> = BoundedChoice.Present(Metric { value: 4 });
    var choice_val: i32 = 0;
    match choice {
        BoundedChoice.Present(m) => { choice_val = (&m).measure(); }
        BoundedChoice.Empty => { choice_val = 0; }
    }
    const arr: Fixed<i32, 3> = Fixed::<i32, 3> { items: [7, 8, 9] };
    const mode: Mode<i32, true> = Mode.Marked(2);
    var mode_val: i32 = 0;
    match mode {
        Mode.Plain(v) => { mode_val = v; }
        Mode.Marked(v) => { mode_val = v + 1; }
    }
    var storage: [u8; 4] = [0; 4];
    var allocator = intrinsic.mem.fixed(&mut storage);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 2, 0);
    const ref_box = wrap_ref::<Metric>(intrinsic.mem.slice(&buffer), Metric { value: 4 });
    const ref_choice = pick_ref(true, intrinsic.mem.slice(&buffer));
    var ref_choice_len: i32 = 0;
    match ref_choice {
        RefChoice.View(s) => {
            if intrinsic.mem.len(s) == 2 {
                ref_choice_len = 2;
            }
        }
        RefChoice.None => { ref_choice_len = 0; }
    }
    var arr_len_ok: i32 = 0;
    if (&arr).fixed_len() == 3 {
        arr_len_ok = 3;
    }
    const total = (&outer.boxed).measure()
        + outer.boxed.tag.id
        + read_measured::<BoundedBox<Metric>>(&boxed)
        + choice_val
        + *first_fixed::<i32, comptime 3>(&arr)
        + arr_len_ok
        + mode_val
        + (&ref_box).measure()
        + ref_choice_len;
    intrinsic.mem.release(move buffer);
    intrinsic.mem.end(move allocator);
    // 10 + 5 + 10 + 4 + 7 + 3 + 3 + 4 + 2 = 48
    return total;
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 48);
    },
    rejects_unsatisfied_type_and_impl_generic_constraints(context) {
        for (const [source, expected] of [
            [
                "interface Bound { fn read(value: &Self) -> i32; } struct NoBound { x: i32 } struct Box<T: Bound> { item: T } fn main() -> i32 { const b = Box::<NoBound> { item: NoBound { x: 1 } }; return 0; }",
                "type does not implement required interface 'Bound'",
            ],
            [
                "interface Bound { fn read(value: &Self) -> i32; } struct NoBound { x: i32 } enum Choice<T: Bound> { Some(T), None } fn main() -> i32 { const c: Choice<NoBound> = Choice.None; return 0; }",
                "type does not implement required interface 'Bound'",
            ],
            [
                "interface Bound { fn read(value: &Self) -> i32; } struct NoBound { x: i32 } struct Box<T: Bound> { item: T } struct Holder { b: Box<NoBound> } fn main() -> i32 { return 0; }",
                "type does not implement required interface 'Bound'",
            ],
            [
                "interface Bound { fn read(value: &Self) -> i32; } struct Box<T: Bound> { item: T } fn bad<U>(b: Box<U>) -> i32 { return 0; } fn main() -> i32 { return 0; }",
                "type does not implement required interface 'Bound'",
            ],
            [
                "struct Fixed<T, comptime N: u8> { items: [T; N] } fn main() -> i32 { const f = Fixed::<i32, true> { items: [1] }; return 0; }",
                "integer",
            ],
            [
                "struct Fixed<T, comptime N: u8> { items: [T; N] } fn main() -> i32 { const f = Fixed::<i32, 300> { items: [1] }; return 0; }",
                "range",
            ],
            [
                "struct Bad<comptime X: f64> { x: i32 } fn main() -> i32 { return 0; }",
                "comptime value parameters currently require bool or integer types",
            ],
            [
                "struct RefBox<'a> { slice: Slice<'b> } fn main() -> i32 { return 0; }",
                "undeclared lifetime parameter",
            ],
            [
                "struct RefBox<'a> { slice: Slice<'a> } fn bad<'a, 'b>(s: Slice<'a>) -> RefBox<'b> { return RefBox::<'b> { slice: s }; } fn main() -> i32 { return 0; }",
                "returned borrow has no input lifetime that outlives it",
            ],
            [
                "interface Show { fn show(value: &Self) -> i32; } struct NoShow { x: i32 } struct Box<T> { item: T } impl<T: Show> Show for Box<T> { fn show(value: &Self) -> i32 { return T.show(&(*value).item); } } fn take<S: Show>(v: &S) -> i32 { return S.show(v); } fn main() -> i32 { const b = Box::<NoShow> { item: NoShow { x: 1 } }; return take::<Box<NoShow>>(&b); }",
                "type does not implement required interface 'Show'",
            ],
            [
                "interface Show { fn show(value: &Self) -> i32; } struct Box<T> { item: T } impl<T> Show for Box<T> { fn show(value: &Self) -> i32 { return T.show(&(*value).item); } } fn main() -> i32 { return 0; }",
                "operation is not declared by the generic parameter's interface constraints",
            ],
            [
                "interface Show { fn show(value: &Self) -> i32; } impl Show for i32 { fn show(value: &Self) -> i32 { return *value; } } struct Box<T> { item: T } impl<T> Show for Box<T> { fn show(value: &Self) -> i32 { return 1; } } impl Show for Box<i32> { fn show(value: &Self) -> i32 { return 2; } } fn main() -> i32 { const b = Box::<i32> { item: 3 }; return (&b).show(); }",
                "overlapping interface implementation",
            ],
            [
                "interface StaticOnly { fn tag(value: Self) -> i32; } impl<T> StaticOnly for &'static T { fn tag(value: Self) -> i32 { return 1; } } fn need<U: StaticOnly>(x: U) -> i32 { return U.tag(move x); } static V: i32 = 42; fn ok() -> i32 { const s: &'static i32 = &V; return need::<&'static i32>(s); } fn bad<'a>(r: &'a i32) -> i32 { return need::<&'a i32>(r); } fn main() -> i32 { return ok(); }",
                "type does not implement required interface 'StaticOnly'",
            ],
            [
                "use intrinsic; interface StaticBox { fn tag(value: &Self) -> i32; } struct RefBox<'a, T> { slice: Slice<'a>, item: T } impl<T> StaticBox for RefBox<'static, T> { fn tag(value: &Self) -> i32 { return 1; } } fn need<U: StaticBox>(x: &U) -> i32 { return U.tag(x); } fn bad<'a>(b: RefBox<'a, i32>) -> i32 { return need::<RefBox<'a, i32>>(&b); } fn main() -> i32 { return 0; }",
                "type does not implement required interface 'StaticBox'",
            ],
        ]) {
            const workspace = context.workspace();
            const output = compileGeneric(context, workspace, source, "emit-c");
            const stderr = output.stderr;
            assert.ok(
                output.status === 1 && stderr.includes(expected),
                `expected \`${expected}\` for:
${source}
got:
${stderr}`,
            );
        }
    },
    matches_reference_and_aggregate_lifetimes_in_generic_impls(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
static VALUE: i32 = 20;

interface ReadRef {
    fn read(value: Self) -> i32;
}

interface StaticTag {
    fn tag(value: Self) -> i32;
}

impl<'a> ReadRef for &'a i32 {
    fn read(value: Self) -> i32 {
        return *value;
    }
}

impl<T> StaticTag for &'static T {
    fn tag(value: Self) -> i32 {
        return 2;
    }
}

fn read_with<'a, T: ReadRef>(value: T) -> i32 {
    return T.read(move value);
}

fn borrow_local<'a>(r: &'a i32) -> i32 {
    return read_with::<&'a i32>(r);
}

fn read_static<T: StaticTag>(value: T) -> i32 {
    return T.tag(move value);
}

fn main() -> i32 {
    const local: i32 = 20;
    const local_ref: &i32 = &local;
    const static_ref: &'static i32 = &VALUE;
    return borrow_local(local_ref)
        + read_with::<&'static i32>(static_ref)
        + read_static::<&'static i32>(static_ref);
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
};
