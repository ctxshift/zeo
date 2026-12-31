import assert from "node:assert/strict";
import { join } from "node:path";
import { cCompiler, isMsvc, listPaths, lines, read, succeed, reject, root, type Context } from "./support.ts";
import { coreModule, typedExport } from "./core-wasm.ts";
import type { Suite } from "./run.ts";

type Workspace = ReturnType<Context["workspace"]>;

function compileText(
    context: Context,
    workspace: Workspace,
    source: string,
    build: boolean,
    checks: boolean,
) {
    const args = build
        ? ["build", workspace.source(source), "-o", workspace.path("app.exe"), "--no-cache"]
        : [
              "emit-c",
              workspace.source(source),
              "-o",
              workspace.path("out.c"),
              "--cache-dir",
              workspace.path("cache"),
          ];
    return context.zeo([...args, "--runtime-checks", checks ? "on" : "off"]);
}

function runText(context: Context, workspace: Workspace, source: string, checks: boolean): void {
    succeed(compileText(context, workspace, source, true, checks));
    assert.equal(context.run(workspace.path("app.exe")).status, 42);
}

function assertFreestandingText(context: Context, workspace: Workspace, name: string): void {
    const output = workspace.path("app.wasm");
    succeed(
        context.zeo([
            "build",
            workspace.path("app"),
            "-o",
            output,
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ]),
    );
    const module = coreModule(output);
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(typedExport(new WebAssembly.Instance(module), name, [], ["i32"])(), 42);
}

export const cases: Suite = {
    text_release_follows_heap_text_across_cached_c_units(context) {
        const workspace = context.workspace();
        workspace.write("app/main.zeo", "fn main() -> i32 { return run(); }");
        workspace.write(
            "app/dispose.zeo",
            "fn dispose(owner: CString) -> void { intrinsic.text.release(move owner); }",
        );
        for (const [step, heap] of [false, true, false].entries()) {
            const setup = heap
                ? "var allocator = intrinsic.mem.heap();"
                : "var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage);";
            const allocate = heap
                ? 'intrinsic.text.c_string_heap(&allocator, "x")'
                : 'intrinsic.text.c_string(&mut allocator, "x")';
            workspace.write(
                "app/run.zeo",
                `fn run() -> i32 { ${setup} defer intrinsic.mem.end(move allocator); match ${allocate} { Result.Ok(owner) => { dispose(move owner); return 42; } Result.Err(error) => { return 1; } } }`,
            );
            const output = workspace.path(`generated-${step}`);
            succeed(context.zeo(["emit-c", workspace.path("app"), "-o", output]));
            const unit = listPaths(output)
                .map((path) => ({ path, code: read(path) }))
                .find(({ code }) => code.includes("dispose.zeo"));
            assert.ok(unit, "release-only C unit");
            assert.equal(unit.code.includes("zeo_release("), heap, `heap text at step ${step}`);
            if (!heap) {
                assert.ok(!unit.code.includes("free("), unit.code);
                const compiler = cCompiler();
                const msvc = isMsvc(compiler);
                const object = workspace.path(`dispose-${step}.obj`);
                const flags = msvc
                    ? ["/nologo", "/std:c11", "/c", "/Od", `/Fo${object}`]
                    : ["-std=c11", "-c", "-O0", "-o", object];
                succeed(context.exec(compiler, [...flags, unit.path], { cwd: workspace.directory }));
                const symbols = msvc
                    ? context.exec("dumpbin", ["/nologo", "/symbols", object])
                    : context.exec("nm", [object]);
                succeed(symbols);
                const unexpected = new Set([
                    "free",
                    "_free",
                    "__imp_free",
                    "__imp__free",
                    "zeo_release",
                    "_zeo_release",
                ]);
                assert.ok(
                    !lines(symbols.stdout).some((line) =>
                        unexpected.has(line.trim().split(/\s+/).at(-1) ?? ""),
                    ),
                    symbols.stdout,
                );
            }
            const built = context.zeo([
                "build",
                workspace.path("app"),
                "-o",
                workspace.executable(),
                "--cache-dir",
                workspace.path("build-cache"),
                "--explain",
            ]);
            succeed(built);
            if (
                step === 1 ||
                (step === 2 && !built.stderr.includes("load: reused checked source manifest;"))
            ) {
                assert.ok(built.stderr.includes("C 1 reused, 2 generated"), built.stderr);
            } else if (step === 2) {
                assert.ok(built.stderr.includes("C 3 reused, 0 generated"), built.stderr);
                assert.ok(built.stderr.includes("link: reused;"), built.stderr);
            }
            assert.equal(workspace.runExe().status, 42);
        }
    },
    validates_utf8_boundaries_even_without_runtime_checks(context) {
        const cases: [number[], boolean][] = [
            [[], true],
            [[0, 65, 127], true],
            [[0xc2, 0x80], true],
            [[0xdf, 0xbf], true],
            [[0xe0, 0xa0, 0x80], true],
            [[0xed, 0x9f, 0xbf], true],
            [[0xef, 0xbf, 0xbf], true],
            [[0xf0, 0x90, 0x80, 0x80], true],
            [[0xf4, 0x8f, 0xbf, 0xbf], true],
            [[0x80], false],
            [[0xc0, 0x80], false],
            [[0xc1, 0xbf], false],
            [[0xc2], false],
            [[0xe0, 0x9f, 0xbf], false],
            [[0xed, 0xa0, 0x80], false],
            [[0xf0, 0x8f, 0xbf, 0xbf], false],
            [[0xf4, 0x90, 0x80, 0x80], false],
            [[0xf5, 0x80, 0x80, 0x80], false],
            [[0xff], false],
            [[0xe2, 0x82], false],
            [[0xe2, 0x28, 0xa1], false],
            [[0x41, 0xc2, 0x42], false],
        ];
        for (const offset of [7, 8, 15, 16, 31, 32, 63]) {
            const prefix = Array<number>(offset).fill(0x61);
            cases.push(
                [[...prefix, 0xc3, 0xa9, 0x65, 0x6e, 0x64], true],
                [[...prefix, 0xc3], false],
                [[...prefix, 0x80], false],
            );
        }
        const checks = cases
            .map(
                ([bytes, valid]) =>
                    `{ const bytes: [u8; ${bytes.length}] = [${bytes.join(", ")}]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { if ${!valid} { return 1; } if intrinsic.text.len(value) != ${bytes.length} { return 2; } } Result.Err(error) => { if ${valid} { return 3; } match error { TextError.InvalidUtf8 => {} _ => { return 4; } } } } }`,
            )
            .join("\n");
        const source = `fn main() -> i32 { ${checks} return 42; }`;
        const workspace = context.workspace();
        runText(context, workspace, source, true);
        runText(context, workspace, source, false);
    },
    heap_text_shares_allocator_and_releases_across_units(context) {
        const ws = context.workspace();
        ws.write(
            "app/factory/factory.zeo",
            `
pub fn make<'a>(heap: &'a HeapAllocator) -> Result<CString<'a>, TextError> {
    return intrinsic.text.c_string_heap(heap, "");
}
`,
        );
        ws.write(
            "app/strings/strings.zeo",
            "pub fn release(owner: CString) -> void { intrinsic.text.release(move owner); }",
        );
        ws.write(
            "app/main.zeo",
            `
use factory;
use strings;
fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const empty = try factory.make(&heap);
    defer strings.release(move empty);
    const greeting = try intrinsic.text.c_string_heap(&heap, "abc");
    defer strings.release(move greeting);
    const copy = try intrinsic.text.copy_heap(&heap, "a\\0b");
    defer intrinsic.text.release(move copy);
    const bytes = intrinsic.text.c_bytes(&greeting);
    if intrinsic.mem.len(bytes) != 4 || bytes[0] != b'a' || bytes[3] != 0 { return Result.Ok(1); }
    const text = intrinsic.text.view(&copy);
    if !intrinsic.text.equals(text, "a\\0b") { return Result.Ok(2); }
    unsafe {
        if intrinsic.mem.raw_read(intrinsic.text.c_ptr(&empty), 0) != 0 { return Result.Ok(3); }
    }
    match intrinsic.text.c_string_heap(&heap, "\\0") {
        Result.Ok(unexpected) => { intrinsic.text.release(move unexpected); return Result.Ok(4); }
        Result.Err(error) => {
            match error {
                TextError.EmbeddedZero => {}
                _ => { return Result.Ok(5); }
            }
        }
    }
    return Result.Ok(42);
}
fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(error) => return 6, }
}
`,
        );
        const output = ws.buildProgram(ws.path("app"));
        succeed(output);
        assert.equal(ws.runExe().status, 42);
    },
    freestanding_text_release_links_fixed_and_heap_owners_across_units(context) {
        const ws = context.workspace();
        ws.write(
            "app/dispose.zeo",
            "fn dispose(owner: CString) -> void { intrinsic.text.release(move owner); }",
        );
        for (const [setup, allocate] of [
            [
                "var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes);",
                'intrinsic.text.c_string(&mut allocator, "x")',
            ],
            ["var allocator = intrinsic.mem.heap();", 'intrinsic.text.c_string_heap(&allocator, "x")'],
        ]) {
            ws.write(
                "app/main.zeo",
                `
export C fn exercise() -> i32 {
    ${setup}
    defer intrinsic.mem.end(move allocator);
    match ${allocate} {
        Result.Ok(owner) => { dispose(move owner); return 42; }
        Result.Err(error) => { return 1; }
    }
}
`,
            );
            assertFreestandingText(context, ws, "exercise");
        }
    },
    heap_text_requires_shared_heap_and_explicit_release(context) {
        const ws = context.workspace();
        for (const [setup, body, message] of [
            [
                "var heap = intrinsic.mem.heap(); errdefer intrinsic.mem.end(move heap);",
                'const owner = try intrinsic.text.c_string_heap(&heap, ""); intrinsic.mem.end(move heap); intrinsic.text.release(move owner);',
                "live borrow",
            ],
            [
                "var heap = intrinsic.mem.heap(); defer intrinsic.mem.end(move heap);",
                'const owner = try intrinsic.text.c_string_heap(&heap, "");',
                "unreleased resource owner 'owner'",
            ],
            [
                "var bytes: [u8; 4] = [0; 4]; var fixed = intrinsic.mem.fixed(&mut bytes); defer intrinsic.mem.end(move fixed);",
                'const owner = try intrinsic.text.c_string_heap(&mut fixed, ""); intrinsic.text.release(move owner);',
                "expected &HeapAllocator",
            ],
        ]) {
            const output = compileText(
                context,
                ws,
                `fn exercise() -> Result<void, TextError> { ${setup} ${body} return Result.Ok(); } fn main() -> i32 { return 0; }`,
                false,
                true,
            );
            const stderr = output.stderr;
            reject(output);
            assert.ok(stderr.includes(message), `${stderr}`);
        }
    },
    string_literals_have_static_storage_and_checked_escapes(context) {
        const source = `
        fn message() -> Text<'static> { return "A\\n\\u{e9}\\0"; }
        fn main() -> i32 {
            const value = message();
            const text_bytes = intrinsic.text.bytes(value);
            if intrinsic.text.len(value) != 5 || text_bytes[0] != 65 || text_bytes[1] != 10
                || text_bytes[2] != 195 || text_bytes[3] != 169 || text_bytes[4] != 0 { return 1; }
            const raw = b"\\xFF\\0Z";
            if intrinsic.mem.len(raw) != 3 || raw[0] != 255 || raw[1] != 0 || raw[2] != 90 { return 2; }
            if intrinsic.text.len("é") != 2 || intrinsic.text.len("") != 0 { return 3; }
            return 42;
        }
    `;
        const workspace = context.workspace();
        runText(context, workspace, source, true);
        runText(context, workspace, source, false);
    },
    string_literals_reject_malformed_escapes_and_invalid_utf8(context) {
        for (const [source, reason] of [
            ['fn main() -> i32 { const x = "\\q"; return 0; }', "unknown string escape"],
            ['fn main() -> i32 { const x = "\\xG0"; return 0; }', "invalid hex byte escape"],
            ['fn main() -> i32 { const x = "\\xFF"; return 0; }', "text literal is not valid UTF-8"],
            ['fn main() -> i32 { const x = "\\u{d800}"; return 0; }', "invalid Unicode scalar value"],
            ['fn main() -> i32 { const x = b"\\u{41}"; return 0; }', "unknown string escape"],
            ['fn main() -> i32 { const x = "unterminated; return 0; }', "unterminated string literal"],
        ]) {
            const output = compileText(context, context.workspace(), source, false, true);
            reject(output);
            assert.ok(output.stderr.includes(reason), `${source}: ${output.stderr}`);
        }
        const borrowed =
            "fn bad<'a>(value: Text<'a>) -> Text<'static> { return value; } fn main() -> i32 { return 0; }";
        const output = compileText(context, context.workspace(), borrowed, false, true);
        reject(output);
        assert.ok(output.stderr.includes("returned borrow is not justified"));
    },
    byte_character_literals_have_u8_type_and_checked_escapes(context) {
        const workspace = context.workspace();
        const source = `
        fn main() -> i32 {
            const a: u8 = b'A';
            if a != 65 || b'\\n' != 10 || b'\\'' != 39 || b'\\\\' != 92
                || b'\\xFF' != 255 || b'0' != 48 { return 1; }
            return 42;
        }
    `;
        runText(context, workspace, source, true);
        for (const [literal, reason] of [
            ["b''", "exactly one byte"],
            ["b'AB'", "exactly one byte"],
            ["b'é'", "ASCII or escapes"],
            ["b'\\q'", "unknown string escape"],
            ["b'\\xGG'", "invalid hex byte escape"],
            ["b'\\u{41}'", "unknown string escape"],
            ["b'A", "unterminated byte character literal"],
        ]) {
            const source = `fn main() -> i32 { const value = ${literal}; return 0; }`;
            const output = compileText(context, context.workspace(), source, false, true);
            reject(output);
            assert.ok(output.stderr.includes(reason), `${literal}: ${output.stderr}`);
        }
        const output = compileText(
            context,
            context.workspace(),
            "fn main() -> i32 { const value: i32 = b'A'; return value; }",
            false,
            true,
        );
        reject(output);
        assert.ok(output.stderr.includes("expected i32, found u8"));
    },
    validates_borrowed_buffer_slices_without_allocating(context) {
        runText(
            context,
            context.workspace(),
            `
        fn main() -> i32 {
            var storage: [u8; 3] = [0; 3];
            var allocator = intrinsic.mem.fixed(&mut storage);
            const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 3, 65);
            match intrinsic.text.validate(intrinsic.mem.slice(&buffer)) {
                Result.Ok(value) => {
                    const bytes = intrinsic.text.bytes(value);
                    const valid = intrinsic.text.len(value) == 3 && bytes[2] == 65;
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    if valid { return 42; }
                    return 1;
                }
                Result.Err(error) => {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 2;
                }
            }
        }
        `,
            true,
        );
    },
    copies_text_and_c_strings_with_explicit_allocator_cleanup(context) {
        const workspace = context.workspace();
        for (const checks of [true, false]) {
            runText(context, workspace, read(join(root, "examples/text.zeo")), checks);
        }
    },
    handles_empty_text_capacity_failure_and_independent_owned_storage(context) {
        runText(
            context,
            context.workspace(),
            `
        fn copy<'a>(allocator: &'a mut FixedAllocator) -> Result<OwnedString<'a>, TextError> {
            const source: [u8; 2] = [65, 66];
            match intrinsic.text.validate(&source) {
                Result.Ok(value) => {
                    return intrinsic.text.copy(move allocator, value);
                }
                Result.Err(error) => { return Result.Err(error); }
            }
        }
        fn main() -> i32 {
            var storage: [u8; 2] = [0; 2];
            var allocator = intrinsic.mem.fixed(&mut storage);
            match copy(&mut allocator) {
                Result.Ok(owner) => {
                    const view = intrinsic.text.view(&owner);
                    const bytes = intrinsic.text.bytes(view);
                    const valid = bytes[0] == 65 && bytes[1] == 66;
                    intrinsic.text.release(move owner);
                    intrinsic.mem.end(move allocator);
                    if !valid { return 1; }
                }
                Result.Err(error) => { intrinsic.mem.end(move allocator); return 9; }
            }
            var empty: [u8; 0] = [];
            var zero = intrinsic.mem.fixed(&mut empty);
            const input: [u8; 0] = [];
            match intrinsic.text.validate(&input) {
                Result.Ok(value) => {
                    match intrinsic.text.copy(&mut zero, value) {
                        Result.Ok(owner) => {
                            const bytes = intrinsic.text.bytes(intrinsic.text.view(&owner));
                            const valid: bool;
                            unsafe { valid = !intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(bytes)); }
                            intrinsic.text.release(move owner);
                            if !valid { intrinsic.mem.end(move zero); return 10; }
                        }
                        Result.Err(error) => { intrinsic.mem.end(move zero); return 2; }
                    }
                    match intrinsic.text.c_string(&mut zero, value) {
                        Result.Ok(owner) => { intrinsic.text.release(move owner); intrinsic.mem.end(move zero); return 3; }
                        Result.Err(error) => {
                            match error { TextError.OutOfMemory => {} _ => { intrinsic.mem.end(move zero); return 4; } }
                        }
                    }
                    intrinsic.mem.end(move zero);
                    var byte: [u8; 1] = [99];
                    var one = intrinsic.mem.fixed(&mut byte);
                    match intrinsic.text.c_string(&mut one, value) {
                        Result.Ok(owner) => {
                            const bytes = intrinsic.text.c_bytes(&owner);
                            const valid = intrinsic.mem.len(bytes) == 1 && bytes[0] == 0;
                            const pointer = intrinsic.text.c_ptr(&owner);
                            unsafe { const first = intrinsic.mem.raw_read(pointer, 0); if first != 0 { intrinsic.text.release(move owner); intrinsic.mem.end(move one); return 5; } }
                            intrinsic.text.release(move owner); intrinsic.mem.end(move one);
                            if !valid { return 6; }
                        }
                        Result.Err(error) => { intrinsic.mem.end(move one); return 7; }
                    }
                }
                Result.Err(error) => { intrinsic.mem.end(move zero); return 8; }
            }
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            match intrinsic.text.copy_heap(&heap, "") {
                Result.Ok(owner) => {
                    defer intrinsic.text.release(move owner);
                    const bytes = intrinsic.text.bytes(intrinsic.text.view(&owner));
                    unsafe {
                        if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(bytes)) { return 11; }
                    }
                    return 42;
                }
                Result.Err(_) => return 12,
            }
        }
    `,
            true,
        );
    },
    permits_user_types_to_shadow_text_names(context) {
        const workspace = context.workspace();
        for (const name of ["Text", "OwnedString", "CString", "TextError"]) {
            const source = `struct ${name} { value: i32 } fn make() -> ${name} { return ${name} { value: 42 }; } fn main() -> i32 { const value = make(); return value.value; }`;
            const output = compileText(context, workspace, source, false, true);
            succeed(output);
        }
    },
    rejects_text_aliasing_escapes_and_unreleased_owners(context) {
        const workspace = context.workspace();
        const cases = [
            [
                "fn escape() -> Text { const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { return value; } Result.Err(error) => { return escape(); } } } fn main() -> i32 { return 42; }",
                "returned borrow",
            ],
            [
                "fn main() -> i32 { var bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { bytes[0] = 0; const length = intrinsic.text.len(value); return 42; } Result.Err(error) => { return 1; } } }",
                "live borrow",
            ],
            [
                "fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { match intrinsic.text.copy(&mut allocator, value) { Result.Ok(owner) => { return 42; } Result.Err(error) => {} } } Result.Err(error) => {} } intrinsic.mem.end(move allocator); return 1; }",
                "resource",
            ],
            [
                "fn main() -> i32 { const bytes: [u8; 1] = [65]; const invalid: Text = bytes; return 42; }",
                "expected Text",
            ],
            [
                "fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { match intrinsic.text.copy(&mut allocator, value) { Result.Ok(owner) => { const view = intrinsic.text.view(&owner); intrinsic.text.release(move owner); const length = intrinsic.text.len(view); } Result.Err(error) => {} } } Result.Err(error) => {} } intrinsic.mem.end(move allocator); return 42; }",
                "live borrow",
            ],
            [
                "fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const bytes: [u8; 1] = [65]; match intrinsic.text.validate(&bytes) { Result.Ok(value) => { match intrinsic.text.copy(&mut allocator, value) { Result.Ok(owner) => { intrinsic.mem.end(move allocator); intrinsic.text.release(move owner); return 42; } Result.Err(error) => {} } } Result.Err(error) => {} } intrinsic.mem.end(move allocator); return 1; }",
                "live borrow",
            ],
        ];
        for (const [source, message] of cases) {
            const output = compileText(context, workspace, source, false, true);
            reject(output);
            assert.ok(output.stderr.includes(message), `${output.stderr}`);
        }
    },
    text_equals_and_parse_integers(context) {
        const source = `
        fn main() -> i32 {
            if !intrinsic.text.equals("hello", "hello") { return 1; }
            if intrinsic.text.equals("hello", "world") { return 2; }
            if intrinsic.text.equals("hello", "hell") { return 3; }
            if !intrinsic.text.equals("", "") { return 4; }

            match intrinsic.text.parse_i64("0") {
                Option.Some(v) => { if v != 0 { return 5; } }
                Option.None => { return 6; }
            }
            match intrinsic.text.parse_i64("-42") {
                Option.Some(v) => { if v != -42 { return 7; } }
                Option.None => { return 8; }
            }
            const min_i64: i64 = -9223372036854775807 - 1;
            match intrinsic.text.parse_i64("-9223372036854775808") {
                Option.Some(v) => { if v != min_i64 { return 9; } }
                Option.None => { return 10; }
            }
            const max_i64: i64 = 9223372036854775807;
            match intrinsic.text.parse_i64("9223372036854775807") {
                Option.Some(v) => { if v != max_i64 { return 11; } }
                Option.None => { return 12; }
            }
            match intrinsic.text.parse_i64("9223372036854775808") {
                Option.Some(_) => { return 13; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("-9223372036854775809") {
                Option.Some(_) => { return 14; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("") {
                Option.Some(_) => { return 15; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("-") {
                Option.Some(_) => { return 16; }
                Option.None => {}
            }
            match intrinsic.text.parse_i64("12a") {
                Option.Some(_) => { return 17; }
                Option.None => {}
            }

            match intrinsic.text.parse_u64("0") {
                Option.Some(v) => { if v != 0 { return 18; } }
                Option.None => { return 19; }
            }
            const max_u64: u64 = 18446744073709551615;
            match intrinsic.text.parse_u64("18446744073709551615") {
                Option.Some(v) => { if v != max_u64 { return 20; } }
                Option.None => { return 21; }
            }
            match intrinsic.text.parse_u64("18446744073709551616") {
                Option.Some(_) => { return 22; }
                Option.None => {}
            }
            match intrinsic.text.parse_u64("-1") {
                Option.Some(_) => { return 23; }
                Option.None => {}
            }
            match intrinsic.text.parse_u64("") {
                Option.Some(_) => { return 24; }
                Option.None => {}
            }
            return 42;
        }
    `;
        const workspace = context.workspace();
        runText(context, workspace, source, true);
        runText(context, workspace, source, false);
    },
    text_search_returns_utf8_byte_offsets(context) {
        const source =
            `use intrinsic;
` +
            read(join(root, "tests/fixtures/text_search.zeo")) +
            "fn main() -> i32 { return probe_text(169); }";
        const workspace = context.workspace();
        runText(context, workspace, source, true);
        runText(context, workspace, source, false);
    },
    c_string_into_writes_only_the_terminated_prefix(context) {
        const ws = context.workspace();
        runText(
            context,
            ws,
            `
const CAPACITY: usize = 4;

fn error_code(error: TextError) -> i32 {
    match error {
        TextError.InvalidUtf8 => return 1,
        TextError.EmbeddedZero => return 2,
        TextError.OutOfMemory => return 3,
    }
}

fn expect_error(result: Result<Slice, TextError>, expected: TextError) -> bool {
    match result {
        Result.Ok(_) => return false,
        Result.Err(error) => return error_code(error) == error_code(expected),
    }
}

fn exercise() -> Result<i32, TextError> {
    var storage: [u8; CAPACITY] = [b'x'; CAPACITY];
    {
        const bytes = try intrinsic.text.c_string_into(&mut storage, "");
        if intrinsic.mem.len(bytes) != 1 || bytes[0] != 0 { return Result.Ok(1); }
    }
    if storage[1] != b'x' { return Result.Ok(2); }
    {
        const bytes = try intrinsic.text.c_string_into(&mut storage, "abc");
        if intrinsic.mem.len(bytes) != CAPACITY || bytes[0] != b'a' || bytes[3] != 0 {
            return Result.Ok(3);
        }
        if storage[2] != b'c' { return Result.Ok(4); }
    }
    if !expect_error(intrinsic.text.c_string_into(&mut storage, "abcd"), TextError.OutOfMemory) {
        return Result.Ok(5);
    }
    if !expect_error(intrinsic.text.c_string_into(&mut storage, "z\\0"), TextError.EmbeddedZero) {
        return Result.Ok(6);
    }
    if storage[0] != b'a' || storage[1] != b'b' || storage[2] != b'c' || storage[3] != 0 {
        return Result.Ok(7);
    }
    {
        var allocator = intrinsic.mem.fixed(&mut storage);
        defer intrinsic.mem.end(move allocator);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, CAPACITY, 0);
        defer intrinsic.mem.release(move buffer);
        var view = intrinsic.mem.slice_mut(&mut buffer);
        const bytes = try intrinsic.text.c_string_into(&mut view, "\\u{E9}");
        if intrinsic.mem.len(bytes) != 3 || bytes[0] != 0xC3 || bytes[1] != 0xA9 || bytes[2] != 0 {
            return Result.Ok(8);
        }
    }
    var zero: [u8; 0] = [0; 0];
    if !expect_error(intrinsic.text.c_string_into(&mut zero, ""), TextError.OutOfMemory) {
        return Result.Ok(9);
    }
    if !expect_error(intrinsic.text.c_string_into(&mut zero, "\\0"), TextError.EmbeddedZero) {
        return Result.Ok(10);
    }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 11, }
}
`,
            false,
        );
        const stack_only = `
fn call(value: Text) -> i32 {
    var buffer: [u8; 4] = [0; 4];
    match intrinsic.text.c_string_into(&mut buffer, value) {
        Result.Ok(bytes) => {
            if intrinsic.mem.slices_equal(bytes, b"abc\\0") { return 42; }
            return 1;
        }
        Result.Err(_) => return 2,
    }
}
`;
        const c = compileText(
            context,
            ws,
            `${stack_only}
fn main() -> i32 { return call("abc"); }`,
            false,
            true,
        );
        succeed(c);
        const generated = read(ws.path("out.c"));
        assert.ok(!generated.includes("zeo_text_copy_small("));
        assert.ok(!generated.includes("zeo_heap_allocate("));
        assert.ok(!generated.includes("zeo_release("));
        ws.write(
            "app/main.zeo",
            `${stack_only}
export C fn run() -> i32 { return call("abc"); }`,
        );
        assertFreestandingText(context, ws, "run");
    },
    c_string_into_rejects_invalid_destinations_and_aliases(context) {
        const ws = context.workspace();
        for (const [body, message] of [
            ['_ = intrinsic.text.c_string_into(&buf, "");', "requires &mut [u8; N] or &mut SliceMut"],
            ['_ = intrinsic.text.c_string_into(buf, "");', "requires &mut [u8; N] or &mut SliceMut"],
            [
                'var words: [u16; 1] = [0; 1]; _ = intrinsic.text.c_string_into(&mut words, "");',
                "requires &mut [u8; N] or &mut SliceMut",
            ],
            [
                'const slice = b"x"; _ = intrinsic.text.c_string_into(&slice, "");',
                "requires &mut [u8; N] or &mut SliceMut",
            ],
            [
                "const bytes = try intrinsic.text.c_string_into(&mut buf, \"\"); buf[0] = b'x'; _ = bytes[0];",
                "live borrow",
            ],
            [
                "const text = try intrinsic.text.validate(&buf); _ = try intrinsic.text.c_string_into(&mut buf, text);",
                "live borrow",
            ],
            [
                "var allocator = intrinsic.mem.fixed(&mut buf); defer intrinsic.mem.end(move allocator); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); defer intrinsic.mem.release(move buffer); var view = intrinsic.mem.slice_mut(&mut buffer); const bytes = try intrinsic.text.c_string_into(&mut view, \"\"); view[0] = b'x'; _ = bytes[0];",
                "live borrow",
            ],
        ]) {
            const output = compileText(
                context,
                ws,
                `fn exercise() -> Result<void, TextError> { var buf: [u8; 4] = [0; 4]; ${body} return Result.Ok(); } fn main() -> i32 { return 0; }`,
                false,
                true,
            );
            const stderr = output.stderr;
            reject(output);
            assert.ok(stderr.includes(message), `${body}: ${stderr}`);
        }
    },
    small_c_string_moves_inline_bytes_and_releases_spills_across_units(context) {
        const ws = context.workspace();
        ws.write(
            "app/factory/factory.zeo",
            `
const INLINE_CAPACITY: usize = 4;

pub fn exact<'a>(heap: &'a HeapAllocator, value: Text) -> Result<SmallCString<'a, INLINE_CAPACITY>, TextError> {
    return intrinsic.text.c_string_small(heap, value);
}

pub fn generic<'a, const N: usize>(heap: &'a HeapAllocator, value: Text) -> Result<SmallCString<'a, N>, TextError> {
    return intrinsic.text.c_string_small((N + 0), heap, value);
}

pub fn doubled<const N: usize>(heap: &HeapAllocator, value: Text) -> Result<bool, TextError> {
    const owner = try intrinsic.text.c_string_small(comptime if N > 0 { N * 2 } else { 1 }, heap, value);
    defer intrinsic.text.release(move owner);
    return Result.Ok(intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&owner), b"abcdefg\\0"));
}
`,
        );
        ws.write(
            "app/dispose/dispose.zeo",
            `
pub fn release(owner: SmallCString<4>) -> void {
    intrinsic.text.release(move owner);
}
`,
        );
        const body = `
use factory;
use dispose;
const INLINE_CAPACITY: usize = 4;
const LONG_LENGTH: usize = 4097;
const LONG_TEXT: Text = "@LONG@";

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const EMPTY_CAPACITY: usize = 1;
    const empty_result: Result<SmallCString<EMPTY_CAPACITY>, TextError> = intrinsic.text.c_string_small(1, &heap, "");
    const empty = try move empty_result;
    defer intrinsic.text.release(move empty);
    const exact = try factory.exact(&heap, "abc");
    defer dispose.release(move exact);
    const spilled = try factory.generic::<comptime 4>(&heap, "abcd");
    defer dispose.release(move spilled);
    const long = try intrinsic.text.c_string_small(INLINE_CAPACITY, &heap, LONG_TEXT);
    defer dispose.release(move long);

    const empty_bytes = intrinsic.text.c_bytes(&empty);
    if intrinsic.mem.len(empty_bytes) != 1 || empty_bytes[0] != 0 { return Result.Ok(1); }
    const exact_bytes = intrinsic.text.c_bytes(&exact);
    if intrinsic.mem.len(exact_bytes) != INLINE_CAPACITY || exact_bytes[0] != b'a' || exact_bytes[2] != b'c' || exact_bytes[3] != 0 {
        return Result.Ok(2);
    }
    // SAFETY: exact owns the terminated bytes and stays in place through these reads.
    unsafe {
        const ptr = intrinsic.text.c_ptr(&exact);
        if intrinsic.mem.raw_read(ptr, 0) != b'a' || intrinsic.mem.raw_read(ptr, 3) != 0 {
            return Result.Ok(3);
        }
    }
    const spilled_bytes = intrinsic.text.c_bytes(&spilled);
    if intrinsic.mem.len(spilled_bytes) != INLINE_CAPACITY + 1 || spilled_bytes[3] != b'd' || spilled_bytes[4] != 0 {
        return Result.Ok(4);
    }
    const long_bytes = intrinsic.text.c_bytes(&long);
    if intrinsic.mem.len(long_bytes) != LONG_LENGTH + 1 || long_bytes[LONG_LENGTH] != 0 {
        return Result.Ok(5);
    }
    for i in 0..LONG_LENGTH {
        if long_bytes[i] != b'x' { return Result.Ok(6); }
    }
    match intrinsic.text.c_string_small(1, &heap, "a\\0b") {
        Result.Ok(unexpected) => {
            intrinsic.text.release(move unexpected);
            return Result.Ok(7);
        }
        Result.Err(error) => {
            match error {
                TextError.EmbeddedZero => {}
                TextError.InvalidUtf8 => return Result.Ok(8),
                TextError.OutOfMemory => return Result.Ok(8),
            }
        }
    }
    if !(try factory.doubled::<comptime 4>(&heap, "abcdefg")) { return Result.Ok(11); }
    @LEGACY@
    return Result.Ok(42);
}
`.replaceAll("@LONG@", "x".repeat(4097));
        const native = body.replaceAll(
            "@LEGACY@",
            `
    const legacy = try intrinsic.text.c_string_heap(&heap, "legacy");
    defer intrinsic.text.release(move legacy);
    const legacy_bytes = intrinsic.text.c_bytes(&legacy);
    if legacy_bytes[0] != b'l' { return Result.Ok(9); }
`,
        );
        const entry =
            "fn entry() -> i32 { match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 10, } }";
        ws.write(
            "app/main.zeo",
            `${native}
${entry}
fn main() -> i32 { return entry(); }`,
        );
        const result = ws.buildProgram(ws.path("app"));
        succeed(result);
        assert.equal(ws.runExe().status, 42);
        const wasm = body.replaceAll("@LEGACY@", "");
        ws.write(
            "app/main.zeo",
            `${wasm}
${entry}
export C fn run() -> i32 { return entry(); }`,
        );
        assertFreestandingText(context, ws, "run");
    },
    small_c_string_requires_valid_capacity_and_linear_ownership(context) {
        const ws = context.workspace();
        for (const [declaration, body, message] of [
            ["fn dispose(s: SmallCString) -> void {}", "", "requires a usize capacity"],
            [
                "fn dispose<'a>(s: SmallCString<'a>) -> void {}",
                "",
                "optional lifetime and one usize capacity",
            ],
            ["fn dispose(s: SmallCString<0>) -> void {}", "", "capacity must be at least 1"],
            ["fn dispose(s: SmallCString<1, 2>) -> void {}", "", "optional lifetime and one usize capacity"],
            [
                "",
                'const owner = try intrinsic.text.c_string_small(0, &heap, ""); intrinsic.text.release(move owner);',
                "capacity must be at least 1",
            ],
            [
                "",
                'const owner = try intrinsic.text.c_string_small(&heap, ""); intrinsic.text.release(move owner);',
                "requires a capacity argument",
            ],
            [
                "",
                'var cap: usize = 1; const owner = try intrinsic.text.c_string_small(cap, &heap, ""); intrinsic.text.release(move owner);',
                "compile-time usize",
            ],
            [
                "",
                'const owner = try intrinsic.text.c_string_small(1, &heap, "");',
                "unreleased resource owner 'owner'",
            ],
            [
                "",
                'const owner = try intrinsic.text.c_string_small(1, &heap, ""); const bytes = intrinsic.text.c_bytes(&owner); intrinsic.text.release(move owner); _ = bytes[0];',
                "live borrow",
            ],
            [
                "",
                'const owner = try intrinsic.text.c_string_small(1, &heap, ""); intrinsic.mem.end(move heap); intrinsic.text.release(move owner);',
                "live borrow",
            ],
            [
                "",
                'var owner = try intrinsic.text.c_string_small(1, &heap, ""); _ = intrinsic.text.c_ptr(&mut owner); intrinsic.text.release(move owner);',
                "expected &CString or &SmallCString<N>",
            ],
            [
                "",
                'var owner = try intrinsic.text.c_string_small(1, &heap, ""); _ = intrinsic.text.c_bytes(&mut owner); intrinsic.text.release(move owner);',
                "expected &CString or &SmallCString<N>",
            ],
        ]) {
            const cleanup = body.includes("intrinsic.mem.end(move heap)")
                ? "errdefer intrinsic.mem.end(move heap);"
                : "defer intrinsic.mem.end(move heap);";
            const output = compileText(
                context,
                ws,
                `${declaration}
fn exercise() -> Result<void, TextError> { var heap = intrinsic.mem.heap(); ${cleanup} ${body} return Result.Ok(); } fn main() -> i32 { return 0; }`,
                false,
                true,
            );
            const stderr = output.stderr;
            reject(output);
            assert.ok(stderr.includes(message), `${declaration} ${body}: ${stderr}`);
        }
    },
    small_c_string_rejects_non_usize_capacity_types_and_runtime_expressions(context) {
        const ws = context.workspace();
        for (const [source, message] of [
            [
                `const N: i32 = 4;
fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, N>, TextError> {
    return intrinsic.text.c_string_small(heap, "a");
}`,
                "SmallCString capacity must have type usize",
            ],
            [
                `fn check(heap: &HeapAllocator) -> Result<void, TextError> {
    const N: i32 = 4;
    const result: Result<SmallCString<N>, TextError> = intrinsic.text.c_string_small(heap, "a");
    const owner = try move result;
    intrinsic.text.release(move owner);
    return Result.Ok();
}`,
                "SmallCString capacity must have type usize",
            ],
            [
                `fn make<'a, const N: u8>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, N>, TextError> {
    return intrinsic.text.c_string_small(heap, "a");
}`,
                "SmallCString capacity must have type usize",
            ],
            [
                `const N: i32 = 4;
fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(N, heap, "a");
}`,
                "expected usize, found i32",
            ],
            [
                `fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    const N: i32 = 4;
    return intrinsic.text.c_string_small(N, heap, "a");
}`,
                "expected usize, found i32",
            ],
            [
                `fn make<'a, const N: u8>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(N, heap, "a");
}`,
                "expected usize, found u8",
            ],
            [
                `fn make<'a, const M: i32>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(M + 0, heap, "a");
}`,
                "expected usize, found i32",
            ],
            [
                `fn make<'a>(heap: &'a HeapAllocator, runtime_n: usize) -> Result<SmallCString<'a, 4>, TextError> {
    return intrinsic.text.c_string_small(runtime_n + 0, heap, "a");
}`,
                "text.c_string_small capacity must be a compile-time usize",
            ],
        ]) {
            const output = compileText(
                context,
                ws,
                `${source}
fn main() -> i32 { return 0; }`,
                false,
                true,
            );
            const stderr = output.stderr;
            reject(output);
            assert.ok(
                stderr.includes(message),
                `${source}
${stderr}`,
            );
        }
    },
    small_c_string_evaluates_const_generic_capacities_after_specialization(context) {
        const ws = context.workspace();
        runText(
            context,
            ws,
            `
interface Convert {
    fn verify(heap: &HeapAllocator) -> Result<bool, TextError>;
}

struct Capacity<const N: usize> { marker: bool }

impl<const N: usize> Convert for Capacity<N> {
    fn verify(heap: &HeapAllocator) -> Result<bool, TextError> {
        const inline_owner = try intrinsic.text.c_string_small(N - 1, heap, "ab");
        defer intrinsic.text.release(move inline_owner);
        const spilled = try intrinsic.text.c_string_small(N - 2, heap, "ab");
        defer intrinsic.text.release(move spilled);
        const divided = try intrinsic.text.c_string_small(N / 2, heap, "a");
        defer intrinsic.text.release(move divided);
        return Result.Ok(
            intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&inline_owner), b"ab\\0")
            && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&spilled), b"ab\\0")
            && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&divided), b"a\\0")
        );
    }
}

fn verify_impl<T: Convert>(heap: &HeapAllocator) -> Result<bool, TextError> {
    return T.verify(heap);
}

fn verify_function<const N: usize>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const INLINE: usize = N - 1;
    const result: Result<SmallCString<INLINE>, TextError> = intrinsic.text.c_string_small(INLINE, heap, "ab");
    const inline_owner = try move result;
    defer intrinsic.text.release(move inline_owner);
    const spilled = try intrinsic.text.c_string_small(comptime if N > 2 { N - 2 } else { 1 }, heap, "ab");
    defer intrinsic.text.release(move spilled);
    const divided = try intrinsic.text.c_string_small(N / 2, heap, "a");
    defer intrinsic.text.release(move divided);
    return Result.Ok(
        intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&inline_owner), b"ab\\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&spilled), b"ab\\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&divided), b"a\\0")
    );
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    if !(try verify_function::<comptime 4>(&heap)) { return Result.Ok(1); }
    if !(try verify_impl::<Capacity<4>>(&heap)) { return Result.Ok(2); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 3, }
}
`,
            true,
        );
    },
    small_c_string_rejects_invalid_generic_capacities(context) {
        const ws = context.workspace();
        for (const [capacity, specialize, message] of [
            ["N - 1", true, "capacity must be at least 1"],
            ["N - 2", true, "capacity must be a compile-time usize"],
            ["N - N", false, "capacity must be at least 1"],
            ["N * 0", false, "capacity must be at least 1"],
            ["N / 0", false, "capacity must be a compile-time usize"],
            ["N + runtime_x", false, "capacity must be a compile-time usize"],
        ] as const) {
            const main = specialize
                ? `
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match convert::<comptime 1>(&heap, 0) {
        Result.Ok => return 42,
        Result.Err(_) => return 1,
    }
}
`
                : "fn main() -> i32 { return 42; }";
            const source = `
fn convert<const N: usize>(heap: &HeapAllocator, runtime_x: usize) -> Result<void, TextError> {
    const owner = try intrinsic.text.c_string_small(${capacity}, heap, "a");
    intrinsic.text.release(move owner);
    return Result.Ok();
}
${main}
`;
            const result = compileText(context, ws, source, false, true);
            const stderr = result.stderr;
            assert.ok(result.status === 1 && stderr.includes(message), `${capacity}: ${stderr}`);
        }
    },
    small_c_string_evaluates_associated_constants_in_types_and_calls(context) {
        const ws = context.workspace();
        runText(
            context,
            ws,
            `
interface Capacity {
    const N: usize = 8;
    fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, Self.N>, TextError> {
        return intrinsic.text.c_string_small(Self.N, heap, "abc");
    }
}
impl Capacity for i32 { const N: usize = 4; }
impl Capacity for i64 {
    const N: usize = 5;
    fn make<'a>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, Self.N>, TextError> {
        return intrinsic.text.c_string_small(heap, "abc");
    }
}

fn explicit<'a, T: Capacity>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, T.N>, TextError> {
    return intrinsic.text.c_string_small(T.N, heap, "abc");
}

fn inferred<'a, T: Capacity>(heap: &'a HeapAllocator) -> Result<SmallCString<'a, T.N>, TextError> {
    return intrinsic.text.c_string_small(heap, "abc");
}

fn verify<T: Capacity>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const CAP: usize = T.N;
    const result: Result<SmallCString<CAP>, TextError> = intrinsic.text.c_string_small(CAP, heap, "abc");
    const local = try move result;
    defer intrinsic.text.release(move local);
    const spilled = try intrinsic.text.c_string_small(T.N - 1, heap, "abc");
    defer intrinsic.text.release(move spilled);
    const conditional = try intrinsic.text.c_string_small(comptime if T.N > 2 { T.N - 2 } else { 1 }, heap, "abc");
    defer intrinsic.text.release(move conditional);
    const TRIMMED: usize = T.N - 1;
    const via_alias = try intrinsic.text.c_string_small(comptime if TRIMMED > 2 { TRIMMED - 2 } else { 1 }, heap, "abc");
    defer intrinsic.text.release(move via_alias);
    const from_method = try T.make(heap);
    defer intrinsic.text.release(move from_method);
    return Result.Ok(
        intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&local), b"abc\\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&spilled), b"abc\\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&conditional), b"abc\\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&from_method), b"abc\\0")
    );
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const a: SmallCString<4> = try explicit::<i32>(&heap);
    defer intrinsic.text.release(move a);
    const b: SmallCString<4> = try inferred::<i32>(&heap);
    defer intrinsic.text.release(move b);
    if !intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&a), b"abc\\0") { return Result.Ok(1); }
    if !intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&b), b"abc\\0") { return Result.Ok(2); }
    if !(try verify::<i32>(&heap)) { return Result.Ok(3); }
    if !(try verify::<i64>(&heap)) { return Result.Ok(5); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 4, }
}
`,
            true,
        );
    },
    small_c_string_rejects_invalid_associated_capacities(context) {
        const ws = context.workspace();
        for (const [requirement, implementation, annotation, capacity, specialize, message] of [
            ["const BAD: i32 = 4;", "", "", "T.BAD", false, "expected usize, found i32"],
            [
                "const BAD: i32 = 4;",
                "",
                ": Result<SmallCString<T.BAD>, TextError>",
                "",
                false,
                "SmallCString capacity must have type usize",
            ],
            ["const N: usize = 4;", "const N: usize = 0;", "", "T.N", true, "capacity must be at least 1"],
            ["const N: usize = 4;", "", "", "T.N - T.N", false, "capacity must be at least 1"],
            [
                "fn size() -> usize { return 4; }",
                "",
                "",
                "T.size()",
                false,
                "capacity must be a compile-time usize",
            ],
        ] as const) {
            const argument = capacity.length === 0 ? "" : `${capacity}, `;
            const main = specialize
                ? `
fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match convert::<i32>(&heap) {
        Result.Ok => return 42,
        Result.Err(_) => return 1,
    }
}
`
                : "fn main() -> i32 { return 42; }";
            const source = `
interface Capacity { ${requirement} }
impl Capacity for i32 { ${implementation} }
fn convert<T: Capacity>(heap: &HeapAllocator) -> Result<void, TextError> {
    const result${annotation} = intrinsic.text.c_string_small(${argument}heap, "a");
    const owner = try move result;
    intrinsic.text.release(move owner);
    return Result.Ok();
}
${main}
`;
            const result = compileText(context, ws, source, false, true);
            const stderr = result.stderr;
            assert.ok(result.status === 1 && stderr.includes(message), `${capacity}${annotation}: ${stderr}`);
        }
    },
    small_c_string_comptime_conditionals_accept_const_generic_aliases(context) {
        const ws = context.workspace();
        runText(
            context,
            ws,
            `
fn verify<const N: usize>(heap: &HeapAllocator, expected_capacity: usize) -> Result<bool, TextError> {
    const CAP: usize = N - 1;
    const FLAG: bool = CAP > 2;
    const SELECTED: usize = comptime if FLAG { CAP - 2 } else { 1 };
    const result: Result<SmallCString<SELECTED>, TextError> =
        intrinsic.text.c_string_small(comptime if CAP > 2 { CAP - 2 } else { 1 }, heap, "a");
    const direct = try move result;
    defer intrinsic.text.release(move direct);

    const FROM_IF: usize = comptime if N > 2 { N - 2 } else { 1 };
    const aliased = try intrinsic.text.c_string_small(FROM_IF, heap, "a");
    defer intrinsic.text.release(move aliased);

    comptime if FLAG {
        if SELECTED != expected_capacity { return Result.Ok(false); }
    } else {
        if SELECTED != 1 || SELECTED != expected_capacity { return Result.Ok(false); }
    }
    return Result.Ok(
        intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&direct), b"a\\0")
        && intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&aliased), b"a\\0")
    );
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    if !(try verify::<comptime 4>(&heap, 1)) { return Result.Ok(1); }
    if !(try verify::<comptime 6>(&heap, 3)) { return Result.Ok(2); }
    if !(try verify::<comptime 3>(&heap, 1)) { return Result.Ok(4); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 3, }
}
`,
            true,
        );
    },
    small_c_string_rejects_runtime_conditionals_in_uncalled_generics(context) {
        const ws = context.workspace();
        for (const [setup, capacity, message] of [
            ["", "if N > 2 { N - 2 } else { 1 }", "capacity must be a compile-time usize"],
            [
                "const CAP: usize = if N > 2 { N - 2 } else { 1 };",
                "CAP",
                "capacity must be a compile-time usize",
            ],
            [
                "",
                "comptime if N > 2 { if N > 3 { N - 2 } else { 1 } } else { 1 }",
                "capacity must be a compile-time usize",
            ],
            [
                "var cap: usize = N - 1;",
                "comptime if cap > 2 { 2 } else { 1 }",
                "comptime if requires a compile-time boolean condition",
            ],
        ]) {
            const body = `{
    ${setup}
    const owner = try intrinsic.text.c_string_small(${capacity}, heap, "a");
    intrinsic.text.release(move owner);
    return Result.Ok();
}`;
            const genericFunction = `fn convert<const N: usize>(heap: &HeapAllocator) -> Result<void, TextError> ${body}`;
            const implementation = `
interface Convert { fn convert(heap: &HeapAllocator) -> Result<void, TextError>; }
struct Capacity<const N: usize> { marker: bool }
impl<const N: usize> Convert for Capacity<N> {
    fn convert(heap: &HeapAllocator) -> Result<void, TextError> ${body}
}
`;
            for (const definition of [genericFunction, implementation]) {
                const source = `${definition}
fn main() -> i32 { return 42; }`;
                const output = compileText(context, ws, source, false, true);
                const stderr = output.stderr;
                assert.ok(
                    output.status === 1 && stderr.includes(message),
                    `${source}
${stderr}`,
                );
            }
        }
    },
    small_c_string_comptime_conditions_resolve_lexical_constants(context) {
        const ws = context.workspace();
        runText(
            context,
            ws,
            `
const CAP: usize = 0;
const N: usize = 0;

fn expression<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { 42 } else { 1 };
}

fn statement<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    comptime if CAP > 2 { return 42; } else { return 1; }
}

fn parameter<const N: usize>() -> i32 {
    return comptime if N > 2 { 42 } else { 1 };
}

fn plain() -> i32 {
    const CAP: usize = 5;
    { var CAP: usize = 1; _ = CAP; }
    comptime if CAP > 2 { return 42; } else { return 1; }
}

fn plain_expression() -> i32 {
    return comptime if true {
        const CAP: usize = 5;
        comptime if CAP > 2 { 42 } else { 1 }
    } else { 1 };
}

fn convert<const N: usize>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const CAP: usize = N - 1;
    const owner = try intrinsic.text.c_string_small(comptime if CAP > 2 { CAP - 2 } else { 1 }, heap, "ab");
    defer intrinsic.text.release(move owner);
    return Result.Ok(intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&owner), b"ab\\0"));
}

fn exercise() -> Result<i32, TextError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    if expression::<comptime 6>() != 42 { return Result.Ok(1); }
    if statement::<comptime 6>() != 42 { return Result.Ok(2); }
    if parameter::<comptime 6>() != 42 { return Result.Ok(3); }
    if plain() != 42 || plain_expression() != 42 { return Result.Ok(4); }
    if !(try convert::<comptime 6>(&heap)) { return Result.Ok(5); }
    return Result.Ok(42);
}

fn main() -> i32 {
    match exercise() { Result.Ok(code) => return code, Result.Err(_) => return 6, }
}
`,
            true,
        );
    },
    comptime_conditions_reject_mutable_locals_shadowing_module_constants(context) {
        const ws = context.workspace();
        for (const source of [
            "fn choose<const N: usize>() -> i32 { var cap: usize = N - 1; return comptime if cap > 2 { 42 } else { 1 }; }",
            "fn choose() -> i32 { var cap: usize = 5; comptime if cap > 2 { return 42; } else { return 1; } }",
            "fn choose(cap: usize) -> i32 { return comptime if cap > 2 { 42 } else { 1 }; }",
        ]) {
            const output = compileText(
                context,
                ws,
                `const cap: usize = 0; ${source} fn main() -> i32 { return 0; }`,
                false,
                true,
            );
            const stderr = output.stderr;
            assert.ok(
                output.status === 1 &&
                    stderr.includes("comptime if requires a compile-time boolean condition"),
                `${stderr}`,
            );
        }
    },
    comptime_local_aliases_only_specialize_the_selected_branch(context) {
        const ws = context.workspace();
        const source = `
interface Capacity { const N: usize; }
impl Capacity for i32 { const N: usize = 6; }

fn literal_expression<const N: usize>() -> i32 {
    const FLAG: bool = true;
    return comptime if FLAG { 42 } else { missing::<i32>() };
}

fn literal_statement<const N: usize>() -> i32 {
    const FLAG: bool = true;
    comptime if FLAG { return 42; } else { return missing::<i32>(); }
}

fn parameter_alias<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { 42 } else { missing::<i32>() };
}

fn associated_alias<T: Capacity>() -> i32 {
    const CAP: usize = T.N - 1;
    comptime if CAP > 2 { return 42; } else { return missing::<i32>(); }
}

fn main() -> i32 {
    if literal_expression::<comptime 6>() != 42 { return 1; }
    if literal_statement::<comptime 6>() != 42 { return 2; }
    if parameter_alias::<comptime @N@>() != 42 { return 3; }
    return associated_alias::<i32>();
}
`;
        runText(context, ws, source.replaceAll("@N@", "6"), true);
        const output = compileText(context, ws, source.replaceAll("@N@", "2"), false, true);
        const stderr = output.stderr;
        assert.ok(
            output.status === 1 && stderr.includes("generic call requires one visible generic function"),
            `${stderr}`,
        );
    },
    comptime_conditions_reject_intermediate_integer_overflow_and_underflow(context) {
        const ws = context.workspace();
        for (const [locals, condition] of [
            ["const MAX: u8 = 255; const CAP: u8 = (MAX + 1) / 2;", "CAP == 128"],
            ["const ZERO: u8 = 0; const CAP: u8 = (ZERO - 1) + 1;", "CAP == 0"],
            ["const CAP: u8 = (255 + 1) / 2;", "CAP == 128"],
        ]) {
            for (const [generics, args] of [
                ["", ""],
                ["<const N: usize>", "::<comptime 1>"],
            ]) {
                const source = `fn choose${generics}() -> bool { ${locals} return comptime if ${condition} { true } else { false }; } fn main() -> i32 { if choose${args}() { return 42; } return 1; }`;
                const output = compileText(context, ws, source, false, true);
                const stderr = output.stderr;
                assert.ok(
                    output.status === 1 &&
                        stderr.includes("comptime if requires a compile-time boolean condition"),
                    `${source}
${stderr}`,
                );
            }
        }
    },
    comptime_branches_defer_generic_bound_errors_and_nonscalar_results(context) {
        const ws = context.workspace();
        const source = `
interface Limit { fn limit() -> i32; }

fn constrained<T: Limit>() -> i32 {
    return 0;
}

fn choose<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { 42 } else { constrained::<i32>() };
}

struct Pair { x: i32 }

fn explicit<const N: usize>() -> Pair {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { Pair { x: 42 } } else { missing::<i32>() };
}

fn inferred<const N: usize>() -> Pair {
    const CAP: usize = N - 1;
    const value = comptime if CAP <= 2 { missing::<i32>() } else { Pair { x: 42 } };
    return value;
}

fn borrowed<'a, const N: usize>(bytes: Slice<'a>) -> Slice<'a> {
    const CAP: usize = N - 1;
    return comptime if CAP > 2 { bytes } else { missing::<i32>() };
}

fn main() -> i32 {
    if choose::<comptime @N@>() != 42 { return 1; }
    const left = explicit::<comptime 6>();
    const right = inferred::<comptime 6>();
    if left.x != 42 || right.x != 42 { return 2; }
    const view = borrowed::<comptime 6>(b"a");
    if view[0] != b'a' { return 3; }
    return 42;
}
`;
        runText(context, ws, source.replaceAll("@N@", "6"), true);
        const output = compileText(context, ws, source.replaceAll("@N@", "2"), false, true);
        const stderr = output.stderr;
        assert.ok(
            output.status === 1 && stderr.includes("type does not implement required interface 'Limit'"),
            `${stderr}`,
        );
    },
    comptime_liveness_uses_preceding_constant_values(context) {
        const ws = context.workspace();
        const statement = `
const FLAG: bool = @FLAG@;
fn main() -> i32 {
    var x: i32 = 0;
    const r = &x;
    x = 1;
    const FLAG: bool = !FLAG;
    comptime if FLAG { return *r; } else { return 42; }
}
`;
        runText(context, ws, statement.replaceAll("@FLAG@", "true"), true);
        const output = compileText(context, ws, statement.replaceAll("@FLAG@", "false"), false, true);
        const stderr = output.stderr;
        assert.ok(output.status === 1 && stderr.includes("access conflicts with a live borrow"), `${stderr}`);
        runText(
            context,
            ws,
            `
const FLAG: bool = true;
fn main() -> i32 {
    var x: i32 = 0;
    const r = &x;
    x = 1;
    return if x == 1 {
        const FLAG: bool = false;
        comptime if FLAG { *r } else { 42 }
    } else { 1 };
}
`,
            true,
        );
    },
    comptime_integer_shifts_and_bitwise_operations_match_across_specialization(context) {
        const ws = context.workspace();
        for (const [parameters, args] of [
            ["", ""],
            ["<const N: usize>", "::<comptime 6>"],
        ]) {
            const run = (body: string) => {
                return `fn pick${parameters}() -> i32 { ${body} } fn main() -> i32 { return pick${args}(); }`;
            };
            runText(
                context,
                ws,
                run(`
            const S: u8 = 2;
            const CAP: u8 = 1 << 2;
            const SMALL: u8 = CAP >> 1;
            const MASKED: u8 = CAP & 6;
            const JOINED: u8 = MASKED | SMALL;
            const RESULT: u8 = JOINED ^ 2;
            return comptime if (1 << S) == 4 && CAP == 4 && SMALL == 2 && RESULT == 4 { 42 } else { 1 };
        `),
                true,
            );
            for (const [body, message] of [
                [
                    "return comptime if (1 << ((2147483647 + 1) - 2147483647)) == 2 { 42 } else { 1 };",
                    "comptime if requires a compile-time boolean condition",
                ],
                [
                    "const BAD: u8 = 1 << 8; return comptime if BAD == 0 { 42 } else { 1 };",
                    "comptime if requires a compile-time boolean condition",
                ],
                [
                    "const BAD: u8 = 2 << 7; return comptime if BAD == 0 { 42 } else { 1 };",
                    "comptime if requires a compile-time boolean condition",
                ],
                [
                    "const ZERO: u8 = 0; const BAD: u8 = -ZERO; return comptime if BAD == 0 { 42 } else { 1 };",
                    "comptime if requires a compile-time boolean condition",
                ],
            ]) {
                const source = run(body);
                const result = compileText(context, ws, source, false, true);
                const stderr = result.stderr;
                assert.ok(
                    result.status === 1 && stderr.includes(message),
                    `${source}
${stderr}`,
                );
            }
        }
    },
    comptime_abstract_validation_skips_whole_deferred_branches(context) {
        const ws = context.workspace();
        const source = `
struct Pair { x: i32 }

fn local<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    const p = comptime if CAP <= 2 {
        const t = missing::<i32>();
        t
    } else { Pair { x: 42 } };
    return p.x;
}

fn nested<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    const p = comptime if CAP <= 2 {
        comptime if CAP <= 1 { missing::<i32>() } else { missing::<i32>() }
    } else { Pair { x: 42 } };
    return p.x;
}

fn statement<const N: usize>() -> i32 {
    const CAP: usize = N - 1;
    var out: Pair;
    comptime if CAP <= 2 {
        const t = missing::<i32>();
        out = t;
    } else { out = Pair { x: 42 }; }
    return out.x;
}

fn main() -> i32 {
    if local::<comptime @LOCAL@>() != 42 { return 1; }
    if nested::<comptime @NESTED@>() != 42 { return 2; }
    return statement::<comptime @STATEMENT@>();
}
`;
        const specialize = (local: string, nested: string, statement: string) => {
            return source
                .replaceAll("@LOCAL@", local)
                .replaceAll("@NESTED@", nested)
                .replaceAll("@STATEMENT@", statement);
        };
        runText(context, ws, specialize("6", "6", "6"), true);
        for (const source of [
            specialize("2", "6", "6"),
            specialize("6", "2", "6"),
            specialize("6", "6", "2"),
        ]) {
            const output = compileText(context, ws, source, false, true);
            const stderr = output.stderr;
            assert.ok(
                output.status === 1 && stderr.includes("generic call requires one visible generic function"),
                `${stderr}`,
            );
        }
        const result = compileText(
            context,
            ws,
            `
fn choose<const N: usize>(heap: &HeapAllocator) -> Result<void, TextError> {
    const CAP: usize = N - 1;
    const owner = try intrinsic.text.c_string_small(comptime if CAP <= 2 { missing::<i32>() } else { CAP - 2 }, heap, "a");
    intrinsic.text.release(move owner);
    return Result.Ok();
}
fn main() -> i32 { return 42; }
`,
            false,
            true,
        );
        const stderr = result.stderr;
        assert.ok(
            result.status === 1 && stderr.includes("capacity must be a compile-time usize"),
            `${stderr}`,
        );
    },
    small_c_string_retains_borrow_from_one_sided_deferred_branch(context) {
        const ws = context.workspace();
        runText(
            context,
            ws,
            `
fn verify<const N: usize>(heap: &HeapAllocator) -> Result<bool, TextError> {
    const CAP: usize = N - 1;
    const owner_res = comptime if CAP <= 2 {
        const t = missing::<i32>();
        t
    } else {
        intrinsic.text.c_string_small(N, heap, "a")
    };
    const owner = try move owner_res;
    const equal = intrinsic.mem.slices_equal(intrinsic.text.c_bytes(&owner), b"a\\0");
    intrinsic.text.release(move owner);
    return Result.Ok(equal);
}

fn main() -> i32 {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    match verify::<comptime 6>(&heap) {
        Result.Ok(equal) => { if equal { return 42; } return 1; }
        Result.Err(_) => return 2,
    }
}
`,
            true,
        );
    },
};
