import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { succeed, lines, compileGeneric, writeSource, range } from "../support.ts";
import type { Suite } from "../run.ts";

export const cases: Suite = {
    generates_records_from_authorized_schemas(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Generated = reflect.record(Shape);
fn main() -> i32 {
    const value = Generated { x: 19, y: 23 };
    return value.x + value.y;
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    keeps_reflection_at_the_defining_scope_and_checks_generated_fields(context) {
        const workspace = context.workspace();
        mkdirSync(workspace.path("model"), { recursive: true });
        workspace.write(
            "model/lib.zeo",
            "pub struct Secret { private value: i32, private other: bool } pub schema Public = reflect.select(reflect.fields(Secret), value);",
        );
        const source = workspace.path("main.zeo");
        const compile = (body: string) => {
            writeSource(source, body);
            return context.zeo(["build", workspace.directory, "-o", workspace.path("out.exe")]);
        };
        const output = compile(
            "use model; comptime struct View = reflect.record(model.Public); fn main() -> i32 { const value = View { value: 42 }; return value.value; }",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
        for (const [body, expected] of [
            [
                "use model; comptime struct View = reflect.record(reflect.fields(model.Secret)); fn main() -> i32 { return 0; }",
                "not visible",
            ],
            [
                "use model; comptime struct View = reflect.record(model.Public); fn main() -> i32 { const value = View { value: true }; return 0; }",
                "expected i32",
            ],
            [
                "use model; schema Missing = reflect.select(model.Public, other); fn main() -> i32 { return 0; }",
                "unknown schema field",
            ],
            ["schema A = B; schema B = A; fn main() -> i32 { return 0; }", "cyclic"],
            [
                "struct Source { x: i32 } schema A = reflect.fields(Source); schema A = reflect.fields(Source); fn main() -> i32 { return 0; }",
                "duplicate schema",
            ],
            [
                "struct Source { x: i32 } comptime struct View = reflect.record(reflect.fields(Source)); fn bad<T>(value: &T) -> i32 { return (*value).x; } fn main() -> i32 { return 0; }",
                "field",
            ],
        ]) {
            const output = compile(body);
            const error = output.stderr;
            assert.ok(output.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
    resolves_forward_generators_and_preserves_nested_types(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
struct Inner { value: i32 }
struct Source { inner: Inner }
schema Shape = reflect.fields(Intermediate);
comptime struct Final = reflect.record(Shape);
comptime struct Intermediate = reflect.record(reflect.fields(Source));
fn identity<T>(value: T) -> T { return move value; }
fn main() -> i32 {
    const value = identity::<Final>(Final { inner: Inner { value: 42 } });
    return value.inner.value;
}
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    scales_independent_reflection_roots_without_raising_limits(context) {
        const workspace = context.workspace();
        const fields = range(0, 16)
            .map((i) => `field${i}: i32`)
            .join(", ");
        let source = "";
        for (let moduleIndex = 0; moduleIndex < 80; moduleIndex++) {
            source += `struct Source${moduleIndex} { ${fields} } schema S${moduleIndex} = reflect.fields(Source${moduleIndex}); comptime struct R${moduleIndex} = reflect.record(S${moduleIndex});
`;
            for (let field = 0; field < 16; field++) {
                source += `comptime fn project${moduleIndex}_${field}(value: &R${moduleIndex}) -> i32 = reflect.project(S${moduleIndex}, field${field});
`;
            }
        }
        source += "fn main() -> i32 { return 42; }";
        const output = compileGeneric(context, workspace, source, "emit-c");
        succeed(output);
    },
    resolves_nested_generator_dependencies_and_bounds_schema_copies(context) {
        const workspace = context.workspace();
        succeed(
            compileGeneric(
                context,
                workspace,
                "struct Seed { x: i32 } struct Source { inner: Generated } schema S = reflect.fields(Source); comptime struct Generated = reflect.record(reflect.fields(Seed)); comptime struct View = reflect.record(S); fn main() -> i32 { const value = View { inner: Generated { x: 42 } }; return value.inner.x; }",
                "emit-c",
            ),
        );
        const fields = range(0, 20)
            .map((i) => `field${i}: i32`)
            .join(", ");
        const baseline = `struct Source { ${fields} } schema S = reflect.fields(Source); comptime struct A = reflect.record(S); comptime struct B = reflect.record(S); fn main() -> i32 { return 0; }`;
        const source = workspace.write("large.zeo", baseline);
        const emit = () =>
            context.zeo(["emit-c", source, "-o", workspace.path("large.c"), "--comptime-memory", "64512"]);
        succeed(emit());
        workspace.write("large.zeo", `${baseline}\ncomptime fn total(value: &A) -> i32 = reflect.sum(S);\n`);
        const limited = emit();
        assert.ok(
            limited.status === 1 && limited.stderr.includes("reflection execution limit"),
            limited.stderr,
        );
    },
    bounds_work_while_resolving_shared_type_dependencies(context) {
        const workspace = context.workspace();
        let source = `struct T0 { value: i32 }
`;
        for (let i = 1; i <= 10; i++) {
            source += `struct T${i} { left: T${i - 1}, right: T${i - 1} }
`;
        }
        source += "schema Shape = reflect.fields(T10); fn main() -> i32 { return 0; }";
        const input = workspace.path("main.zeo");
        writeSource(input, source);
        const output = context.zeo([
            "emit-c",
            input,
            "-o",
            workspace.path("out.c"),
            "--comptime-steps",
            "20",
        ]);
        assert.ok(
            output.status === 1 && output.stderr.includes("reflection execution limit"),
            `${output.stderr}`,
        );
    },
    generates_a_checked_function_from_a_schema(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Packet = reflect.record(Shape);
comptime fn total(value: &Packet) -> i32 = reflect.sum(Shape);
fn main() -> i32 { const packet = Packet { x: 19, y: 23 }; return total(&packet); }
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
    },
    checks_generated_function_lifetimes_ownership_and_signatures(context) {
        const workspace = context.workspace();
        const output = compileGeneric(
            context,
            workspace,
            `
struct Data { value: i32 }
schema Shape = reflect.fields(Data);
comptime fn borrow<'a>(value: &'a Data) -> &'a i32 = reflect.borrow(Shape, value);
comptime fn project(value: &Data) -> i32 = reflect.project(Shape, value);
fn main() -> i32 { const data = Data { value: 21 }; return *borrow(&data) + project(&data); }
`,
            "build",
        );
        succeed(output);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
        for (const [source, expected] of [
            [
                "struct Data { value: i32 } schema S = reflect.fields(Data); comptime fn bad(value: &Data) -> bool = reflect.project(S, value); fn main() -> i32 { return 0; }",
                "expected bool",
            ],
            [
                "struct Data { value: i32 } schema S = reflect.fields(Data); comptime fn bad(value: Data) -> &i32 = reflect.borrow(S, value); fn main() -> i32 { return 0; }",
                "borrow",
            ],
            [
                "resource struct Owner { value: i32 } struct Data { item: Owner } schema S = reflect.fields(Data); comptime fn bad(value: &Data) -> Owner = reflect.project(S, item); fn main() -> i32 { return 0; }",
                "move",
            ],
            [
                "struct Data { value: i32 } struct Wrong { value: bool } schema S = reflect.fields(Data); comptime fn bad(value: &Wrong) -> i32 = reflect.project(S, value); fn main() -> i32 { return 0; }",
                "does not match its schema",
            ],
            [
                "struct Data { value: i32 } schema S = reflect.fields(Data); comptime fn bad(value: &Data) -> i32 = reflect.project(S, missing); fn main() -> i32 { return 0; }",
                "unknown schema field",
            ],
        ]) {
            const output = compileGeneric(context, workspace, source, "emit-c");
            const error = output.stderr;
            assert.ok(output.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
    reuses_generated_functions_and_invalidates_schema_and_builder_changes(context) {
        const workspace = context.workspace();
        const input = workspace.path("main.zeo");
        const source = `struct Data { x: i32, y: i32 }
schema Shape = reflect.fields(Data);
comptime fn total(value: &Data) -> i32 = reflect.sum(Shape);
fn main() -> i32 { const value = Data { x: 19, y: 23 }; return total(&value); }`;
        const build = (source: string) => {
            writeSource(input, source);
            const output = context.zeo(["build", input, "-o", workspace.path("out.exe"), "--explain"]);
            succeed(output);
            return output.stderr;
        };
        build(source);
        assert.equal(context.run(workspace.path("out.exe")).status, 42);
        const warm = build(source);
        assert.ok(!warm.includes("reuse disabled"), warm);
        assert.ok(
            lines(warm).some((line) => line.startsWith("specialization ") && line.includes(": reused")),
            warm,
        );
        for (const changed of [
            source.replaceAll("reflect.fields(Data)", "reflect.select(reflect.fields(Data), x)"),
            source.replaceAll("reflect.sum(Shape)", "reflect.project(Shape, x)"),
        ]) {
            build(changed);
            assert.equal(context.run(workspace.path("out.exe")).status, 19);
        }
    },
    bounds_generated_function_expression_depth(context) {
        const workspace = context.workspace();
        const allowed = range(0, 128)
            .map((i) => `field${i}: i32`)
            .join(", ");
        const valid = compileGeneric(
            context,
            workspace,
            `struct Data { ${allowed} } schema S = reflect.fields(Data); comptime fn sum(value: &Data) -> i32 = reflect.sum(S); fn main() -> i32 { return 0; }`,
            "emit-c",
        );
        succeed(valid);
        const fields = range(0, 129)
            .map((i) => `field${i}: i32`)
            .join(", ");
        const output = compileGeneric(
            context,
            workspace,
            `struct Data { ${fields} } schema S = reflect.fields(Data); comptime fn sum(value: &Data) -> i32 = reflect.sum(S); fn main() -> i32 { return 0; }`,
            "emit-c",
        );
        assert.ok(output.status === 1 && output.stderr.includes("128 fields"), `${output.stderr}`);
    },
};
