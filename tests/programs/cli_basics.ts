import assert from "node:assert/strict";
import { chmodSync, existsSync, readdirSync, realpathSync, statSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { byteOffset, cCompiler, describe, driverName, isMsvc, read, reject, succeed, suffix, write, type Suite } from "./support.ts";

export const cases: Suite = {

    rejects_ambient_msvc_compile_and_link_options: {
        unavailable: () => process.platform === "win32" && driverName(cCompiler()) === "cl"
            ? undefined : "requires the Windows cl driver",
        run(context) {
            const workspace = context.workspace();
            const source = workspace.source("fn main() -> i32 { return 42; }");
            for (const variable of ["CL", "_CL_", "LINK", "_LINK_"]) {
                const output = context.zeo(["build", source, "-o", workspace.executable()], {
                    env: { [variable]: "/NOLOGO" },
                });
                reject(output);
                assert.ok(output.stderr.includes(`unset ${variable}`), describe(output));
            }
        },
    },

    builds_and_runs_a_minimal_program(context) {
        const workspace = context.workspace();
        const build = workspace.buildProgram("tests/fixtures/minimal.zeo");
        succeed(build);
        const run = workspace.runExe();
        assert.equal(run.status, 42);
    },


    discovers_and_reuses_msvc_from_an_ordinary_shell: {
        unavailable: () => process.platform === "win32" ? undefined : "requires Windows MSVC discovery",
        run(context) {
            const workspace = context.workspace();
            const source = workspace.source("fn main() -> i32 { return 42; }");
            const system = process.env.SystemRoot;
            assert.ok(system, "SystemRoot");
            const path = [join(system, "System32"), join(system, "System32/WindowsPowerShell/v1.0")].join(delimiter);
            const cache = workspace.path("toolchain-cache");
            const env = { PATH: path, ZEO_TOOLCHAIN_CACHE_DIR: cache, CC: undefined, INCLUDE: undefined, LIB: undefined };
            const build = () => context.zeo(["build", source, "-o", workspace.executable()], { env });
            succeed(build());
            assert.equal(workspace.runExe().status, 42);

            const cacheFile = join(cache, process.arch === "arm64" ? "msvc-arm64.json" : "msvc-x64.json");
            const saved = JSON.parse(read(cacheFile));
            succeed(build());
            const missing = join(cache, "missing", "cl.exe");
            saved.compiler = missing;
            write(cacheFile, JSON.stringify(saved));
            succeed(build());
            assert.notEqual(JSON.parse(read(cacheFile)).compiler, missing);

            const override = context.zeo(["build", source, "-o", workspace.path("override.exe")], {
                env: { PATH: path, ZEO_TOOLCHAIN_CACHE_DIR: cache, CC: "missing-zeo-compiler" },
            });
            reject(override);
            assert.ok(override.stderr.includes("missing-zeo-compiler"), describe(override));
        },
    },

    runs_typed_calls_bindings_and_control_flow(context) {
        const workspace = context.workspace();
        const build = workspace.buildProgram("tests/fixtures/control_flow.zeo");
        succeed(build);
        const run = workspace.runExe();
        assert.equal(run.status, 42);
    },

    rejects_typed_and_malformed_counterparts_with_source_locations(context) {
        for (const [fixture, expected] of [
            [
                "tests/fixtures/incorrect_type.zeo",
                ":2:12: error: expected i32, found bool",
            ],
            ["tests/fixtures/malformed.zeo", ":3:1: error: expected ';'"],
        ]) {
            const workspace = context.workspace();
            const build = workspace.buildProgram(fixture);
            reject(build);
            const diagnostic = build.stderr;
            assert.ok(diagnostic.includes(`${fixture}${expected}`), `${diagnostic}`);
            assert.ok(!existsSync(workspace.executable()));
        }
    },

    rejects_invalid_programs_before_invoking_the_c_toolchain(context) {
        const cases = [
            ["fn main() -> bool { return true; }", "entry point must be"],
            ["fn other() -> i32 { return 0; }", "missing entry point"],
            [
                "fn main() -> i32 { if true { return 0; } }",
                "without returning i32",
            ],
            ["fn main() -> i32 { return missing; }", "unknown binding"],
            ["fn main() -> i32 { return missing(); }", "unknown function"],
            [
                "fn main() -> i32 { if 1 { return 0; } return 1; }",
                "expected bool, found i32",
            ],
            [
                "fn main() -> i32 { const x = true; x = false; return 0; }",
                "cannot assign to a const",
            ],
            [
                "fn main() -> i32 { var x = true; x = 1; return 0; }",
                "expected bool, found i32",
            ],
            [
                "fn main() -> i32 { const x = true; const x = false; return 0; }",
                "duplicate binding",
            ],
            [
                "fn main() -> i32 { { const x = 1; } return x; }",
                "unknown binding",
            ],
            [
                "fn main() -> i32 { const x = x; return 0; }",
                "unknown binding",
            ],
            [
                "fn main() -> i32 { break; return 0; }",
                "loop control outside a loop",
            ],
            [
                "fn main() -> i32 { continue; return 0; }",
                "loop control outside a loop",
            ],
            [
                "fn main() -> i32 { return main(true); }",
                "expected 0 arguments, found 1",
            ],
            [
                "fn f(x: bool) -> i32 { return 0; } fn main() -> i32 { return f(1); }",
                "expected bool, found i32",
            ],
            [
                "fn f(x: bool) -> void { x = false; } fn main() -> i32 { return 0; }",
                "cannot assign to a const",
            ],
            [
                "fn main() -> i32 { const main = true; return main(); }",
                "expected a function or callback",
            ],
            [
                "fn main() -> i32 { return 0; } fn main() -> i32 { return 1; }",
                "duplicate function",
            ],
            [
                "fn f(x: bool, x: bool) -> void {} fn main() -> i32 { return 0; }",
                "duplicate binding",
            ],
            [
                "fn main() -> i32 { return 2147483648; }",
                "outside i32 range",
            ],
            [
                "fn main() -> i32 { return -2147483649; }",
                "outside i32 range",
            ],
            [
                "fn main() -> i32 { return 0x_FF; }",
                "malformed integer literal",
            ],
            [
                "fn main() -> i32 { return 1__0; }",
                "malformed integer literal",
            ],
            [
                "fn main() -> i32 { const x = true == false == true; return 0; }",
                "comparisons cannot chain",
            ],
            [
                "fn main() -> i32 { const x = () == (); return 0; }",
                "cannot compare void",
            ],
            [
                "fn main() -> i32 { var x = true; if x = false { return 0; } return 1; }",
                "expected bool, found void",
            ],
            ["fn main() -> i32 { return; }", "expected i32, found void"],
            ["fn main() -> i32 { return 0; /*", "unterminated comment"],
            ["fn main() -> i32 { return 0;", "expected '}'"],
            [
                "fn main() -> i32 { const return = 0; return 0; }",
                "expected identifier",
            ],
            [
                "fn main() -> i32 { var x: i32; return x; }",
                "uninitialized",
            ],
            [
                "fn main() -> i32 { const x: u129 = 1; return 0; }",
                "unsupported type",
            ],
            [
                "fn main() -> i32 { return true + 2; }",
                "integer operands required",
            ],
        ];
        for (const [body, expected] of cases) {
            const workspace = context.workspace();
            const source = workspace.source(body);
            const build = context.zeo(["build", source, "-o", workspace.executable()], { env: { "CC": workspace.path("missing-compiler"), "PATH": "" } });
            reject(build);
            const diagnostic = build.stderr;
            assert.ok(diagnostic.includes(expected), `${JSON.stringify(source)}: ${diagnostic}`);
            assert.ok(diagnostic.includes(":1:"), `${diagnostic}`);
            assert.ok(!existsSync(workspace.executable()));
        }
    },

    preserves_scopes_literals_and_recursive_calls(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `﻿
/* café */
fn main() -> i32 {
const value = 1;
{ const value = 0x2a; if value != 0b10_1010 { return 2; } }
if value != 1 || -2147483648 >= 2147483647 { return 3; }
if 0o52 <= 41 || 43 < 42 || 41 > 42 { return 4; }
var pending = true; while pending && again(false) { pending = false; }
finish(); return 42; }
fn again(stop: bool) -> bool { if stop { return true; } return again(true); }
fn finish() -> void { () ; return (); }`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    build_failure_preserves_existing_output(context) {
        const workspace = context.workspace();
        const source = workspace.source("fn main() -> i32 { return 0; }");
        write(workspace.executable(), "existing output");
        const build = context.zeo(["build", source, "-o", workspace.executable()], { env: { "CC": workspace.path("missing-compiler"), "PATH": "" } });
        reject(build);
        const diagnostic = build.stderr;
        assert.ok(diagnostic.includes("cannot run C compiler"), `${diagnostic}`);
        assert.ok(diagnostic.includes("CC"), `${diagnostic}`);
        assert.equal(read(workspace.executable()), "existing output");
    },

    refuses_to_overwrite_the_source_file(context) {
        for (const command of ["build", "emit-c"]) {
            const workspace = context.workspace();
            const text = "fn main() -> i32 { return 0; }";
            const source = workspace.source(text);
            const result = context.zeo([command, source, "-o", source]);
            reject(result);
            assert.ok(result.stderr.includes("output must differ"));
            assert.equal(read(source), text);
        }
    },

    emitted_c_can_be_compiled_independently_as_c17(context) {
        const workspace = context.workspace();
        const cFile = workspace.path("program.c");
        const emit = context.zeo(["emit-c", "tests/fixtures/control_flow.zeo", "-o", cFile], { env: { "PATH": "" } });
        succeed(emit);
        const compiler = cCompiler();
        const args = isMsvc(compiler)
            ? ["/nologo", "/std:c17", "/TC", "/O2", `/Fo${workspace.path("program.obj")}`, `/Fe${workspace.executable()}`]
            : ["-std=c17", "-pedantic-errors", "-O2", "-o", workspace.executable()];
        succeed(context.exec(compiler, [...args, cFile], { cwd: workspace.directory }));
        assert.equal(workspace.runExe().status, 42);
    },

    builds_with_an_explicit_c_compiler_path(context) {
        const workspace = context.workspace();
        const configured = cCompiler();
        const candidates = [configured, ...(process.env.PATH ?? "").split(delimiter)
            .flatMap(directory => [join(directory, configured), join(directory, configured + suffix)])];
        const compiler = candidates.find(path => statSync(path, { throwIfNoEntry: false })?.isFile());
        assert.ok(compiler, "configured C compiler must be installed");
        const source = workspace.source("fn main() -> i32 { return 42; }");
        const build = context.zeo(["build", source, "-o", workspace.executable()], { env: { CC: realpathSync(resolve(compiler)) } });
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    rejects_empty_cc_without_affecting_emit_c(context) {
        const workspace = context.workspace();
        const source = workspace.source("fn main() -> i32 { return 0; }");
        const build = context.zeo(["build", source, "-o", workspace.executable()], { env: { "CC": "" } });
        reject(build);
        assert.ok(build.stderr.includes("CC must name a C compiler executable"));
        const emit = context.zeo(["emit-c", source, "-o", workspace.path("program.c")], { env: { "CC": "", "PATH": "" } });
        succeed(emit);
    },

    reports_both_compiler_output_streams_and_preserves_existing_output(context) {
        const workspace = context.workspace();
        // This external-tool stub models a compiler rejecting a build after writing
        // diagnostics. No parser, typechecker, or code generator is mocked.
        const windows = process.platform === "win32";
        const compiler = workspace.path(windows ? "failing-cc.cmd" : "failing-cc");
        write(compiler, windows
            ? "@echo off\r\necho compiler stdout diagnostic\r\necho compiler stderr diagnostic 1>&2\r\nexit /b 17\r\n"
            : "#!/bin/sh\necho compiler stdout diagnostic\necho compiler stderr diagnostic >&2\nexit 17\n");
        if (!windows) chmodSync(compiler, 0o700);
        const source = workspace.source("fn main() -> i32 { return 0; }");
        write(workspace.executable(), "existing output");
        const build = context.zeo(["build", source, "-o", workspace.executable()], { env: { "CC": compiler } });
        reject(build);
        const diagnostic = build.stderr;
        for (const expected of [
            "C compiler",
            "failed",
            "17",
            "compiler stdout diagnostic",
            "compiler stderr diagnostic",
        ]) {
            assert.ok(diagnostic.includes(expected), `${diagnostic}`);
        }
        assert.equal(read(workspace.executable()), "existing output");
        assert.ok(!readdirSync(workspace.directory).some(entry => entry.startsWith(".zeo-publish-")));
    },

    diagnostic_ranges_cover_eof_multiline_and_unicode(context) {
        const workspace = context.workspace();
        for (const [text, start, end] of [
            ["fn main() -> i32 { return 42;", 29, 29],
            ["/* café\r\nunfinished", 0, Buffer.byteLength("/* café\r\nunfinished")],
            ["fn main() -> i32 { return é; }", 26, 28],
        ] as const) {
            const source = workspace.source(text);
            const output = context.zeo(["build", source, "-o", workspace.executable(), "--diagnostic-format=json"]);
            const report = JSON.parse(output.stderr);
            reject(output);
            const primary = report["diagnostics"][0]["primary"];
            assert.equal(primary["byte_start"], start, `${report}`);
            assert.equal(primary["byte_end"], end, `${report}`);
            if (text.startsWith("/*")) {
                assert.equal(primary["end_line"], 2);
                assert.ok(Array.isArray(primary["snippet"]), describe(output));
                assert.equal(primary["snippet"].length, 2);
            }
        }
    },

    recovers_at_function_boundaries_without_type_cascades(context) {
        const workspace = context.workspace();
        const diagnose = (text: string) => {
            const source = workspace.source(text);
            const result = context.zeo(["build", source, "-o", workspace.executable(), "--diagnostic-format=json", "--explain"]);
            reject(result);
            const report = JSON.parse(result.stderr);
            assert.ok(Array.isArray(report.diagnostics), describe(result));
            return report;
        };
        const syntax = diagnose("fn first() -> i32 { return true } fn main() -> i32 { return missing }");
        assert.equal(syntax["diagnostics"].length, 2);
        assert.ok(syntax.diagnostics.every((diagnostic: { code: string }) => diagnostic.code === "E0001"));
        const independent = diagnose(
            "fn main() -> i32 { const bad = missing; return bad; } fn second() -> i32 { return true; }",
        );
        assert.equal(independent["diagnostics"].length, 2, `${independent}`);
        assert.equal(independent["diagnostics"][0]["code"], "E0201");
        assert.equal(independent["diagnostics"][1]["code"], "E0301");
        const duplicates =
            diagnose("fn main() -> i32 { return 42; } fn main() -> i32 { return missing; }");
        assert.equal(duplicates["diagnostics"].length, 1);
        assert.equal(duplicates["diagnostics"][0]["related"][0]["byte_start"], 3);
        let many = "fn main() -> i32 { return 42; }";
        for (let index = 0; index < 30; index++) {
            many += `fn f${index}() -> i32 { return missing; }`;
        }
        const bounded = diagnose(many);
        assert.equal(bounded["diagnostics"].length, 20);
        const notes = bounded.diagnostics[19].notes;
        assert.ok(Array.isArray(notes));
        assert.ok(notes.some(note => {
            assert.equal(typeof note, "string");
            return note.includes("Stopped after 20");
        }));
        workspace.write("app/a.zeo", "fn broken() -> i32 { return 42 }");
        workspace.write(
            "app/b.zeo",
            "use math as m; use math as m; fn main() -> i32 { return 42; }",
        );
        const mixed = context.zeo(["build", workspace.path("app"), "-o", workspace.executable(), "--diagnostic-format=json"]);
        const mixedReport = JSON.parse(mixed.stderr);
        assert.ok(Array.isArray(mixedReport.diagnostics), describe(mixed));
        assert.equal(mixedReport["diagnostics"].length, 2, JSON.stringify(mixedReport));
        assert.equal(mixedReport["diagnostics"][0]["code"], "E0001");
        assert.equal(mixedReport["diagnostics"][1]["code"], "E0202");
    },

    diagnoses_cross_file_types_and_tentative_name_repairs(context) {
        const workspace = context.workspace();
        const main = "use math; fn main() -> i32 { return math.take(true); }";
        const library = "/* café */\r\npub fn take(value: i32) -> i32 { return value; }";
        workspace.write("app/main.zeo", main);
        const libraryPath = workspace.write("app/math/math.zeo", library);
        const diagnose = () => {
            const result = context.zeo(["build", workspace.path("app"), "-o", workspace.executable(), "--diagnostic-format=json"]);
            reject(result);
            return JSON.parse(result.stderr);
        };
        const report = diagnose();
        const diagnostic = report["diagnostics"][0];
        assert.equal(diagnostic["primary"]["byte_start"], byteOffset(main, "true"));
        assert.equal(realpathSync(diagnostic["related"][0]["path"]), realpathSync(libraryPath));
        assert.equal(diagnostic["related"][0]["byte_start"], byteOffset(library, "i32"));
        const typo = "use math; fn main() -> i32 { return math . /* π */ tak(42); }";
        workspace.write("app/main.zeo", typo);
        const typoReport = diagnose();
        const typoDiagnostic = typoReport["diagnostics"][0];
        const suggestion = typoDiagnostic["suggestions"][0];
        assert.equal(suggestion["applicability"], "maybe-incorrect");
        assert.equal(suggestion["replacement"], "math.take");
        assert.equal(suggestion["byte_start"], byteOffset(typo, "math ."));
        assert.equal(suggestion["byte_end"], byteOffset(typo, "tak(42)") + 3);
        const hidden = "use math; fn main() -> i32 { return math . /* π */ take(42); }";
        workspace.write("app/main.zeo", hidden);
        workspace.write("app/math/math.zeo", library.replaceAll("pub fn", "fn"));
        const visibility = diagnose();
        assert.equal(visibility["diagnostics"][0]["code"], "E0203");
        assert.equal(visibility["diagnostics"][0]["primary"]["byte_start"], byteOffset(hidden, "math ."));
        assert.equal(visibility["diagnostics"][0]["primary"]["byte_end"], byteOffset(hidden, "take(42)") + 4);
        workspace.write("app/math/math.zeo", library);
        workspace.write("app/main.zeo", main.replaceAll("true", "42"));
        const result = workspace.buildProgram(workspace.path("app"));
        succeed(result);
        assert.equal(workspace.runExe().status, 42);
        // Successful cache entries must not supply stale diagnostic snippets later.
        workspace.write("app/main.zeo", `// changed\r\n${main}`);
        const changed = diagnose();
        assert.equal(changed["diagnostics"][0]["primary"]["line"], 2);
        assert.equal(changed["diagnostics"][0]["primary"]["byte_start"], byteOffset(main, "true") + 12);
    },
};
