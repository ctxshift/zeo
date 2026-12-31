import assert from "node:assert/strict";
import { existsSync, statSync } from "node:fs";
import { array, describe, failure, findRow, includes, report, writeInspectionPackage } from "./support.ts";
import type { Context, Suite } from "./support.ts";

type Span = { file: string; line: number; column: number; end_line: number; end_column: number };
type Symbol = { name: string; module: string; boundary: string; link_name: string; span: Span };
type Call = { callee: string; target: Symbol | null; candidates: Symbol[]; span: Span };
type Graph = { targets: {
    name: string | null; entry: string; calls: Call[]; symbols: Symbol[];
    modules: { id: string; path: string; files: string[] }[];
    imports: { alias: string; kind: string; path: string; module: string; target: string; span: Span }[];
}[] };

const main = `use host.adapter as seam;
// extern C fn bogus(); bogus();
fn main() -> i32 {
    return seam /* alias */ . step(
        41, // fake_call()
    );
}
`;

function writePackage(context: Context): void {
    writeInspectionPackage(context, main, `extern C fn native_step(n: i32) -> i32;
pub fn step(n: i32) -> i32 { unsafe { return native_step(n); } }
`);
}

function graphCommands(context: Context) {
    const run = (args: string[]) => context.zeo(args, { env: { CC: "no-such-native-compiler" } });
    return {
        run,
        graph: (args: string[]) => report<Graph>(run(["check", ...args, "--emit-graph=json"])),
    };
}

export const checkGraph: Suite = {
    manifest_graph_resolves_alias_and_ffi_with_current_spans(context) {
        writePackage(context);
        const { run, graph } = graphCommands(context);
        const args = ["check", "--target", "app", "--emit-graph=json"];
        const cold = run(args);
        const app = report<Graph>(cold).targets[0];
        assert.ok(!existsSync(context.path(".zeo-cache")));
        assert.equal(app.name, "app");
        const adapter = findRow(app.modules, "path", "host.adapter");
        assert.deepEqual(adapter.files, ["src/host/adapter/adapter.zeo"]);
        const imported = findRow(app.imports, "alias", "seam");
        assert.equal(imported.path, "host.adapter");
        assert.equal(imported.module, app.entry);
        assert.equal(imported.target, adapter.id);
        assert.deepEqual(imported.span, { file: "src/app/main.zeo", line: 1, column: 5, end_line: 1, end_column: 25 });
        assert.equal(array(app.calls).length, 2);
        const call = findRow(app.calls, "callee", "seam.step");
        assert.ok(call.target);
        assert.equal(call.target.module, adapter.id);
        assert.equal(call.target.name, "step");
        assert.deepEqual(call.span, { file: "src/app/main.zeo", line: 4, column: 12, end_line: 6, end_column: 6 });
        const external = findRow(app.symbols, "name", "native_step");
        assert.equal(external.boundary, "import");
        assert.equal(external.link_name, "native_step");
        assert.deepEqual(external.span, { file: "src/host/adapter/adapter.zeo", line: 1, column: 13, end_line: 1, end_column: 24 });
        const ffi = findRow(app.calls, "callee", "native_step").target;
        assert.ok(ffi);
        assert.equal(ffi.boundary, "import");
        assert.equal(ffi.link_name, "native_step");
        assert.deepEqual(ffi.span, external.span);

        const emit = run(["emit-c", "package.toml", "-o", "emitted", "--target", "app"]);
        assert.equal(emit.status, 0, describe(emit));
        assert.ok(statSync(context.path(".zeo-cache")).isDirectory());
        const warm = run(args);
        report(warm);
        assert.equal(warm.stdout, cold.stdout);
        context.write("src/app/main.zeo", `\r\n${main.replaceAll("\n", "\r\n")}`);
        const edited = graph(["--target", "app"]);
        assert.deepEqual(findRow(edited.targets[0].calls, "callee", "seam.step").span,
            { file: "src/app/main.zeo", line: 5, column: 12, end_line: 7, end_column: 6 });
        const all = graph(["package.toml"]);
        assert.equal(all.targets[0].name, "app");
        assert.equal(all.targets[1].name, "clean");
        assert.deepEqual(all.targets[1].calls, []);
    },

    header_aliases_preserve_the_native_symbol_without_a_generated_location(context) {
        context.write("shim.h", "int spawn_raw(int value);\n");
        context.write("input.zeo", `
c import host from "shim.h" { spawn_raw as run; }
fn main() -> i32 { unsafe { return host.run(42); } }
`);
        const { graph } = graphCommands(context);
        const target = graph(["input.zeo"]).targets[0];
        const imported = findRow(target.imports, "alias", "host");
        assert.equal(array(target.imports).length, 1);
        assert.equal(imported.kind, "c");
        assert.equal(imported.path, "shim.h");
        const call = findRow(target.calls, "callee", "host.run");
        assert.ok(call.target);
        assert.equal(call.target.module, imported.target);
        assert.equal(call.target.name, "run");
        assert.equal(call.target.link_name, "spawn_raw");
        assert.equal(call.target.boundary, "import");
        assert.equal(call.target.span, null);
        assert.equal(call.span.file, "input.zeo");
    },

    standalone_distinguishes_specialized_and_indirect_calls(context) {
        context.write("src/main.zeo", `use intrinsic;
fn identity<T>(x: T) -> T { return move x; }
fn invoke(callback: Callback<i32, i32>) -> i32 { return callback(1); }
fn add_one(x: i32) -> i32 { return x + 1; }
fn main() -> i32 {
    /* café */ const first = identity::<i32>(invoke(add_one));
    comptime if false { return unselected(0); }
    return first;
}
`);
        const { run } = graphCommands(context);
        const asFile = run(["check", "src/main.zeo", "--emit-graph=json"]);
        const asModule = run(["check", "src", "--emit-graph=json"]);
        const target = report<Graph>(asFile).targets[0];
        report(asModule);
        assert.equal(asFile.stdout, asModule.stdout);
        assert.equal(target.name, null);
        const direct = findRow(target.calls, "callee", "identity");
        assert.equal(direct.target?.name, "identity");
        assert.equal(direct.span.column, 31);
        assert.equal(direct.span.file, "main.zeo");
        assert.equal(findRow(target.calls, "callee", "invoke").target?.name, "invoke");
        assert.equal(findRow(target.calls, "callee", "callback").target, null);
        assert.equal(findRow(target.calls, "callee", "unselected").target, null);
    },

    generic_call_sites_report_the_concrete_method_candidates(context) {
        context.write("input.zeo", `interface Value { fn read(value: &Self) -> i32; }
impl Value for i32 { fn read(value: &Self) -> i32 { return *value; } }
impl Value for u32 { fn read(value: &Self) -> i32 { return 2; } }
fn get<T: Value>(value: &T) -> i32 { return T.read(value); }
fn main() -> i32 {
    const s: i32 = 40;
    const u: u32 = 2;
    return get::<i32>(&s) + get::<u32>(&u);
}
`);
        const { graph } = graphCommands(context);
        const method = findRow(graph(["input.zeo"]).targets[0].calls, "callee", "T.read");
        assert.equal(method.target, null);
        assert.ok(Array.isArray(method.candidates));
        assert.deepEqual(method.candidates.map(candidate => [candidate.name, candidate.span.line]), [["read", 2], ["read", 3]]);
    },

    grouped_callees_preserve_the_written_text_and_full_call_span(context) {
        context.write("input.zeo", `use intrinsic;
struct Widget { x: i32, }
impl Widget { fn read(self: Self) -> i32 { return self.x; } }
fn make() -> Widget { return Widget { x: 42 }; }
fn add(n: i32) -> i32 { return n + 1; }
fn pick() -> Callback<i32, i32> { return add; }
fn main() -> i32 {
    const a = (make()).read();
    return a + ((/* café */ pick()))(40) + (add)(1);
}
`);
        const { graph } = graphCommands(context);
        const calls = graph(["input.zeo"]).targets[0].calls;
        const method = findRow(calls, "callee", "(make()).read");
        assert.equal(method.target?.name, "read");
        assert.deepEqual(method.span, { file: "input.zeo", line: 8, column: 15, end_line: 8, end_column: 30 });
        const callback = findRow(calls, "callee", "((/* café */ pick()))");
        assert.equal(callback.target, null);
        assert.deepEqual(callback.span, { file: "input.zeo", line: 9, column: 16, end_line: 9, end_column: 42 });
        assert.equal(findRow(calls, "callee", "pick").span.column, 30);
        assert.equal(findRow(calls, "callee", "(add)").target?.name, "add");
    },

    failed_target_publishes_only_the_established_diagnostic(context) {
        writePackage(context);
        context.write("src/clean/main.zeo", "fn main() -> i32 { return missing(); }");
        const { run } = graphCommands(context);
        const plain = run(["check", "--diagnostic-format=json"]);
        const inspection = failure(run(["check", "--emit-graph=json", "--diagnostic-format=json"]));
        assert.equal(inspection, plain.stderr);
        assert.notEqual(inspection, "");
        const selected = run(["check", "--target", "app"]);
        assert.equal(selected.status, 0, describe(selected));
        assert.equal(selected.stdout, "", describe(selected));
        failure(run(["check", "--emit-graph=xml"]));
        failure(run(["lint", "--emit-graph=json"]));
        includes(run(["check", "--help"]).stdout, "--emit-graph=json");
    },
};
