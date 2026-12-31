import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { CoverageSkip, type EditorTest, testCase, describe, repo } from "./harness.ts";
import {
    array,
    arrayMatches,
    findMap,
    index,
    isObject,
    lastOffset,
    mapOffset,
    required,
    string,
    stringMatches,
    zip,
    offset as findOffset,
} from "./values.ts";

testCase("interop_navigation::cpp_owned_string_helpers_complete_and_keep_call_origins", async (t) => {
    const project = t.workspace("zeo-lsp-cpp-string");
    project.write("api.hpp", "#include <string>\nstd::string copy(std::string value);\n");
    const source = `cpp import api from "api.hpp" { copy; }
fn measure() -> Result<usize, api.CppError> {
    unsafe {
        const text = try api.copy("hello");
        defer api.destroy(move text);
        _ = text.len();
        _ = text.bytes();
        _ = api.CppString_bytes(&text);
        return Result.Ok(api.CppString_len(&text));
    }
}
fn main() -> i32 { return 0; }
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, []);
    for (const [line, needle, detail] of [
        [3, "copy", "fn copy(value: Text) -> Result<CppString, CppError>"],
        [5, ".len", "fn len(value: &CppString) -> usize"],
        [6, ".bytes", "fn bytes(value: &CppString) -> Slice"],
        [7, "CppString_bytes", "fn bytes(value: &CppString) -> Slice"],
        [8, "CppString_len", "fn len(value: &CppString) -> usize"],
    ] as const) {
        const character = findOffset(required(source.split(/\r?\n/).at(line)), needle) + 1;
        const position = { textDocument: { uri }, position: { line, character } };
        const definition = await client.request("textDocument/definition", position);
        assert.deepEqual(definition.result.uri, project.uri("api.hpp"), describe(definition));
        const hover = await client.request("textDocument/hover", position);
        assert.deepEqual(hover.result.contents.value, detail, describe(hover));
    }
    const character = findOffset(required(source.split(/\r?\n/).at(6)), "bytes");
    const completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 6, character },
    });
    for (const method of ["len", "bytes"]) {
        assert.ok(
            arrayMatches(completion.result.items, (items) => items.some((item) => item.label === method)),
            describe(completion),
        );
    }
    await client.shutdown();
});

testCase("interop_navigation::private_cpp_owner_fields_use_the_import_site_in_lsp_diagnostics", async (t) => {
    const project = t.workspace("zeo-lsp-cpp-private-field");
    project.write("api.hpp", "#include <string>\nstd::string make_string();\nstruct Owner {};\n");
    const source = `cpp import api from "api.hpp" { make_string; Owner { new; } }
fn string_raw(value: &api.CppString) -> RawPointer { return (*value).raw; }
fn owner_raw(value: &api.Owner) -> RawPointer { return (*value).raw; }
fn main() -> i32 { return 0; }
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    const rendered = describe(diagnostics);
    assert.ok(!rendered.includes(".cpp-generated.zeo"), describe(diagnostics));
    const items = array(diagnostics);
    assert.equal(items.length, 2, describe(diagnostics));
    for (const [diagnostic, line] of zip(items, [1, 2])) {
        assert.equal(diagnostic.code, "E0302", describe(diagnostic));
        assert.deepEqual(diagnostic.range.start.line, line, describe(diagnostic));
        const related = diagnostic.relatedInformation[0].location;
        assert.deepEqual(related.uri, uri, describe(diagnostic));
        assert.equal(related.range.start.line, 0, describe(diagnostic));
    }
    await client.shutdown();
});

testCase("interop_navigation::cpp_exception_policy_survives_lsp_overlays", async (t) => {
    const project = t.workspace("zeo-lsp-cpp-exceptions");
    project.write(
        "api.hpp",
        readFileSync(join(repo, "tests/interop/fixtures/cpp-exceptions/api.hpp"), "utf8"),
    );
    const source = `cpp import api from "api.hpp" {
    catch demo::ParseError as Parse;
    capture what;
    demo::fail;
}
fn main() -> i32 {
    unsafe {
        match api.fail(1) {
            Result.Ok(value) => { return value; }
            Result.Err(error) => {
                match error {
                    api.CppError.Parse(message) => { if message.truncated { return 1; } }
                    _ => {}
                }
            }
        }
    }
    return 0;
}
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    let diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, [], describe(diagnostics));
    const [mappingLine, mapping] = required(
        Array.from(source.split(/\r?\n/).entries()).find(([, text]) => text.includes("catch demo::")),
    );
    const header = readFileSync(join(repo, "tests/interop/fixtures/cpp-exceptions/api.hpp"), "utf8");
    const header_line = index(
        header.split(/\r?\n/).findIndex((line) => line.startsWith("struct ParseError")),
    );
    for (const character of [findOffset(mapping, "ParseError"), lastOffset(mapping, "Parse")]) {
        const params = { textDocument: { uri }, position: { line: mappingLine, character } };
        const definition = await client.request("textDocument/definition", params);
        assert.deepEqual(definition.result.uri, project.uri("api.hpp"), describe(definition));
        assert.deepEqual(definition.result.range.start.line, header_line, describe(definition));
        const hover = await client.request("textDocument/hover", params);
        assert.ok(
            stringMatches(
                hover.result.contents.value,
                (detail) => detail.includes("CppError.Parse") && detail.includes("demo::ParseError"),
            ),
            describe(hover),
        );
        const rename = await client.request("textDocument/prepareRename", params);
        assert.ok(isObject(rename.error), describe(rename));
    }
    const tokens = await client.request("textDocument/semanticTokens/full", { textDocument: { uri } });
    assert.ok(
        arrayMatches(tokens.result.data, (tokens) => tokens.length > 0),
        describe(tokens),
    );
    const incomplete = source.replaceAll("Parse(message)", "");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: incomplete }],
    });
    await client.diagnostics(uri, 2);
    const line = index(source.split(/\r?\n/).findIndex((line) => line.includes("api.CppError.Parse")));
    const column = findOffset(required(source.split(/\r?\n/).at(line)), "Parse");
    const completions = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line, character: column },
    });
    assert.ok(
        array(completions.result.items).some((item) => item.label === "Parse"),
        describe(completions),
    );
    const broken = source.replaceAll("demo::ParseError", "demo::Missing");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 3 },
        contentChanges: [{ text: broken }],
    });
    diagnostics = await client.diagnostics(uri, 3);
    const diagnostic = diagnostics[0];
    assert.equal(diagnostic.code, "E0205", describe(diagnostics));
    assert.deepEqual(diagnostic.range.start, { line: 1, character: 10 }, describe(diagnostics));
    assert.deepEqual(diagnostic.range.end, { line: 1, character: 23 }, describe(diagnostics));
    assert.ok(string(diagnostic.message).includes("demo::Missing"), describe(diagnostics));
    assert.ok(!describe(diagnostics).includes("zeo-cpp-exception-probe.cpp"), describe(diagnostics));
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 4 },
        contentChanges: [{ text: source }],
    });
    assert.deepEqual(await client.diagnostics(uri, 4), []);
    assert.deepEqual(readFileSync(project.join("main.zeo"), "utf8"), source);
    await client.shutdown();
});

testCase("interop_navigation::semantic_navigation_uses_current_buffers_and_real_definitions", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write("helper/value.zeo", "pub fn value() -> i32 { return 42; }");
    const uri = project.uri("main.zeo");
    const text = "use helper as h;\nfn main() -> i32 { return h.value(); }";
    const client = await t.client();
    client.open(uri, text);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const params = { textDocument: { uri }, position: { line: 1, character: 29 } };
    const hover = await client.request("textDocument/hover", params);
    assert.ok(string(hover.result.contents.value).includes("i32"), describe(hover));
    const definition = await client.request("textDocument/definition", params);
    assert.deepEqual(definition.result.uri, project.uri("helper/value.zeo"));
    assert.equal(definition.result.range.start.character, 7);
    let symbols = await client.request("workspace/symbol", { query: "value" });
    assert.equal(array(symbols.result).length, 1);
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: "fn retained() -> i32 { return 0; } fn main(" }],
    });
    const stale = await client.request("textDocument/hover", params);
    assert.equal(stale.error.code, -32801);
    await client.diagnostics(uri, 2);
    symbols = await client.request("textDocument/documentSymbol", { textDocument: { uri } });
    assert.ok(array(symbols.result).some((s) => s.name === "retained"));
    await client.shutdown();
});

testCase("interop_navigation::imported_cpp_call_navigates_to_header", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write("math.hpp", "namespace demo { int answer(int value) noexcept { return value + 1; } }\n");
    const source =
        'cpp import math from "math.hpp" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(41); } }\n';
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, [], describe(diagnostics));
    const definition = await client.request("textDocument/definition", {
        textDocument: { uri },
        position: { line: 1, character: 43 },
    });
    assert.deepEqual(definition.result.uri, project.uri("math.hpp"), describe(definition));
    assert.equal(definition.result.range.start.line, 0);
    const call = { textDocument: { uri }, position: { line: 1, character: 43 } };
    const hover = await client.request("textDocument/hover", call);
    assert.ok((hover.result.contents.value ?? "").includes("value: i32"), describe(hover));
    const completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: 43 },
    });
    assert.ok(
        array(completion.result.items).some(
            (item) => item.label === "answer" && (item.detail ?? "").includes("value: i32"),
        ),
        describe(completion),
    );
    await client.shutdown();
});

testCase("interop_navigation::imported_cpp_overloads_navigate_to_the_selected_declarations", async (t) => {
    const project = t.workspace("zeo lsp cpp overloads");
    project.write(
        "api.hpp",
        `int choose(double) noexcept;
int choose(int) noexcept;
struct Box {
    int at(int) noexcept;
    int at(int) const noexcept;
};
template<class T, int N> struct Sized {
    virtual T measure(double) const & noexcept = 0;
    virtual T measure(int) const & noexcept = 0;
};
`,
    );
    const source = `cpp import api from "api.hpp" { choose(int) as pick; Box { at(int) const as read; } Sized<int,-2> { measure(int) const; } }
fn main() -> i32 { unsafe { return api.pick(1); } }
fn read(box: &api.Box) -> i32 { unsafe { return api.Box_read(box, 1); } }
fn size(box: &api.Sized) -> i32 { unsafe { return api.measure(box, 1); } }
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, [], describe(diagnostics));
    for (const [line, name, header_line] of [
        [1, "pick", 1],
        [2, "Box_read", 4],
        [3, "measure", 8],
    ] as const) {
        const character = findOffset(required(source.split(/\r?\n/).at(line)), name);
        const definition = await client.request("textDocument/definition", {
            textDocument: { uri },
            position: { line, character },
        });
        assert.deepEqual(definition.result.uri, project.uri("api.hpp"), describe(definition));
        assert.deepEqual(definition.result.range.start.line, header_line, describe(definition));
    }
    await client.shutdown();
});

testCase("interop_navigation::imported_c_value_struct_completes_and_navigates_to_header", async (t) => {
    const project = t.workspace("zeo-lsp-c-value");
    project.write(
        "api.h",
        "typedef struct NativePoint { int x; int y; } NativePoint;\nNativePoint origin(void);\n",
    );
    const source = `c import api from "api.h" { origin; value NativePoint as Point; }
fn main() -> i32 { unsafe { const point: api.Point = api.origin(); return point.x; } }
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, []);
    for (const [line, name] of [
        [0, "NativePoint"],
        [1, "Point"],
    ] as const) {
        const character = findOffset(required(source.split(/\r?\n/).at(line)), name);
        const position = { textDocument: { uri }, position: { line, character } };
        const definition = await client.request("textDocument/definition", position);
        assert.deepEqual(definition.result.uri, project.uri("api.h"), describe(definition));
        assert.equal(definition.result.range.start.line, 0, describe(definition));
        const hover = await client.request("textDocument/hover", position);
        assert.ok((hover.result.contents.value ?? "").includes("struct Point"), describe(hover));
    }
    for (const [version, prefix, expected] of [
        [2, "Nat", "value NativePoint;"],
        [3, "value Nat", "NativePoint;"],
    ] as const) {
        const source = `c import api from "api.h" {
    ${prefix}
}
fn main() -> i32 { return 0; }
`;
        client.notify("textDocument/didChange", {
            textDocument: { uri, version },
            contentChanges: [{ text: source }],
        });
        await client.diagnostics(uri, version);
        const completion = await client.request("textDocument/completion", {
            textDocument: { uri },
            position: { line: 1, character: 4 + prefix.length },
        });
        const items = array(completion.result.items);
        assert.ok(
            items.some((item) => item.label === "NativePoint" && item.textEdit.newText === expected),
            describe(completion),
        );
    }
    const unfinished =
        'c import api from "api.h" {\n    value NativePoint as Point;\n    ori\n}\nfn main() -> i32 { return 0; }\n';
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 4 },
        contentChanges: [{ text: unfinished }],
    });
    await client.diagnostics(uri, 4);
    const completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 2, character: 7 },
    });
    assert.ok(
        array(completion.result.items).some(
            (item) => item.label === "origin" && item.detail === "fn origin() -> Point",
        ),
        describe(completion),
    );
    await client.shutdown();
});

testCase("interop_navigation::imported_c_call_uses_header_names_and_location", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write("math.h", "int answer(int measurement);\n");
    const source =
        'c import math from "math.h" { answer; }\nfn main() -> i32 { unsafe { return math.answer(41); } }\n';
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, [], describe(diagnostics));
    const call = { textDocument: { uri }, position: { line: 1, character: 43 } };
    const definition = await client.request("textDocument/definition", call);
    assert.deepEqual(definition.result.uri, project.uri("math.h"), describe(definition));
    const hover = await client.request("textDocument/hover", call);
    assert.ok((hover.result.contents.value ?? "").includes("measurement: i32"), describe(hover));
    const completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: 40 },
    });
    const items = array(completion.result.items);
    assert.deepEqual(
        items.map((item) => string(item.label)),
        ["answer"],
        describe(completion),
    );
    let selected = {
        textDocument: { uri },
        position: { line: 0, character: findOffset(source, "answer;") + 2 },
    };
    const selected_hover = await client.request("textDocument/hover", selected);
    assert.ok(
        (selected_hover.result.contents.value ?? "").includes("measurement: i32"),
        describe(selected_hover),
    );
    const selected_definition = await client.request("textDocument/definition", selected);
    assert.deepEqual(selected_definition.result.uri, project.uri("math.h"), describe(selected_definition));
    const renamed =
        'c import math from "math.h" { answer as compute; }\nfn main() -> i32 { unsafe { return math.compute(41); } }\n';
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: renamed }],
    });
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    selected = {
        textDocument: { uri },
        position: { line: 0, character: findOffset(renamed, "answer as") + 2 },
    };
    const renamed_definition = await client.request("textDocument/definition", selected);
    assert.deepEqual(renamed_definition.result.uri, project.uri("math.h"), describe(renamed_definition));
    await client.shutdown();
});

testCase("interop_navigation::c_import_list_completes_header_declarations", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        'manifest-version = 1\n[package]\nname = "c-editor-probe"\nversion = "0.1.0"\nsource-root = "src"\n[c]\ninclude-dirs = ["src/vendor"]\ndefines = { MAGIC_VALUE = "1" }\n[c.windows-x64]\ninclude-dirs = ["src/host"]\ndefines = { MAGIC_VALUE = "42" }\n[c.windows-arm64]\ninclude-dirs = ["src/host"]\ndefines = { MAGIC_VALUE = "42" }\n[c.linux-x64]\ninclude-dirs = ["src/host"]\ndefines = { MAGIC_VALUE = "42" }\n[c.linux-arm64]\ninclude-dirs = ["src/host"]\ndefines = { MAGIC_VALUE = "42" }\n[c.macos-arm64]\ninclude-dirs = ["src/host"]\ndefines = { MAGIC_VALUE = "42" }\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
    );
    const header =
        (process.arch === "x64" && ["win32", "linux"].includes(process.platform)) ||
        (process.arch === "arm64" && ["win32", "linux", "darwin"].includes(process.platform))
            ? "src/host/math.h"
            : "src/vendor/math.h";
    const magic = header === "src/host/math.h" ? "MAGIC_VALUE" : "42";
    project.write(
        header,
        "int answer(int value);\nint extra(int value);\nenum { SUCCESS = 1, FAILURE = -1 };\n#define MAGIC MAGIC_REPLACEMENT\n#define BAD(x) (x)\ntypedef void (*handler)(void *);\n#define NO_HANDLER ((handler)0)\n#define NO_CONTEXT ((void *)0)\n#define BUILTIN ((void *)(__UINTPTR_TYPE__)__builtin_LINE())\n#define BUILTIN_COLUMN ((void *)(__UINTPTR_TYPE__)__builtin_COLUMN())\n#define FUNCTION_SIZE ((void *)(__UINTPTR_TYPE__)sizeof(__func__))\n#define FUNCTION_EXTENSION_SIZE sizeof(__FUNCTION__)\n#define PRETTY_FUNCTION_SIZE sizeof(__PRETTY_FUNCTION__)\n#define FUNCSIG_SIZE sizeof(__FUNCSIG__)\nenum { LOC = 42 };\n#define LOC(x) (__LINE__ + (x))\n#define ENUM_ALIAS LOC\n#define DISCARD(x) 42\n#define STABLE DISCARD(__LINE__)\n".replaceAll(
            "MAGIC_REPLACEMENT",
            magic,
        ),
    );
    const uri = project.uri("src/app/main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    for (const [version, source, character, expected, insertion] of [
        [
            1,
            'c import math from "math.h" {\n    answer;\n    \n}\nfn main() -> i32 { return 0; }\n',
            4,
            "extra",
            "extra;",
        ],
        [
            2,
            'c import math from "math.h" {\n    answer;\n    ex\n}\nfn main() -> i32 { return 0; }\n',
            6,
            "extra",
            "extra;",
        ],
        [
            3,
            'c import math from "math.h" {\n    answer;\n    macro MA\n}\nfn main() -> i32 { return 0; }\n',
            12,
            "MAGIC",
            "MAGIC;",
        ],
    ] as const) {
        if (version === 1) {
            client.notify("textDocument/didOpen", { textDocument: { uri, version, text: source } });
        } else {
            client.notify("textDocument/didChange", {
                textDocument: { uri, version },
                contentChanges: [{ text: source }],
            });
        }
        const diagnostics = await client.diagnostics(uri, version);
        const result = await client.request("textDocument/completion", {
            textDocument: { uri },
            position: { line: 2, character },
        });
        const items = array(result.result.items);
        const item = required(
            items.find((item) => item.label === expected),
            describe(result),
        );
        assert.deepEqual(item.textEdit.newText, insertion);
        assert.deepEqual(
            item.detail,
            version === 3 ? "const MAGIC: i64 = 42" : "fn extra(value: i32) -> i32",
        );
        assert.ok(
            !items.some((item) => item.label === "answer" || item.label === "BAD" || item.label === "main"),
            describe(result),
        );
        if (version === 1) {
            for (const name of [
                "BUILTIN",
                "BUILTIN_COLUMN",
                "FUNCTION_SIZE",
                "FUNCTION_EXTENSION_SIZE",
                "PRETTY_FUNCTION_SIZE",
                "FUNCSIG_SIZE",
            ]) {
                assert.ok(!items.some((item) => item.label === name), describe(result));
            }
            for (const name of ["ENUM_ALIAS", "STABLE"]) {
                const candidate = required(
                    items.find((item) => item.label === name),
                    describe(result),
                );
                assert.deepEqual(candidate.detail, `const ${name}: i64 = 42`);
                assert.deepEqual(candidate.textEdit.newText, `macro ${name};`);
            }
            assert.equal(
                required(items.find((item) => item.label === "SUCCESS")).detail,
                "const SUCCESS: i32 = 1",
            );
            assert.equal(
                required(items.find((item) => item.label === "MAGIC")).textEdit.newText,
                "macro MAGIC;",
            );
            for (const [name, ty] of [
                ["NO_HANDLER", "Callback<RawPointer, void>"],
                ["NO_CONTEXT", "RawPointer"],
            ] as const) {
                const candidate = required(
                    items.find((item) => item.label === name),
                    describe(result),
                );
                assert.deepEqual(candidate.textEdit.newText, `macro ${name};`);
                assert.deepEqual(candidate.detail, `const ${name}: ${ty} = 0`);
            }
        }
    }
    const unfinished = 'c import math from "math.h" {\n    \n}\nfn main() -> i32 { return 0; }\n';
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 4 },
        contentChanges: [{ text: unfinished }],
    });
    let completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: 4 },
    });
    assert.ok(
        array(completion.result.items).some((item) => item.label === "answer"),
        describe(completion),
    );
    const constants = `c import math from "math.h" {
    answer;
    macro MAGIC;
    SUCCESS;
    macro NO_HANDLER as Missing;
    macro NO_CONTEXT;
}
fn main() -> i32 {
    _ = math.Missing;
    _ = math.NO_CONTEXT;
    return 0;
}
`;
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 5 },
        contentChanges: [{ text: constants }],
    });
    assert.deepEqual(await client.diagnostics(uri, 5), []);
    for (const [line, character, name, detail] of [
        [2, 12, "MAGIC", "const MAGIC: i64 = 42"],
        [3, 7, "SUCCESS", "const SUCCESS: i32 = 1"],
        [4, 13, "NO_HANDLER", "const Missing: Callback<RawPointer, void> = 0"],
        [4, 26, "Missing", "const Missing: Callback<RawPointer, void> = 0"],
        [5, 13, "NO_CONTEXT", "const NO_CONTEXT: RawPointer = 0"],
        [8, 14, "Missing", "const Missing: Callback<RawPointer, void> = 0"],
        [9, 14, "NO_CONTEXT", "const NO_CONTEXT: RawPointer = 0"],
    ] as const) {
        const params = { textDocument: { uri }, position: { line, character } };
        const hover = await client.request("textDocument/hover", params);
        assert.deepEqual(hover.result.contents.value, detail, `${describe(name)}: ${describe(hover)}`);
        const definition = await client.request("textDocument/definition", params);
        assert.deepEqual(
            definition.result.uri,
            project.uri(header),
            `${describe(name)}: ${describe(definition)}`,
        );
    }
    completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 8, character: 13 },
    });
    assert.ok(
        array(completion.result.items).some(
            (item) =>
                item.label === "Missing" && item.detail === "const Missing: Callback<RawPointer, void> = 0",
        ),
        describe(completion),
    );
    await client.shutdown();
});

testCase("interop_navigation::imported_cpp_method_shows_header_parameter_names", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        'manifest-version = 1\n[package]\nname = "cpp-editor-probe"\nversion = "0.1.0"\nsource-root = "src"\n[cpp]\ninclude-dirs = ["src/vendor"]\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
    );
    project.write(
        "src/vendor/counter.hpp",
        "namespace demo { struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int add(int amount) noexcept { value += amount; return value; } double updateEstimate(double mea) { return mea; } }; }\n",
    );
    const source =
        'cpp import counter from "counter.hpp";\nfn main() -> i32 { unsafe { match counter.Counter(40) { Result.Ok(owner) => { var value = move owner; defer counter.destroy(move value); match counter.updateEstimate(&mut value, 2.0) { Result.Ok(_) => {} Result.Err(_) => {} } return counter.add(&mut value, 2); } Result.Err(_) => { return 1; } } } }\n';
    project.write("src/app/main.zeo", source);
    const uri = project.uri("src/app/main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, [], describe(diagnostics));
    const value_column = findOffset(required(source.split(/\r?\n/).at(1)), "var value") + 4;
    const value_params = { textDocument: { uri }, position: { line: 1, character: value_column } };
    const value_hover = await client.request("textDocument/hover", value_params);
    assert.equal(value_hover.result.contents.value, "value: Counter", describe(value_hover));
    let column = findOffset(required(source.split(/\r?\n/).at(1)), "counter.add") + 9;
    const params = { textDocument: { uri }, position: { line: 1, character: column } };
    const definition = await client.request("textDocument/definition", params);
    assert.deepEqual(definition.result.uri, project.uri("src/vendor/counter.hpp"), describe(definition));
    let hover = await client.request("textDocument/hover", params);
    assert.ok((hover.result.contents.value ?? "").includes("amount: i32"), describe(hover));
    assert.ok(!(hover.result.contents.value ?? "").includes("@editable:"), describe(hover));
    column = findOffset(required(source.split(/\r?\n/).at(1)), "counter.updateEstimate") + 9;
    const update_params = { textDocument: { uri }, position: { line: 1, character: column } };
    hover = await client.request("textDocument/hover", update_params);
    assert.equal(
        hover.result.contents.value,
        "fn updateEstimate(self: &mut Counter, mea: f64) -> Result<f64, CppError>",
        describe(hover),
    );
    let completion = await client.request("textDocument/completion", update_params);
    assert.ok(
        array(completion.result.items).some(
            (item) =>
                item.label === "updateEstimate" &&
                item.detail === "fn updateEstimate(self: &mut Counter, mea: f64) -> Result<f64, CppError>",
        ),
        describe(completion),
    );
    let call_column =
        findOffset(required(source.split(/\r?\n/).at(1)), "updateEstimate(&mut value, 2.0") +
        "updateEstimate(&mut value, 2.0".length;
    let signature = await client.request("textDocument/signatureHelp", {
        textDocument: { uri },
        position: { line: 1, character: call_column },
    });
    assert.equal(
        signature.result.signatures[0].label,
        "fn updateEstimate(self: &mut Counter, mea: f64) -> Result<f64, CppError>",
        describe(signature),
    );
    for (const name of ["counter.Counter(", "counter.destroy("]) {
        const column = findOffset(required(source.split(/\r?\n/).at(1)), name) + 8;
        const params = { textDocument: { uri }, position: { line: 1, character: column } };
        const definition = await client.request("textDocument/definition", params);
        assert.deepEqual(definition.result.uri, project.uri("src/vendor/counter.hpp"), describe(definition));
        const hover = await client.request("textDocument/hover", params);
        const text = hover.result.contents.value ?? "";
        assert.ok(!text.includes("@editable:"), describe(hover));
        const label = (() => {
            if (name === "counter.Counter(") {
                assert.ok(
                    text.includes("fn Counter(initial: i32) -> Result<Counter, CppError>"),
                    describe(hover),
                );
                return "Counter";
            } else {
                assert.ok(text.includes("fn destroy(self: Counter) -> void"), describe(hover));
                return "destroy";
            }
        })();
        const completion = await client.request("textDocument/completion", params);
        assert.ok(
            array(completion.result.items).some(
                (item) => item.label === label && !(item.detail ?? "").includes("@editable:"),
            ),
            describe(completion),
        );
        assert.ok(
            !array(completion.result.items).some(
                (item) => item.label === "Counter_new" || item.label === "Counter_release",
            ),
            describe(completion),
        );
    }
    call_column = findOffset(required(source.split(/\r?\n/).at(1)), "Counter(40") + "Counter(40".length;
    signature = await client.request("textDocument/signatureHelp", {
        textDocument: { uri },
        position: { line: 1, character: call_column },
    });
    assert.equal(
        signature.result.signatures[0].label,
        "fn Counter(initial: i32) -> Result<Counter, CppError>",
        describe(signature),
    );
    completion = await client.request("textDocument/completion", params);
    assert.ok(
        array(completion.result.items).some(
            (item) => item.label === "add" && (item.detail ?? "").includes("amount: i32"),
        ),
        describe(completion),
    );
    let incomplete = source.replace("return counter.add", "counter.; return counter.add");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: incomplete }],
    });
    await client.diagnostics(uri, 2);
    column = findOffset(required(incomplete.split(/\r?\n/).at(1)), "counter.;") + "counter.".length;
    completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: column },
    });
    let items = array(completion.result.items);
    for (const name of ["Counter", "CppError", "destroy", "add", "updateEstimate"]) {
        assert.ok(
            items.some((item) => item.label === name),
            `missing ${describe(name)}: ${describe(completion)}`,
        );
    }
    assert.ok(!items.some((item) => item.label === "value" || item.label === "Result"), describe(completion));
    incomplete = source.replace("defer counter.destroy", "counter.\n defer counter.destroy");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 3 },
        contentChanges: [{ text: incomplete }],
    });
    await client.diagnostics(uri, 3);
    column = lastOffset(required(incomplete.split(/\r?\n/).at(1)), "counter.") + "counter.".length;
    completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: column },
    });
    items = array(completion.result.items);
    for (const name of ["Counter", "CppError", "destroy", "add", "updateEstimate"]) {
        assert.ok(
            items.some((item) => item.label === name),
            `missing ${describe(name)}: ${describe(completion)}`,
        );
    }
    incomplete = source.replace("defer counter.destroy", "counter.CppError.\n defer counter.destroy");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 4 },
        contentChanges: [{ text: incomplete }],
    });
    await client.diagnostics(uri, 4);
    column =
        lastOffset(required(incomplete.split(/\r?\n/).at(1)), "counter.CppError.") +
        "counter.CppError.".length;
    completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: column },
    });
    items = array(completion.result.items);
    for (const name of ["AllocationFailure", "StandardException", "UnknownException"]) {
        assert.ok(
            items.some((item) => item.label === name),
            `missing ${describe(name)}: ${describe(completion)}`,
        );
    }
    assert.ok(
        !items.some((item) => item.label === "Counter" || item.label === "destroy"),
        describe(completion),
    );
    incomplete = source.replace(
        "Result.Err(_) => { return 1; }",
        "Result.Err(error) => { match error { counter.CppError.\n } return 1; }",
    );
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 5 },
        contentChanges: [{ text: incomplete }],
    });
    await client.diagnostics(uri, 5);
    column =
        lastOffset(required(incomplete.split(/\r?\n/).at(1)), "counter.CppError.") +
        "counter.CppError.".length;
    completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 1, character: column },
    });
    items = array(completion.result.items);
    for (const name of ["AllocationFailure", "StandardException", "UnknownException"]) {
        assert.ok(
            items.some((item) => item.label === name),
            `missing ${describe(name)}: ${describe(completion)}`,
        );
    }
    await client.shutdown();
});

testCase(
    "interop_navigation::imported_cpp_implicit_members_keep_distinct_hovers_for_shared_header_origins",
    async (t) => {
        const project = t.workspace("zeo lsp shared");
        project.write("box.hpp", "namespace demo { struct Box { int value; }; }\n");
        const source =
            'cpp import api from "box.hpp" { demo::Box { new; value; } }\nfn main() -> i32 { unsafe { match api.Box() { Result.Ok(b) => { var item = move b; defer api.destroy(move item); api.set_value(&mut item, 7); return api.value(&item); } Result.Err(_) => { return 1; } } } }\n';
        project.write("main.zeo", source);
        const uri = project.uri("main.zeo");
        const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
        client.open(uri, source);
        const diagnostics = await client.diagnostics(uri, 1);
        assert.deepEqual(diagnostics, [], describe(diagnostics));
        for (const [needle, expected] of [
            ["api.Box()", "fn Box() -> Result<Box, CppError>"],
            ["api.destroy", "fn destroy(self: Box) -> void"],
            ["api.set_value", "fn set_value(self: &mut Box, value: i32) -> void"],
            ["api.value", "fn value(self: &Box) -> i32"],
        ] as const) {
            const character = findOffset(required(source.split(/\r?\n/).at(1)), needle) + 4;
            const params = { textDocument: { uri }, position: { line: 1, character } };
            const definition = await client.request("textDocument/definition", params);
            assert.deepEqual(
                definition.result.uri,
                project.uri("box.hpp"),
                `${describe(needle)}: ${describe(definition)}`,
            );
            const hover = await client.request("textDocument/hover", params);
            assert.deepEqual(
                hover.result.contents.value,
                expected,
                `${describe(needle)}: ${describe(hover)}`,
            );
        }
        await client.shutdown();
    },
);

testCase("interop_navigation::imported_cpp_value_signatures_navigate_to_the_header", async (t) => {
    const project = t.workspace("zeo lsp cpp value ABI");
    project.write(
        "api.hpp",
        `#include <string_view>
struct Context;
enum class Mode : unsigned short { Ready = 50000 };
struct Vec { float x, y; constexpr Vec(float x, float y): x(x), y(y) {} };
struct IO { int value; };
inline IO& get_io() noexcept { static IO io; return io; }
inline Context* get_context() noexcept { return nullptr; }
inline Vec translate(const Vec& point, Mode mode, const IO& io, std::string_view label, Context* context) noexcept { return point; }
`,
    );
    const source = `cpp import api from "api.hpp" {
    get_io;
    get_context;
    translate;
    IO as Settings { value; }
    value Vec as Point;
}
fn main() -> i32 {
    unsafe {
        const io = api.get_io();
        const point = api.Point { x: 1.0, y: 2.0 };
        const moved = api.translate(point, 50000, &io, "label", api.get_context());
        _ = moved;
    }
    return 0;
}
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, [], describe(diagnostics));
    for (const [name, header_line, expected] of [
        ["get_io", 5, ["-> Settings"]],
        ["get_context", 6, ["-> RawPointer"]],
        [
            "translate",
            7,
            ["point: Point", "mode: u16", "io: &Settings", "label: Text", "context: RawPointer", "-> Point"],
        ],
    ] as const) {
        const call = `api.${name}(`;
        const [line, character] = required(
            findMap(Array.from(source.split(/\r?\n/).entries()), ([line, text]) => {
                return mapOffset(text, call, (position) => [line, position + "api.".length]);
            }),
        );
        const position = { textDocument: { uri }, position: { line, character } };
        const definition = await client.request("textDocument/definition", position);
        assert.deepEqual(definition.result.uri, project.uri("api.hpp"), describe(definition));
        assert.deepEqual(definition.result.range.start.line, header_line);
        const hover = await client.request("textDocument/hover", position);
        const contents = hover.result.contents.value ?? "";
        for (const part of expected) {
            assert.ok(contents.includes(part), describe(hover));
        }
    }
    await client.shutdown();
});

testCase("interop_navigation::cpp_selection_names_and_aliases_navigate_to_header_declarations", async (t) => {
    const project = t.workspace("zeo lsp cpp selections");
    const header = `#pragma once
#define API_VERSION 3
namespace demo {
inline constexpr int limit = 8;
struct Point { int x; int y; };
int choose(double) noexcept;
int choose(int value) noexcept;
template <typename T> T identity(T value) noexcept { return value; }
struct Box {
  Box(int value);
  int operator()() const noexcept;
  int value;
  const Point& operator[](int) const noexcept;
};
}
`;
    project.write("api.hpp", header);
    const source = `cpp import api from "api.hpp" {
  macro API_VERSION as Version;
  demo::limit as Limit;
  value demo::Point as PointValue;
  demo::choose(int) as pick;
  demo::identity<double> as pick_double;
  demo::Box as BoxHandle {
    new(int) as create;
    operator()() const as read;
    value as field;
    operator[](int) const as at;
  }
}
fn main() -> i32 { return 0; }
`;
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.deepEqual(diagnostics, []);
    for (const [line, name, alias, header_line, detail] of [
        [1, "API_VERSION", "Version", 1, "const Version"],
        [2, "demo::limit", "Limit", 3, "const Limit"],
        [3, "demo::Point", "PointValue", 4, "struct PointValue"],
        [4, "demo::choose", "pick", 6, "fn pick(value: i32) -> i32"],
        [5, "demo::identity<double>", "pick_double", 7, "fn pick_double(value: f64) -> f64"],
        [6, "demo::Box", "BoxHandle", 8, "struct BoxHandle"],
        [7, "new", "create", 9, "fn create(value: i32)"],
        [8, "operator()", "read", 10, "fn read(self: &BoxHandle) -> i32"],
        [9, "value", "field", 11, "fn field(self: &BoxHandle) -> i32"],
        [10, "operator[]", "at;", 12, "fn at(self: &BoxHandle"],
    ] as const) {
        const text = required(source.split(/\r?\n/).at(line));
        for (const token of [name, alias]) {
            const character = findOffset(text, token) + Math.floor(token.length / 2);
            const params = { textDocument: { uri }, position: { line, character } };
            const hover = await client.request("textDocument/hover", params);
            assert.ok(
                (hover.result.contents.value ?? "").includes(detail),
                `${describe(token)}: ${describe(hover)}`,
            );
            const definition = await client.request("textDocument/definition", params);
            assert.deepEqual(
                definition.result.uri,
                project.uri("api.hpp"),
                `${describe(token)}: ${describe(definition)}`,
            );
            assert.deepEqual(
                definition.result.range.start.line,
                header_line,
                `${describe(token)}: ${describe(definition)}`,
            );
            const rename = await client.request("textDocument/prepareRename", params);
            assert.ok(isObject(rename.error), `${describe(token)}: ${describe(rename)}`);
        }
    }
    const tokens = await client.request("textDocument/semanticTokens/full", { textDocument: { uri } });
    assert.ok(
        arrayMatches(tokens.result.data, (tokens) => tokens.length > 0),
        describe(tokens),
    );
    await client.shutdown();
});

testCase(
    "interop_navigation::cpp_header_change_invalidates_editor_inspection_without_disk_cache",
    async (t) => {
        const project = t.workspace("zeo lsp cpp cache");
        project.write("api.hpp", '#include "detail.hpp"\n');
        project.write("detail.hpp", "int answer(int value) noexcept;\n");
        const source = 'cpp import api from "api.hpp" { answer; }\nfn main() -> i32 { return 0; }\n';
        project.write("main.zeo", source);
        const uri = project.uri("main.zeo");
        const client = await t.client();
        client.open(uri, source);
        const diagnostics = await client.diagnostics(uri, 1);
        assert.deepEqual(diagnostics, []);
        for (const [version, expected] of [
            [2, "i32"],
            [3, "f64"],
        ] as const) {
            if (version === 3) {
                project.write("detail.hpp", "\ndouble answer(double value) noexcept;\n");
            }
            if (version === 3) {
                client.notify("workspace/didChangeWatchedFiles", {
                    changes: [{ uri: project.uri("detail.hpp"), type: 2 }],
                });
            } else {
                client.notify("textDocument/didChange", {
                    textDocument: { uri, version },
                    contentChanges: [{ text: source }],
                });
            }
            assert.deepEqual(await client.diagnostics(uri, 2), []);
            const params = {
                textDocument: { uri },
                position: { line: 0, character: findOffset(source, "answer") },
            };
            const hover = await client.request("textDocument/hover", params);
            assert.deepEqual(
                hover.result.contents.value,
                `fn answer(value: ${expected}) -> ${expected}`,
                describe(hover),
            );
            const definition = await client.request("textDocument/definition", params);
            assert.deepEqual(definition.result.uri, project.uri("detail.hpp"), describe(definition));
            assert.deepEqual(
                definition.result.range.start.line,
                Number(expected === "f64"),
                describe(definition),
            );
            assert.ok(!existsSync(project.join(".zeo-cache")));
        }
        await client.shutdown();
    },
);

testCase(
    "interop_navigation::newly_available_cpp_header_refreshes_hover_with_or_without_a_watch_event",
    async (t) => {
        for (const [include, watched] of [
            ["opt.hpp", false],
            ["opt.hpp", true],
            ["existing/opt.hpp", false],
            ["existing/nested/opt.hpp", false],
            ["build/opt.hpp", false],
        ] as const) {
            await checkCppOptionalHeader(t, include, watched, undefined);
        }
    },
);

testCase("interop_navigation::cpp_optional_header_symlink_refreshes_when_its_target_appears", async (t) => {
    const external = t.workspace("zeo lsp external header");
    await checkCppOptionalHeader(t, "existing/opt.hpp", false, external.join("target.hpp"));
});

async function checkCppOptionalHeader(t: EditorTest, include: string, watched: boolean, linkTarget?: string) {
    const project = t.workspace("zeo lsp optional header");
    const nested = include === "existing/nested/opt.hpp";
    const define = nested ? '#define OPTIONAL_HEADER "' + include + '"\n' : "";
    const operand = nested ? "OPTIONAL_HEADER" : '"' + include + '"';
    project.write(
        "api.hpp",
        [
            '#include "exceptions.hpp"\n' + define + "#if __has_include(" + operand + ")",
            "#include " + operand,
            "#else",
            "int answer() noexcept;",
            "#endif",
            "",
        ].join("\n"),
    );
    const path = project.join(include);
    mkdirSync(dirname(path), { recursive: true });
    if (linkTarget) {
        try {
            symlinkSync(linkTarget, path, "file");
        } catch (error) {
            const code = (error as NodeJS.ErrnoException).code;
            if (code === "EACCES" || code === "EPERM") {
                throw new CoverageSkip("file symlink creation is unavailable: " + code);
            }
            throw error;
        }
    }
    project.write("exceptions.hpp", "#pragma once\n");
    const source = 'cpp import api from "api.hpp" { answer; }\nfn main() -> i32 { return 0; }\n';
    const uri = project.uri("main.zeo");
    project.write("main.zeo", source);
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const params = { textDocument: { uri }, position: { line: 0, character: findOffset(source, "answer") } };
    const before = await client.request("textDocument/hover", params);
    assert.equal(before.result?.contents?.value, "fn answer() -> i32", describe(before));

    writeFileSync(linkTarget ?? path, "double answer() noexcept;\n");
    if (watched) {
        client.notify("workspace/didChangeWatchedFiles", {
            changes: [{ uri: project.uri(include), type: 1 }],
        });
    } else {
        client.change(uri, source, 2);
    }
    assert.deepEqual(await client.diagnostics(uri, watched ? 1 : 2), []);
    const after = await client.request("textDocument/hover", params);
    assert.equal(
        after.result?.contents?.value,
        "fn answer() -> f64",
        include + ", watched=" + watched + ": " + describe(after),
    );
    assert.ok(!existsSync(project.join(".zeo-cache")));
    await client.shutdown();
}
