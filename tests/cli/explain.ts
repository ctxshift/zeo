import assert from "node:assert/strict";
import { codes, compilerEmittedCodes, emittedCodes } from "./diagnostic-codes.ts";
import { describe, excludes, failure, includes, lines, success } from "./support.ts";
import type { Context, Suite } from "./support.ts";

type Entry = { code: string; severity: string; category: string; title: string; summary: string };
type Explanation = Entry & {
    schema_version: number; common_causes: string[]; safe_fixes: string[]; example_bad: string; example_good: string;
};
type Diagnostic = {
    primary: { path: string; line: number; column: number } | null;
    severity: string; code: string; message: string;
};

function explainCommands(zeo: Context["zeo"]) {
    const run = (args: string[]) => zeo(["explain", ...args]);
    return {
        run,
        list: (): { schema_version: number; codes: Entry[] } => JSON.parse(success(run(["--list", "--format=json"]))),
        details: (args: string[]): Explanation => JSON.parse(success(run(args))),
    };
}

function suggestsBypass(text: string): boolean {
    const normalized = text.replace(/\p{White_Space}/gu, "").replace(/[A-Z]/g, char => char.toLowerCase());
    return [
        "unsafe{", "std.ownership.leak", "intrinsic.ownership.leak",
        "std.num.truncate", "core.num.truncate", "intrinsic.num.truncate",
        "--runtime-checks=off", "--runtime-checksoff", "lossycast", "leaktheresource",
    ].some(bypass => normalized.includes(bypass));
}

function diagnostics(text: string): Diagnostic[] {
    const rows = JSON.parse(text).diagnostics;
    assert.ok(Array.isArray(rows), text);
    return rows;
}

function assertCompact(text: string, rows: Diagnostic[]): void {
    excludes(text, " | ");
    excludes(text, "\x1b");
    const expected = rows.map(({ primary, severity, code, message }) => {
        let prefix = "";
        if (primary !== null) {
            assert.equal(typeof primary.path, "string");
            assert.ok(Number.isInteger(primary.line));
            assert.ok(Number.isInteger(primary.column));
            prefix = `${primary.path}:${primary.line}:${primary.column}: `;
        }
        for (const value of [severity, code, message]) assert.equal(typeof value, "string");
        return `${prefix}${severity}[${code}]: ${message}`;
    });
    assert.deepEqual(lines(text), expected);
}

const syntaxError = "fn main() -> i32 { return 0 }\n";

export const explain: Suite = {
    lists_every_code_in_canonical_order_in_both_formats({ zeo }) {
        const { run, list } = explainCommands(zeo);
        const human = lines(success(run(["--list"])));
        const index = list();
        assert.equal(index.schema_version, 1);
        assert.deepEqual(index.codes.map(entry => entry.code), codes);
        assert.equal(human.length, codes.length);
        for (const [position, entry] of index.codes.entries()) {
            const line = human[position];
            assert.equal(Object.keys(entry).length, 5);
            assert.ok(line.startsWith(entry.code), line);
            for (const value of [entry.title, entry.summary]) {
                assert.equal(typeof value, "string");
                includes(line, value);
            }
        }
    },

    explains_each_code_and_agrees_with_the_catalog_index({ zeo }) {
        const { run, list, details } = explainCommands(zeo);
        const index = list().codes;
        assert.ok(Array.isArray(index) && index.length > 0);
        for (const row of index) {
            const code = row.code;
            const human = success(run([code]));
            const report = details([code, "--format=json"]);
            assert.equal(report.schema_version, 1);
            assert.equal(Object.keys(report).length, 10);
            for (const field of ["code", "severity", "category", "title", "summary"] as const) {
                assert.equal(report[field], row[field], `${code} ${field}`);
                assert.ok(typeof report[field] === "string" && report[field].length > 0, `${code} ${field}`);
                includes(human, report[field]);
            }
            assert.equal(report.severity, code.startsWith("W") ? "warning" : "error");
            for (const field of ["common_causes", "safe_fixes"] as const) {
                const items = report[field];
                assert.ok(Array.isArray(items) && items.length > 0, `${code} ${field}`);
                for (const item of items) {
                    assert.ok(typeof item === "string" && item.length > 0, `${code} ${field}`);
                    includes(human, item);
                }
            }
            for (const field of ["example_bad", "example_good"] as const) {
                assert.ok(typeof report[field] === "string" && report[field].length > 0, `${code} ${field}`);
                includes(human, report[field]);
            }
        }
        assert.deepEqual(details(["e0302", "--format=json"]), details(["E0302", "--format=json"]));
        includes(failure(run(["E9999"])), "unknown diagnostic code 'E9999'; run 'zeo explain --list'");
    },

    safe_fixes_and_good_examples_preserve_safety_checks({ zeo }) {
        const { details } = explainCommands(zeo);
        for (const code of codes) {
            const report = details([code, "--format=json"]);
            assert.ok(Array.isArray(report.safe_fixes));
            for (const fix of [...report.safe_fixes, report.example_good]) {
                assert.equal(typeof fix, "string");
                assert.ok(!suggestsBypass(fix), `${code}: ${fix}`);
            }
        }
    },

    safety_predicate_detects_bypasses_with_case_and_spacing() {
        for (const bypass of [
            "UNSAFE {", "unsafe{", "std . ownership . leak(value)", "STD.num.truncate(i32, value)",
            "--RUNTIME-CHECKS = OFF", "--runtime-checks\t off",
        ]) assert.ok(suggestsBypass(bypass), bypass);
        assert.ok(!suggestsBypass("Use a checked conversion and defer cleanup."));
    },

    validates_explain_arguments({ zeo }) {
        const { run, details } = explainCommands(zeo);
        assert.equal(success(run(["E0302"])), success(run(["E0302", "--format=human"])));
        assert.deepEqual(details(["--format", "json", "E0302"]), details(["E0302", "--format=json"]));
        for (const [args, message] of [
            [[], "expected a diagnostic code or --list"], [["--list", "E0302"], "expected a diagnostic code or --list"],
            [["E0302", "E0001"], "expected at most one diagnostic code"],
            [["E0302", "--format=xml"], "expected explain format human or json"],
            [["E0302", "--format="], "expected explain format human or json"],
            [["E0302", "--format"], "--format requires a value"], [["--format", "--list"], "--format requires a value"],
            [["--list", "--format=json", "--format", "human"], "--format may only be specified once"],
            [["--list", "--list"], "--list may only be specified once"],
            [["E0302", "--unknown"], "unknown explain option '--unknown'"],
        ] as [string[], string][]) includes(failure(run(args)), message, args.join(" "));
        const large = "a".repeat(5000);
        for (const args of [
            ["E0302", "--format", large], ["E0302", `--format=${large}`], [large],
            ["--help", "--diagnostic-format=json", large], ["--bad", large],
        ]) includes(failure(run(args)), "could not read argument as UTF-8 within the argument size limit");
    },

    drift_scanner_detects_each_emission_form() {
        for (const [source, expected] of [
            ['report.code("E1111")', "E1111"], ['report.default_code("E1211")', "E1211"],
            ['Report { code: "E1212" }', "E1212"], ['code: details.code.unwrap_or("E1213")', "E1213"],
            ['Report::warning(path, get_source("a,b"), start, end, "W1111", "warning")', "W1111"],
            ['diagnostic.warning(span, "W1112", "warning")', "W1112"],
            ['at_span(span, "E1214", message)', "E1214"], ['diagnostic.coded("E1215", message)', "E1215"],
            ['ProblemKind.Other => "E1216",', "E1216"],
            [String.raw`append(output, "{\"code\":\"E1217\",\"message\":");`, "E1217"],
            ['if missing { "E1218" } else { message }', "E1218"],
        ]) assert.deepEqual(emittedCodes(source), new Set([expected]), source);
    },

    emitted_codes_are_documented({ zeo }) {
        const emitted = compilerEmittedCodes();
        for (const code of codes) assert.ok(emitted.has(code), `scanner missed ${code}: ${[...emitted].sort().join(", ")}`);
        const listed = new Set(explainCommands(zeo).list().codes.map(entry => entry.code));
        assert.deepEqual([...emitted].filter(code => !listed.has(code)), [], "undocumented diagnostic codes");
    },

    rust_explain_handles_closed_stdout:
        "exercises the reference executable's broken-pipe handling with a pre-closed OS pipe",

    diagnostic_formats_handle_real_errors_and_lint_warnings({ zeo, write }) {
        write("syntax.zeo", syntaxError);
        write("ownership.zeo", "fn main() -> i32 { const count = 0; count = 1; return count; }\n");
        write("style.zeo", "fn main() -> i32 {\n\treturn 0;  \n}\n");
        const cases: [string, string, number, string[]][] = [
            ["check", "syntax.zeo", 1, ["E0001"]], ["check", "ownership.zeo", 1, ["E0302"]],
            ["lint", "style.zeo", 0, ["W0001", "W0002"]],
        ];
        for (const [command, source, status, expected] of cases) {
            const args = [command, source];
            const json = zeo(args, { env: { ZEO_OUTPUT: "json" } });
            assert.equal(json.status, status, describe(json));
            const rows = diagnostics(json.stderr);
            assert.deepEqual(rows.map(entry => entry.code), expected, source);
            for (const [flags, env] of [
                [[...args, "--diagnostic-format=compact"], "bogus"], [args, "compact"], [args, "COMPACT"],
                [[command, "--diagnostic-format=json", source, "--diagnostic-format=compact"], "human"],
            ] as [string[], string][]) {
                const compact = zeo(flags, { env: { ZEO_OUTPUT: env } });
                assert.equal(compact.status, status, describe(compact));
                assertCompact(compact.stderr, rows);
            }
            const human = zeo(args);
            assert.equal(human.status, status, describe(human));
            includes(human.stderr, `[${expected[0]}]`);
            assert.notEqual(human.stderr, zeo(args, { env: { ZEO_OUTPUT: "compact" } }).stderr);
            const override = zeo([...args, "--diagnostic-format=human"], { env: { ZEO_OUTPUT: "compact" } });
            assert.equal(override.status, human.status, describe(override));
            assert.equal(override.stderr, human.stderr);
            const agent = zeo(args, { env: { CLAUDECODE: "1", CODEX_CI: "1", OPENCODE: "1", GEMINI_CLI: "1", CI: "1" } });
            assert.equal(agent.status, human.status, describe(agent));
            assert.equal(agent.stderr, human.stderr);
        }
        const compact = (code: string) => zeo(["explain", code], { env: { ZEO_OUTPUT: "compact" } });
        const noSpan = compact("E9999");
        assert.equal(noSpan.status, 1, describe(noSpan));
        assert.equal(noSpan.stderr.trimEnd(), "error[E9000]: unknown diagnostic code 'E9999'; run 'zeo explain --list'");
        const multiline = compact("E9999\r\nline\nescape\x1b[31m");
        assert.equal(multiline.status, 1, describe(multiline));
        assert.equal(multiline.stderr.trimEnd(), "error[E9000]: unknown diagnostic code 'E9999 line escape [31m'; run 'zeo explain --list'");
        includes(failure(zeo(["check", "syntax.zeo"], { env: { ZEO_OUTPUT: "bogus" } })),
            "expected ZEO_OUTPUT to be human, compact, or json");
    },

    empty_output_environment_selects_human_diagnostics({ zeo, write }) {
        write("input.zeo", syntaxError);
        const args = ["check", "input.zeo"];
        const human = zeo(args);
        const empty = zeo(args, { env: { ZEO_OUTPUT: "" } });
        assert.equal(empty.status, 1, describe(empty));
        assert.equal(empty.stderr, human.stderr);
    },

    verify_forwards_captured_errors_in_compact_mode({ zeo, write }) {
        write("input.zeo", "fn id(x: i32) -> i32 ensures(result == x) { return x; }\nfn main() -> i32 { const count = 0; count = 1; return count; }\n");
        const command = ["verify", "export", "input.zeo", "--contracts", "-o", "out"];
        for (const [flags, env] of [
            [[], "compact"], [["--diagnostic-format=compact"], "json"], [["--diagnostic-format", "compact"], "human"],
        ] as [string[], string][]) {
            const output = zeo([...command, ...flags], { env: { ZEO_OUTPUT: env } });
            assert.equal(output.status, 1, describe(output));
            const messages = lines(output.stderr);
            assert.equal(messages.length, 1, describe(output));
            includes(messages[0], "input.zeo:2:");
            includes(messages[0], ": error[E0302]: ");
        }
    },

    verify_usage_respects_diagnostic_format_and_status({ zeo }) {
        const compact = zeo(["verify", "export"], { env: { ZEO_OUTPUT: "compact" } });
        assert.equal(compact.status, 2, describe(compact));
        assert.equal(lines(compact.stderr).length, 1, describe(compact));
        assert.ok(compact.stderr.startsWith("error[E9000]: "), describe(compact));
        const json = zeo(["verify", "--diagnostic-format", "json", "export"], { env: { ZEO_OUTPUT: "compact" } });
        assert.equal(json.status, 2, describe(json));
        assert.equal(diagnostics(json.stderr)[0].code, "E9000");
        const compactHelp = failure(zeo(["verify", "export", "--help", "--diagnostic-format=compact"]), 2);
        assert.equal(lines(compactHelp).length, 1, compactHelp);
        const jsonHelp = failure(zeo(["verify", "--diagnostic-format", "json", "export", "-h"]), 2);
        assert.equal(diagnostics(jsonHelp)[0].code, "E9000");
    },

    rust_format_selection_skips_a_consumed_option_value:
        "asserts JSON E0001 from the reference dispatcher, which consumes the format-like cache value",

    verify_missing_option_value_preserves_later_diagnostic_format({ zeo }) {
        const output = zeo(["verify", "export", "--target", "--diagnostic-format=json"]);
        assert.notEqual(output.status, 0, describe(output));
        assert.equal(diagnostics(output.stderr)[0].code, "E9000");
    },

    check_separator_does_not_suppress_later_diagnostic_format({ zeo, write }) {
        write("input.zeo", "fn main() -> i32 { return 0; }\n");
        const output = zeo(["check", "input.zeo", "--", "--diagnostic-format=json"]);
        assert.equal(output.status, 1, describe(output));
        assert.ok(diagnostics(output.stderr).length > 0, describe(output));
    },
};
