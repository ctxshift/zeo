import assert from "node:assert/strict";
import { chmodSync, statSync, unlinkSync } from "node:fs";
import { type Client, testCase, describe, writeSource } from "./harness.ts";
import {
    array,
    chunks,
    findMap,
    integer,
    isObject,
    lastOffset,
    mapOffset,
    required,
    string,
    stringMatches,
    offset as findOffset,
} from "./values.ts";

testCase("editing_and_tokens::map_err_mapper_resolves_to_its_function_definition", async (t) => {
    const client = await t.client();
    const uri = "untitled:map-err.zeo";
    const call = "fn main() -> i32 { _ = read().map_err(convert); return 0; }";
    const source = `fn convert(error: i32) -> u32 { return 2; }
fn read() -> Result<i32, i32> { return Result.Err(1); }
${call}
`;
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const definition = await client.request("textDocument/definition", {
        textDocument: { uri },
        position: { line: 2, character: findOffset(call, "convert") + 1 },
    });
    assert.deepEqual(definition.result.range.start, { line: 0, character: 3 }, describe(definition));
    await client.shutdown();
});

testCase(
    "editing_and_tokens::code_actions_preserve_compiler_applicability_and_snapshot_versions",
    async (t) => {
        const client = await t.client();
        const uri = "untitled:fixes.zeo";
        for (const [version, text, preferred, replacement] of [
            [1, "fn main()->i32 { return 42 }", true, ";"],
            [2, "fn main()->i32 { const value=42; return vlaue; }", false, "value"],
        ] as const) {
            if (version === 1) {
                client.notify("textDocument/didOpen", { textDocument: { uri, version, text } });
            } else {
                client.notify("textDocument/didChange", {
                    textDocument: { uri, version },
                    contentChanges: [{ text }],
                });
            }
            const diagnostics = await client.diagnostics(uri, version);
            const response = await client.request("textDocument/codeAction", {
                textDocument: { uri },
                range: { start: { line: 0, character: 0 }, end: { line: 0, character: text.length } },
                context: { diagnostics },
            });
            const actions = array(response.result, describe(response));
            const action = required(actions.at(0), describe(response));
            assert.deepEqual(action.isPreferred, preferred);
            assert.deepEqual(action.edit.documentChanges[0].textDocument.version, version);
            assert.deepEqual(action.edit.documentChanges[0].edits[0].newText, replacement);
            assert.deepEqual(action.data.applicability, preferred ? "machine-applicable" : "maybe-incorrect");
            assert.ok(action?.["command"] === undefined);
            const unrelated = await client.request("textDocument/codeAction", {
                textDocument: { uri },
                range: { start: { line: 0, character: 0 }, end: { line: 0, character: text.length } },
                context: { diagnostics: [], only: ["source.fixAll"] },
            });
            assert.deepEqual(unrelated.result, []);
        }
        await client.shutdown();
    },
);

testCase(
    "editing_and_tokens::semantic_tokens_stay_in_loose_cpp_source_when_header_is_missing",
    async (t) => {
        const workspace = t.workspace("missing-cpp-header");
        const uri = workspace.uri("main.zeo");
        const source = `// src/app/main.zeo
cpp import math from "math.hpp";
fn main() -> i32 {
    unsafe {
        if math.answer() != 42 { return 1; }
    }
    return 0;
}
`;
        const client = await t.client();
        client.open(uri, source);
        await client.diagnostics(uri, 1);
        const response = await client.request("textDocument/semanticTokens/full", { textDocument: { uri } });
        const lines = source.split("\n");
        let line = 0;
        let column = 0;
        const tokens = [];
        for (const token of chunks(array(response.result?.data, describe(response)), 5)) {
            const delta = integer(token[0]);
            line += delta;
            column = delta === 0 ? column + integer(token[1]) : integer(token[1]);
            const width = integer(token[2]);
            const sourceLine = lines[line];
            assert.ok(
                sourceLine !== undefined && width > 0 && column + width <= sourceLine.length,
                `semantic token at ${line}:${column} with width ${width} is outside the document: ${describe(token)}`,
            );
            tokens.push([line, column, width, integer(token[3]), integer(token[4])]);
        }
        assert.deepEqual(tokens.find(([line, column]) => line === 2 && column === 3), [2, 3, 4, 5, 1]);
        await client.shutdown();
    },
);

testCase(
    "editing_and_tokens::semantic_tokens_preserve_scopes_generated_origins_and_invalidation",
    async (t) => {
        const client = await t.client();
        const uri = "untitled:tokens.zeo";
        const source =
            "// 💡\r\nstruct Seed { x:i32 } /* 💡 */ schema Fields=reflect.fields(Seed); comptime struct Made=reflect.record(Fields); fn main()->i32 { const value=Made { x:42 }; {const value=0; const ignore=value;} return value.x; }";
        client.open(uri, source);
        assert.deepEqual(await client.diagnostics(uri, 1), []);
        const response = await client.request("textDocument/semanticTokens/full", { textDocument: { uri } });
        const data = array(response.result.data, describe(response));
        let line = 0;
        let character = 0;
        const tokens = [];
        for (const token of chunks(data, 5)) {
            const delta = integer(token[0]);
            line += delta;
            character = delta === 0 ? character + integer(token[1]) : integer(token[1]);
            tokens.push([line, character, integer(token[2]), integer(token[3]), integer(token[4])]);
        }
        const body = required(source.split("\n").at(1));
        assert.ok(
            tokens.some(
                ([line, column, width, kind, modifiers]) =>
                    line === 1 &&
                    column === findOffset(body, "value=0") &&
                    width === 5 &&
                    kind === 6 &&
                    modifiers === 1,
            ),
            describe(tokens),
        );
        assert.ok(
            tokens.some(
                ([line, column, width, kind, modifiers]) =>
                    line === 1 &&
                    column === findOffset(body, "Made=") &&
                    width === 4 &&
                    kind === 2 &&
                    modifiers === 3,
            ),
            describe(tokens),
        );
        assert.ok(
            tokens.some(
                ([line, column, width, kind, modifiers]) =>
                    line === 1 &&
                    column === lastOffset(body, "x;") &&
                    width === 1 &&
                    kind === 7 &&
                    modifiers === 2,
            ),
            describe(tokens),
        );
        assert.ok(
            tokens.some(
                ([line, column, width, kind, modifiers]) =>
                    line === 1 &&
                    column === lastOffset(body, "value.x") &&
                    width === 5 &&
                    kind === 6 &&
                    modifiers === 0,
            ),
            describe(tokens),
        );
        client.notify("textDocument/didChange", {
            textDocument: { uri, version: 2 },
            contentChanges: [{ text: "fn main(" }],
        });
        const stale = await client.request("textDocument/semanticTokens/full", { textDocument: { uri } });
        assert.equal(stale.error.code, -32801);
        await client.diagnostics(uri, 2);
        assert.deepEqual(
            (await client.request("textDocument/semanticTokens/full", { textDocument: { uri } })).result.data,
            [],
        );
        await client.shutdown();
    },
);

testCase(
    "editing_and_tokens::references_and_rename_preserve_identity_versions_and_reject_unsafe_edits",
    async (t) => {
        const project = t.workspace("zeo lsp ü");
        const uri = project.uri("main.zeo");
        const helper = project.uri("helper/lib.zeo");
        const library = "pub fn answer() -> i32 { return 42; }";
        project.write("helper/lib.zeo", library);
        const source =
            "use helper as h; fn main() -> i32 { const value = h.answer(); { const value = 1; const inner = value; } return value; }";
        const client = await t.client();
        client.open(uri, source);
        client.notify("textDocument/didOpen", { textDocument: { uri: helper, version: 7, text: library } });
        await client.diagnostics(uri, 1);
        const params = {
            textDocument: { uri },
            position: { line: 0, character: lastOffset(source, "value;") },
            context: { includeDeclaration: true },
        };
        const references = await client.request("textDocument/references", params);
        assert.equal(array(references.result).length, 2, describe(references));
        const rename = { ...params, newName: "result" };
        let edit = await client.request("textDocument/rename", rename);
        assert.equal(edit.result.documentChanges[0].textDocument.version, 1, describe(edit));
        assert.equal(array(edit.result.documentChanges[0].edits).length, 2);
        rename.newName = "inner";
        assert.ok(isObject((await client.request("textDocument/rename", rename)).error));
        edit = await client.request("textDocument/rename", {
            textDocument: { uri },
            position: { line: 0, character: findOffset(source, "answer()") },
            newName: "response",
        });
        const changes = array(edit.result.documentChanges);
        assert.equal(changes.length, 2);
        assert.ok(changes.some((c) => c.textDocument.uri === helper && c.textDocument.version === 7));
        client.notify("textDocument/didChange", {
            textDocument: { uri, version: 2 },
            contentChanges: [{ text: "fn main() -> i32 { const value = unknown; return value; }" }],
        });
        await client.diagnostics(uri, 2);
        assert.ok(
            isObject(
                (
                    await client.request("textDocument/rename", {
                        textDocument: { uri },
                        position: { line: 0, character: 24 },
                        newName: "result",
                    })
                ).error,
            ),
        );
        await client.shutdown();
    },
);

testCase("editing_and_tokens::rename_rejects_builtin_types_and_implicit_import_paths", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write("helper/lib.zeo", "pub fn answer()->i32{return 42;}");
    const uri = project.uri("main.zeo");
    const client = await t.client();
    const source =
        "use helper; struct Item { value: i32 } fn main()->i32 { const item=Item { value: helper.answer() }; return item.value; }";
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    for (const [offset, name] of [
        [findOffset(source, "Item"), "bool"],
        [findOffset(source, "Item"), "u8"],
        [findOffset(source, "helper;"), "h"],
    ] as const) {
        const response = await client.request("textDocument/rename", {
            textDocument: { uri },
            position: { line: 0, character: offset },
            newName: name,
        });
        assert.ok(isObject(response.error), describe(response));
    }
    await client.shutdown();
});

testCase("editing_and_tokens::rename_rejects_read_only_and_unreported_disk_changes", async (t) => {
    const project = t.workspace("zeo lsp ü");
    const path = project.join("helper/lib.zeo");
    const library = "pub fn answer() -> i32 { return 42; }";
    project.write("helper/lib.zeo", library);
    const uri = project.uri("main.zeo");
    const source = "use helper; fn main() -> i32 { return helper.answer(); }";
    const params = {
        textDocument: { uri },
        position: { line: 0, character: findOffset(source, "answer()") },
        newName: "response",
    };
    const client = await t.client();
    client.open(uri, source);
    await client.diagnostics(uri, 1);
    const original = statSync(path).mode;
    chmodSync(path, original & ~0o222);
    try {
        const response = await client.request("textDocument/rename", params);
        assert.ok(isObject(response.error), describe(response));
    } finally {
        chmodSync(path, original);
    }
    project.write("another.zeo", "use helper; fn main() -> i32 { return helper.answer(); }");
    assert.ok(isObject((await client.request("textDocument/rename", params)).error));
    unlinkSync(project.join("another.zeo"));
    writeSource(
        path,
        `// changed
${library}`,
    );
    assert.equal((await client.request("textDocument/rename", params)).error.code, -32801);
    await client.shutdown();
});

testCase(
    "editing_and_tokens::completion_cancellation_and_newer_edits_do_not_return_stale_edits",
    async (t) => {
        const client = await t.client();
        const uri = "untitled:completion.zeo";
        const text = "fn main() -> i32 { const value = 42; return va; }";
        client.open(uri, text);
        await client.diagnostics(uri, 1);
        const params = {
            textDocument: { uri },
            position: { line: 0, character: findOffset(text, "va;") + 2 },
        };
        client.send({ jsonrpc: "2.0", id: 50, method: "textDocument/completion", params });
        client.notify("$/cancelRequest", { id: 50 });
        while (true) {
            const response = await client.receive();
            if (response.id === 50) {
                // A fast worker can reply before the following notification reaches the server.
                const items: unknown = response.result?.items;
                if (Array.isArray(items)) {
                    assert.ok(items.some((item) => item.label === "value"));
                } else {
                    assert.equal(response.error?.code, -32800);
                }
                break;
            }
        }
        client.send({ jsonrpc: "2.0", id: 51, method: "textDocument/completion", params });
        const edited = text.replaceAll("value", "valid");
        client.notify("textDocument/didChange", {
            textDocument: { uri, version: 2 },
            contentChanges: [{ text: edited }],
        });
        while (true) {
            const response = await client.receive();
            if (response.id === 51) {
                // A fast worker can reply before the following notification reaches the server.
                const items: unknown = response.result?.items;
                if (Array.isArray(items)) {
                    assert.ok(items.some((item) => item.label === "value"));
                } else {
                    assert.equal(response.error?.code, -32801);
                }
                break;
            }
        }
        const current = await client.request("textDocument/completion", params);
        const items = array(current.result.items);
        assert.ok(items.some((item) => item.label === "valid"));
        assert.ok(items.every((item) => item.label !== "value"));
        await client.shutdown();
    },
);

testCase(
    "editing_and_tokens::completion_uses_checker_scopes_import_visibility_and_member_types",
    async (t) => {
        const project = t.workspace("zeo lsp ü");
        project.write(
            "helper/lib.zeo",
            "pub fn answer() -> i32 { return 42; } private fn hidden() -> i32 { return 0; } pub fn identity<T>(value:T)->T {return move value;}",
        );
        const uri = project.uri("main.zeo");
        const client = await t.client();
        for (const [version, source, marker, expected, absent, detail] of [
            [1, "use helper as h; fn main() -> i32 { return h.an; }", "an;", "answer", "hidden", "i32"],
            [
                2,
                "fn main() -> i32 { const value = 1; { const value = true; const inner = va; } return value; }",
                "va;",
                "value",
                "inner",
                "bool",
            ],
            [
                3,
                "struct Item { count: i32 } fn main() -> i32 { const item = Item { count: 42 }; return item.co; }",
                "co;",
                "count",
                "main",
                "i32",
            ],
            [
                4,
                "struct Item { count: i32 } fn main() -> i32 { const item = Item { count: 42 }; return item.; }",
                "; }",
                "count",
                "main",
                "i32",
            ],
            [
                5,
                "fn identity<T>(value:T)->T {return move value;} fn main()->i32 {return id;}",
                "id;",
                "identity",
                "main",
                "generic fn",
            ],
            [6, "use helper as h; fn main()->i32 {return h.id;}", "id;", "identity", "hidden", "generic fn"],
        ] as const) {
            if (version === 1) {
                client.notify("textDocument/didOpen", { textDocument: { uri, version, text: source } });
            } else {
                client.notify("textDocument/didChange", {
                    textDocument: { uri, version },
                    contentChanges: [{ text: source }],
                });
            }
            await client.diagnostics(uri, version);
            const cursor = version === 4 ? lastOffset(source, marker) : findOffset(source, marker) + 2;
            const response = await client.request("textDocument/completion", {
                textDocument: { uri },
                position: { line: 0, character: cursor },
            });
            const items = array(response.result.items, describe(response));
            const item = required(
                items.find((item) => item.label === expected),
                describe(response),
            );
            assert.ok(string(item.detail).includes(detail), describe(response));
            assert.ok(!items.some((item) => item.label === absent), describe(response));
        }
        await client.shutdown();
    },
);

testCase("editing_and_tokens::qualified_enum_patterns_navigate_and_complete_unsaved_variants", async (t) => {
    const project = t.workspace("zeo lsp enum patterns");
    const library = "pub enum Value { Symbol(i32), String(i32), Empty }";
    project.write("values/lib.zeo", library);
    const uri = project.uri("main.zeo");
    const library_uri = project.uri("values/lib.zeo");
    const head = "use values as v;\nfn classify(value: v.Value) -> i32 {\n    return match value {\n";
    const arm = "        /* 😀 */ v . Value . Symbol(_) => 1,";
    const tail = "\n        _ => 0,\n    };\n}\nfn main() -> i32 { return classify(v.Value.Empty); }";
    const source = `${head}${arm}${tail}`;
    const position = (line: number, character: number) => ({
        textDocument: { uri },
        position: { line, character },
    });
    const column = (name: string) => arm.slice(0, findOffset(arm, name)).length;
    const start = column("Symbol");
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    for (const [name, detail] of [
        ["Value", "enum Value"],
        ["Symbol", "Value.Symbol(i32)"],
    ] as const) {
        const params = position(3, column(name) + 1);
        const hover = await client.request("textDocument/hover", params);
        assert.ok(
            stringMatches(hover.result.contents.value, (value) => value.includes(detail)),
            describe(hover),
        );
        const definition = await client.request("textDocument/definition", params);
        assert.deepEqual(definition.result.uri, library_uri, describe(definition));
        assert.deepEqual(
            definition.result.range.start,
            { line: 0, character: findOffset(library, name) },
            describe(definition),
        );
    }
    const expression = required(tail.split(/\r?\n/).at(-1));
    const constructor = await client.request(
        "textDocument/definition",
        position(7, findOffset(expression, "Empty") + 1),
    );
    assert.deepEqual(
        constructor.result.range.start,
        { line: 0, character: findOffset(library, "Empty") },
        describe(constructor),
    );
    const assert_completion = async (client: Client, typed: string, cursor: number, label: string) => {
        const response = await client.request("textDocument/completion", position(3, start + cursor));
        const items = array(response.result.items, describe(response));
        assert.equal(items.length, 1, describe(response));
        assert.deepEqual(items[0].label, label, describe(response));
        assert.deepEqual(
            items[0].textEdit,
            {
                range: {
                    start: { line: 3, character: start },
                    end: { line: 3, character: start + typed.length },
                },
                newText: label,
            },
            describe(response),
        );
    };
    await assert_completion(client, "Symbol", 2, "Symbol");
    const partial = source.replaceAll("Symbol(_)", "Symb(_)");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: partial }],
    });
    await assert_completion(client, "Symb", 2, "Symbol");
    assert.ok((await client.diagnostics(uri, 2)).length > 0);
    await assert_completion(client, "Symb", 4, "Symbol");
    project.write("values/lib.zeo", library.replaceAll("Symbol", "Symbolic"));
    await assert_completion(client, "Symb", 4, "Symbolic");
    client.notify("textDocument/didOpen", {
        textDocument: { uri: library_uri, version: 1, text: library.replaceAll("Symbol", "Symbiotic") },
    });
    await assert_completion(client, "Symb", 4, "Symbiotic");
    await client.shutdown();
});

testCase(
    "editing_and_tokens::result_map_err_completion_formats_error_payload_and_empty_mapper",
    async (t) => {
        const project = t.workspace("zeo lsp result completion");
        const uri = project.uri("main.zeo");
        const client = await t.client();
        for (const [version, error, receiver, mapper_argument] of [
            [1, "i32", "value", "i32"],
            [2, "void", "value", ""],
            [3, "i32", "probe()", "i32"],
        ] as const) {
            const source = `fn probe() -> Result<i32, ${error}> { return Result.Ok(1); } fn main() -> i32 { const value = probe(); const next = ${receiver}.map_; return 0; }`;
            if (version === 1) {
                client.notify("textDocument/didOpen", { textDocument: { uri, version, text: source } });
            } else {
                client.notify("textDocument/didChange", {
                    textDocument: { uri, version },
                    contentChanges: [{ text: source }],
                });
            }
            await client.diagnostics(uri, version);
            const cursor = findOffset(source, "map_;") + "map_".length;
            const response = await client.request("textDocument/completion", {
                textDocument: { uri },
                position: { line: 0, character: cursor },
            });
            const item = required(
                array(response.result.items).find((item) => item.label === "map_err"),
                describe(response),
            );
            assert.equal(item.kind, 3);
            assert.deepEqual(
                item.detail,
                `fn map_err(self, mapper: fn(${mapper_argument}) -> E) -> Result<i32, E>`,
            );
        }
        await client.shutdown();
    },
);

testCase("editing_and_tokens::enum_and_same_named_variant_navigate_to_distinct_declarations", async (t) => {
    const workspace = t.workspace("zeo lsp same named enum variant");
    const uri = workspace.uri("main.zeo");
    const source =
        "enum Color { Color, Blue }\nfn classify(v: Color) -> i32 {\nreturn match v { Color . Color => 1, Color.Blue => 0 };\n}\nfn main() -> i32 { return classify(Color.Color); }";
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    for (const [line, qualified] of [
        [2, "Color . Color"],
        [4, "Color.Color"],
    ] as const) {
        const text = required(source.split(/\r?\n/).at(line));
        const prefix = findOffset(text, qualified);
        const member = prefix + lastOffset(qualified, "Color");
        for (const [column, target, detail] of [
            [prefix, 5, "enum Color"],
            [member, 13, "Color.Color"],
        ] as const) {
            const params = { textDocument: { uri }, position: { line, character: column } };
            const hover = await client.request("textDocument/hover", params);
            assert.deepEqual(hover.result.contents.value, detail, describe(hover));
            const definition = await client.request("textDocument/definition", params);
            assert.deepEqual(definition.result.uri, uri, describe(definition));
            assert.deepEqual(
                definition.result.range.start,
                { line: 0, character: target },
                describe(definition),
            );
        }
    }
    await client.shutdown();
});

testCase("editing_and_tokens::completes_new_enum_arms_across_incomplete_overlays", async (t) => {
    const project = t.workspace("zeo lsp new enum arms");
    const library = "pub enum Value { Symbol, Empty }";
    project.write("values/lib.zeo", library);
    const uri = project.uri("main.zeo");
    const original =
        "use values as v;\nfn classify(a: v.Value) -> i32 {\n    return match a {\n        _ => 0,\n    };\n}\nfn main() -> i32 { return match v.Value.Empty { _ => 0 }; }";
    const client = await t.client();
    client.open(uri, original);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    for (const [version, line, arm, labels] of [
        [2, 3, "v.Value.", ["Empty", "Symbol"]],
        [3, 3, "v.Value.Sy", ["Symbol"]],
        [4, 6, "v.Value.", ["Empty", "Symbol"]],
        [5, 6, "v.Value.Sy", ["Symbol"]],
        [6, 3, "v.Value.Sy", ["Symbolic"]],
        [7, 3, "v.Value.Sy", ["System"]],
    ] as const) {
        if (version === 6) {
            project.write("values/lib.zeo", library.replaceAll("Symbol", "Symbolic"));
        }
        if (version === 7) {
            client.notify("textDocument/didOpen", {
                textDocument: {
                    uri: project.uri("values/lib.zeo"),
                    version: 1,
                    text: library.replaceAll("Symbol", "System"),
                },
            });
        }
        const source =
            line === 3
                ? original.replaceAll(
                      "        _ => 0,",
                      `        ${arm}
        _ => 0,`,
                  )
                : original.replaceAll("{ _ => 0 }; }", `{ ${arm} }; }`);
        client.notify("textDocument/didChange", {
            textDocument: { uri, version },
            contentChanges: [{ text: source }],
        });
        assert.ok((await client.diagnostics(uri, version)).length > 0);
        const row = required(source.split(/\r?\n/).at(line));
        const start = lastOffset(row, arm) + "v.Value.".length;
        const end = lastOffset(row, arm) + arm.length;
        const response = await client.request("textDocument/completion", {
            textDocument: { uri },
            position: { line, character: end },
        });
        const items = array(response.result.items);
        assert.deepEqual(
            items.map((item) => string(item.label)),
            labels,
            `edit ${describe(version)}: ${describe(response)}`,
        );
        for (const item of items) {
            assert.deepEqual(item.textEdit, {
                range: { start: { line, character: start }, end: { line, character: end } },
                newText: item.label,
            });
        }
    }
    await client.shutdown();
});

testCase(
    "editing_and_tokens::member_completion_handles_unfinished_statements_and_multiline_calls",
    async (t) => {
        const uri = "untitled:member-argument.zeo";
        const client = await t.client();
        for (const [version, expression] of [
            [1, "number(h.Se\n);"],
            [2, "number(h. Se\n);"],
            [3, "number(h.Se  \n);"],
            [4, "h. Se"],
            [5, "h.Se "],
            [6, "h.Se\t"],
        ] as const) {
            const source = `struct Holder { Selected: i32 }
fn number(n: i32) -> i32 { return n; }
fn main() -> i32 { const h = Holder { Selected: 1 }; return ${expression}
}`;
            if (version === 1) {
                client.notify("textDocument/didOpen", { textDocument: { uri, version, text: source } });
            } else {
                client.notify("textDocument/didChange", {
                    textDocument: { uri, version },
                    contentChanges: [{ text: source }],
                });
            }
            await client.diagnostics(uri, version);
            const start = lastOffset(required(source.split(/\r?\n/).at(2)), "Se");
            const response = await client.request("textDocument/completion", {
                textDocument: { uri },
                position: { line: 2, character: start + 2 },
            });
            const edit = response.result.items[0].textEdit;
            assert.deepEqual(
                edit,
                {
                    range: { start: { line: 2, character: start }, end: { line: 2, character: start + 2 } },
                    newText: "Selected",
                },
                describe(response),
            );
        }
        await client.shutdown();
    },
);

testCase(
    "editing_and_tokens::enum_arm_completion_preserves_commas_and_ignores_comments_and_strings",
    async (t) => {
        const uri = "untitled:arm-trivia.zeo";
        const client = await t.client();
        const original =
            "enum Value { Empty, Symbol }\nfn main() -> i32 { return match Value.Empty {\n    Value.Empty => 1,\n    _ => 0,\n}; }";
        client.open(uri, original);
        assert.deepEqual(await client.diagnostics(uri, 1), []);
        for (const [version, before, after, expected] of [
            [2, "Value.Empty => 1,", "Value.Sy,", "Symbol"],
            [3, "Value.Empty => 1,", "Value.Sy // TODO\n    Value.Empty => 1,", "Symbol"],
            [4, "_ => 0,", "_ => 0,\n    Value. // TODO.Sy", undefined],
            [5, "_ => 0,", "_ => 0,\n    Value. /* TODO.Sy */", undefined],
            [6, "Value.Empty => 1,", 'Value.Empty => { _ = "Value.Sy"; 1 },', undefined],
            [7, "Value.Empty => 1,", "Value.Sy /* note */\n    Value.Empty => 1,", "Symbol"],
            [8, "Value.Empty => 1,", "Value.Sy, /* first */ /* second */", "Symbol"],
        ] as const) {
            const source = original.replaceAll(before, after);
            client.notify("textDocument/didChange", {
                textDocument: { uri, version },
                contentChanges: [{ text: source }],
            });
            await client.diagnostics(uri, version);
            const [line, start] = required(
                findMap(Array.from(source.split(/\r?\n/).entries()), ([line, row]) => {
                    return line === 0 ? undefined : mapOffset(row, "Sy", (start) => [line, start]);
                }),
            );
            const response = await client.request("textDocument/completion", {
                textDocument: { uri },
                position: { line, character: start + 2 },
            });
            {
                const label = expected;
                if (label !== undefined) {
                    assert.deepEqual(
                        response.result.items[0].textEdit,
                        {
                            range: { start: { line, character: start }, end: { line, character: start + 2 } },
                            newText: label,
                        },
                        describe(response),
                    );
                } else {
                    assert.deepEqual(response.result.items, [], describe(response));
                }
            }
        }
        await client.shutdown();
    },
);
