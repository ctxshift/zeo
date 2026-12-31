import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { array, excludes, failure, findRow, includes, report, success, writeInspectionPackage } from "./support.ts";
import type { Context, Output, Suite } from "./support.ts";

const method = `pub fn inc(
        self: Self,
        delta: i32,
    ) -> i32 {
        return add(self.value, delta);
    }`;

function writePackage(context: Context): void {
    writeInspectionPackage(context,
        "use host.adapter as seam;\nfn main() -> i32 { return seam.step(40); }\n",
        `pub struct Counter { value: i32, }
impl Counter {
    ${method}
}
enum Choice { One, Two }
extern C fn native_step(n: i32) -> i32;
fn add(n: i32, delta: i32) -> i32 { return n + delta; }
pub fn step(n: i32) -> i32 {
    const counter = Counter { value: n };
    return counter.inc(2);
}
test "counts upward" {}
`);
}

function query(context: Context) {
    return (args: string[]) => context.zeo(args, { env: { CC: "no-such-native-compiler" } });
}

type Span = { file: string; line: number; column: number; end_line: number; end_column: number };
type Declaration = {
    name: string; qualified_name: string; module: string; visibility: string;
    kind: string; signature: string; span: Span; boundary: string; link_name: string;
};
type Match = Declaration & {
    target: string; body: string | null; decl_span: Span;
    callers: { caller: string; callee: string }[];
    callees: { name: string; call_span: Span }[];
};
type Target = { name: string | null; entry: string; modules: { id: string; path: string }[]; symbols: Declaration[] };

function targets(output: Output): Target[] {
    const { targets } = report<{ targets: Target[] }>(output);
    assert.ok(Array.isArray(targets));
    return targets;
}

function matches(output: Output): Match[] {
    const { matches } = report<{ matches: Match[] }>(output);
    assert.ok(Array.isArray(matches));
    return matches;
}

function symbol(rows: Declaration[], name: string): Declaration {
    return findRow(rows, "qualified_name", name);
}

const looseMain = "fn main() -> i32 { return 0; }";
const looseCommands = [["map", "input.zeo"], ["show", "input.zeo", "main"]];

export const codeQuery: Suite = {
    map_lists_checked_declarations_without_a_native_compiler(context) {
        writePackage(context);
        const run = query(context);
        const human = success(run(["map"]));
        for (const expected of [
            "module host.adapter (src/host/adapter/adapter.zeo)\n",
            "  src/host/adapter/adapter.zeo:3  pub method Counter.inc\n",
            "private function add\n", "private enum Choice\n", "private test counts upward\n",
        ]) includes(human, expected);
        excludes(human, "  | ");

        const all = targets(run(["map", "--format=json"]));
        assert.deepEqual(all.map(target => target.name), ["app", "clean"]);
        const app = all[0];
        const modules = app.modules;
        assert.ok(Array.isArray(modules));
        assert.equal(modules[0].path, "app");
        assert.equal(app.entry, modules[0].id);
        assert.equal(modules[1].path, "host.adapter");
        const inc = symbol(app.symbols, "Counter.inc");
        assert.equal(inc.module, modules[1].id);
        assert.equal(inc.visibility, "pub");
        assert.equal(inc.signature, "pub fn inc( self: Self, delta: i32, ) -> i32");
        assert.equal(inc.span.line, 3);
        assert.equal(inc.span.column, 12);
        const native = symbol(app.symbols, "native_step");
        assert.equal(native.boundary, "import");
        assert.equal(native.link_name, "native_step");
        assert.equal(symbol(app.symbols, "counts upward").visibility, "private");
        assert.ok(!existsSync(context.path(".zeo-cache")));
    },

    map_filters_visibility_kinds_and_targets(context) {
        writePackage(context);
        const run = query(context);
        const human = success(run(["map", "package.toml", "--target", "app", "--pub", "--kind", "method,record", "--sig"]));
        includes(human, "pub record Counter  | pub struct Counter");
        includes(human, "pub method Counter.inc  | pub fn inc( self: Self, delta: i32, ) -> i32");
        for (const unexpected of ["private ", "pub function step", "module clean"]) excludes(human, unexpected);

        const app = targets(run(["map", "--format", "json", "--kind", "function", "--target", "app"]));
        assert.equal(app.length, 1);
        assert.deepEqual(app[0].symbols.map(row => row.kind), Array(4).fill("function"));
        const [filtered] = targets(run(["map", "--format=json", "--kind", "record", "--kind", "test", "--target", "app"]));
        assert.deepEqual(filtered.symbols.map(row => row.name), ["Counter", "counts upward"]);
        assert.ok(!existsSync(context.path(".zeo-cache")));
    },

    map_and_show_handle_a_loose_file(context) {
        context.write("input.zeo", `${looseMain}\n`);
        const run = query(context);
        const [target] = targets(run(["map", "input.zeo", "--format=json", "--platform", "host", "--single-threaded"]));
        assert.equal(target.name, null);
        assert.equal(symbol(target.symbols, "main").span.file, "input.zeo");
        const [row] = matches(run(["show", "--symbol", "main", "input.zeo", "--format=json", "--body"]));
        assert.equal(row.body, looseMain);
        assert.ok(!existsSync(context.path(".zeo-cache")));
    },

    show_matches_bare_qualified_and_module_qualified_names(context) {
        writePackage(context);
        const run = query(context);
        for (const args of [
            ["show", "inc", "--format=json"],
            ["show", "Counter.inc", "--format=json"],
            ["show", "package.toml", "host.adapter.Counter.inc", "--format=json"],
            ["show", "--symbol", "Counter.inc", "--format=json"],
            ["show", "package.toml", "--symbol", "Counter.inc", "--format", "json"],
        ]) {
            const rows = matches(run(args));
            assert.equal(rows.length, 1, args.join(" "));
            const [row] = rows;
            assert.equal(row.qualified_name, "Counter.inc");
            assert.equal(row.target, "app");
            assert.equal(row.body, null);
            assert.deepEqual(row.callers, []);
            assert.deepEqual(row.callees, []);
        }
        assert.deepEqual(matches(run(["show", "main", "--format=json"])).map(row => row.target), ["app", "clean"]);
    },

    show_reports_full_body_and_checked_call_edges(context) {
        writePackage(context);
        const run = query(context);
        const args = ["show", "Counter.inc", "--body", "--callers", "--callees"];
        const human = success(run(args));
        assert.ok(human.startsWith("pub method Counter.inc\nmodule: host.adapter\nlocation: src/host/adapter/adapter.zeo:3-8\n"), human);
        includes(human, `\nbody:\n${method}\ncallers:`);
        includes(human, "  src/host/adapter/adapter.zeo:15  step\n");
        includes(human, "  src/host/adapter/adapter.zeo:7  host.adapter.add\n");
        const [row] = matches(run([...args, "--format=json"]));
        assert.equal(row.body, method);
        assert.equal(row.decl_span.line, 3);
        assert.equal(row.decl_span.column, 5);
        assert.equal(row.decl_span.end_line, 8);
        assert.equal(row.decl_span.end_column, 6);
        assert.equal(array(row.callers).length, 1);
        assert.equal(row.callers[0].caller, "step");
        assert.equal(row.callers[0].callee, "counter.inc");
        assert.equal(array(row.callees).length, 1);
        assert.equal(row.callees[0].name, "add");
        assert.equal(row.callees[0].call_span.line, 7);
        const [add] = matches(run(["show", "host.adapter.add", "--callers", "--format=json"]));
        assert.ok(Array.isArray(add.callers));
        assert.equal(add.callers[0].caller, "Counter.inc");
        includes(success(run(["show", "native_step", "--body"])), "boundary: import (native_step)\nbody:\nextern C fn native_step(n: i32) -> i32;\n");
        assert.ok(!existsSync(context.path(".zeo-cache")));
    },

    rejects_bad_query_arguments_and_forwards_diagnostic_formats(context) {
        writePackage(context);
        const run = query(context);
        const unknown = "symbol 'unknown' not found; run 'zeo map' to list declarations";
        for (const [args, expected] of [
            [["show", "unknown"], unknown],
            [["show"], "expected a symbol"],
            [["map", "x", "y"], "too many positional arguments"],
            [["show", "x", "y", "--symbol", "z"], "too many positional arguments"],
            [["map", "--kind", "method,banana"], "unknown declaration kind 'banana'"],
            [["map", "--kind", "record,"], "unknown declaration kind ''"],
            [["map", "--format=banana"], "expected query format human or json"],
            [["show", "main", "--format", "json", "--format=human"], "--format may only be specified once"],
            [["map", "--banana"], "unknown map option '--banana'"],
            [["show", "--pub"], "unknown show option '--pub'"],
            [["map", "--kind", "--diagnostic-format=json"], "unknown declaration kind '--diagnostic-format=json'"],
            [["show", "--format", "--diagnostic-format=json"], "expected query format human or json"],
            [["show", "--symbol", "--diagnostic-format=json"], "symbol '--diagnostic-format=json' not found"],
            [["map", "--target", "--diagnostic-format=json", "--banana"], "unknown map option '--banana'"],
        ] as [string[], string][]) {
            const error = failure(run(args));
            includes(error, expected, args.join(" "));
            assert.ok(!error.startsWith("{"), error);
        }
        for (const [args, expected] of [
            [["map", "--kind", "banana", "--diagnostic-format=json"], "unknown declaration kind 'banana'"],
            [["show", "--diagnostic-format", "json", "unknown"], unknown],
            [["map", "--", "--diagnostic-format=json"], "unknown map option '--'"],
        ] as [string[], string][]) {
            assert.equal(JSON.parse(failure(run(args))).diagnostics[0].message, expected, args.join(" "));
        }

        context.write("invalid.zeo", "fn main() -> i32 { return 0 }\n");
        for (const args of [["map", "invalid.zeo"], ["show", "invalid.zeo", "main"]]) {
            const error = failure(run([...args, "--diagnostic-format=compact"]));
            includes(error, "error[E0001]");
            excludes(error, " | ");
        }
    },

    rust_queries_exit_successfully_when_stdout_is_closed:
        "exercises the reference executable's broken-pipe handling with a pre-closed OS pipe",

    interface_members_inherit_the_interfaces_visibility(context) {
        context.write("input.zeo", `pub interface Value { type Item; const OFFSET: i32; fn read(value: &Self) -> i32; }
private interface Hidden { type Item; const OFFSET: i32; fn read(value: &Self) -> i32; }
${looseMain}\n`);
        const run = query(context);
        const [target] = targets(run(["map", "input.zeo", "--pub", "--format=json"]));
        assert.equal(array(target.symbols).length, 4);
        for (const [member, kind] of [["read", "method"], ["Item", "associated_type"], ["OFFSET", "associated_constant"]]) {
            assert.equal(symbol(target.symbols, `Value.${member}`).kind, kind);
            for (const [owner, visibility] of [["Value", "pub"], ["Hidden", "private"]]) {
                const [row] = matches(run(["show", "input.zeo", `${owner}.${member}`, "--format=json"]));
                assert.equal(row.visibility, visibility);
            }
        }
    },

    compound_method_owners_keep_their_full_type_names(context) {
        context.write("input.zeo", `interface Read { fn read(value: &Self) -> i32; }
impl Read for [i32;
    2] { fn read(value: &Self) -> i32 { return 2; } }
impl Read for [i32; 3] { fn read(value: &Self) -> i32 { return 3; } }
impl Read for (i32,
    i32) { fn read(value: &Self) -> i32 { return 4; } }
${looseMain}\n`);
        const run = query(context);
        const [target] = targets(run(["map", "input.zeo", "--kind", "method", "--format=json"]));
        assert.equal(array(target.symbols).length, 4);
        for (const owner of ["[i32; 2]", "[i32; 3]", "(i32, i32)"]) {
            const name = `${owner}.read`;
            assert.equal(symbol(target.symbols, name).name, "read");
            const rows = matches(run(["show", "input.zeo", name, "--format=json"]));
            assert.equal(rows.length, 1);
            assert.equal(rows[0].qualified_name, name);
        }
    },

    consumed_option_values_do_not_set_checker_flags(context) {
        context.write("input.zeo", `${looseMain}\n`);
        const run = query(context);
        for (const command of looseCommands) {
            success(run([...command, "--package-cache", "--target-atomics", "--single-threaded"]));
            success(run([...command, "--package-cache", "--target-pointer-bits", "--platform", "wasm32-freestanding"]));
        }
    },

    invalid_target_values_are_rejected_even_when_followed_by_valid_values(context) {
        context.write("input.zeo", `${looseMain}\n`);
        const run = query(context);
        for (const [flag, valid, expected] of [
            ["--platform", "host", "unsupported platform"], ["--native-target", "x86_64-windows", "ARCH-OS"],
        ]) {
            for (const command of looseCommands) includes(failure(run([...command, flag, "invalid", flag, valid])), expected);
        }
    },

    duplicate_native_targets_are_rejected(context) {
        context.write("input.zeo", `${looseMain}\n`);
        const run = query(context);
        for (const command of looseCommands) {
            for (const second of ["x86_64-windows", "invalid"]) {
                includes(failure(run([...command, "--native-target", "x86_64-windows", "--native-target", second])), "duplicate --native-target");
            }
        }
    },

    help_takes_precedence_over_invalid_target_values(context) {
        context.write("input.zeo", `${looseMain}\n`);
        const run = query(context);
        for (const command of ["map", "show"]) {
            const help = success(run([command, "--help"]));
            for (const flag of ["--help", "-h"]) {
                for (const target of ["--platform", "--native-target"]) {
                    const args = [command, "input.zeo", flag, target, "invalid"];
                    assert.equal(success(run(args)), help, args.join(" "));
                    const error = JSON.parse(failure(run([...args, "--diagnostic-format=json"])));
                    assert.equal(error.diagnostics[0].message, "--diagnostic-format is not supported with help", args.join(" "));
                }
            }
        }
    },

    signatures_preserve_spaces_and_escapes_inside_literals(context) {
        context.write("input.zeo", `${looseMain}\n` + String.raw`test  "seed  twice" {}
test  "seed\"  again" {}
`);
        const run = query(context);
        const [target] = targets(run(["map", "input.zeo", "--kind", "test", "--format=json"]));
        assert.equal(symbol(target.symbols, "seed  twice").signature, 'test "seed  twice"');
        const [row] = matches(run(["show", "input.zeo", 'seed"  again', "--format=json"]));
        assert.equal(row.signature, String.raw`test "seed\"  again"`);
    },
};
