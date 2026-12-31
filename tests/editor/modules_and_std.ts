import assert from "node:assert/strict";
import { readFileSync, renameSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { type Client, testCase, describe } from "./harness.ts";
import {
    CONSTANT_AND_TYPE,
    CYCLE_ENTRY_FMT,
    CYCLE_ENTRY_READER,
    FIELD_METHOD,
    FIELD_RECEIVERS,
    LOCAL_PATH,
    MEMBER_PATH,
    ORDINARY_MEM_PATH,
    SIBLING_PACKAGE_PATH,
    STATIC_FIELDS,
    STATIC_PATH,
    TYPE_OPERAND_PATH,
    formattingCycleFixture,
    formattingFixture,
    withoutCoreFmt,
} from "./fixtures.ts";
import {
    array,
    findMap,
    index,
    lastOffset,
    mapOffset,
    required,
    string,
    stringMatches,
    offset as findOffset,
} from "./values.ts";

testCase("modules_and_std::formatting_field_paths_resolve_without_a_speculative_cycle", async (t) => {
    const project = formattingCycleFixture(t);
    const main = "app/src/main.zeo";
    const uri = project.uri(main);
    const back = CYCLE_ENTRY_FMT;
    const forward = CYCLE_ENTRY_READER;
    project.write(main, back);
    const client = await t.client({ capabilities: {}, rootUri: project.uri("app/") });
    client.open(uri, back);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: forward }],
    });
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    await client.shutdown();
});

testCase(
    "modules_and_std::formatting_value_roots_and_explicit_aliases_navigate_to_their_declarations",
    async (t) => {
        const project = formattingFixture(t);
        project.write("app/src/model.zeo", STATIC_FIELDS);
        const module = "core/src/fmt/fmt.zeo";
        project.write(module, "pub const format_i64: i32 = 42; fn (");
        project.write("app/src/methods.zeo", FIELD_RECEIVERS);
        const main = "app/src/main.zeo";
        const uri = project.uri(main);
        const source =
            "use core; fn main() -> i32 { const field = &core.fmt.format_i64; return *field + core.fmt.format_i64.copied() + core.fmt.format_i64.borrowed(); }";
        project.write(main, source);
        const client = await t.client({ capabilities: {}, rootUri: project.uri("app/") });
        client.open(uri, source);
        assert.deepEqual(await client.diagnostics(uri, 1), []);
        const definition = async (client: Client, text: string, name: string, file: string) => {
            const offset = lastOffset(text, name) + 1;
            const result = await client.request("textDocument/definition", {
                textDocument: { uri },
                position: { line: 0, character: offset },
            });
            assert.deepEqual(result.result.uri, project.uri(file), describe(result));
        };
        for (const method of ["copied", "borrowed"]) {
            await definition(client, source, method, "app/src/methods.zeo");
        }
        await definition(client, source, "core.fmt", "app/src/model.zeo");
        const borrowed = findOffset(source, "&core.fmt") + 1;
        const receiver = lastOffset(source, "core.fmt");
        for (const start of [borrowed, receiver]) {
            for (const [prefix, label] of [
                ["core.", "fmt"],
                ["core.fmt.", "format_i64"],
            ] as const) {
                const completion = await client.request("textDocument/completion", {
                    textDocument: { uri },
                    position: { line: 0, character: start + prefix.length },
                });
                const items = array(completion.result.items);
                assert.ok(
                    items.some((item) => item.label === label && item.kind === 5),
                    describe(completion),
                );
                assert.ok(!items.some((item) => item.label === "mem"), describe(completion));
            }
        }
        project.write(module, CONSTANT_AND_TYPE);
        const alias =
            "use core; use core.fmt as formatting; fn main() -> i32 { return core.fmt.format_i64 + formatting.format_i64; }";
        client.notify("textDocument/didChange", {
            textDocument: { uri, version: 2 },
            contentChanges: [{ text: alias }],
        });
        assert.deepEqual(await client.diagnostics(uri, 2), []);
        await definition(client, alias, "core.fmt.format_i64", "app/src/model.zeo");
        await definition(client, alias, "format_i64", module);
        await client.shutdown();
    },
);

testCase("modules_and_std::formatting_discovery_uses_semantic_resolution_in_editor_overlays", async (t) => {
    const project = withoutCoreFmt(t);
    const main = "app/src/main.zeo";
    const uri = project.uri(main);
    project.write(main, MEMBER_PATH);
    const client = await t.client({ capabilities: {}, rootUri: project.uri("app/") });
    client.open(uri, MEMBER_PATH);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const update = async (client: Client, version: number, text: string) => {
        client.notify("textDocument/didChange", {
            textDocument: { uri, version },
            contentChanges: [{ text }],
        });
        return await client.diagnostics(uri, version);
    };
    for (const [version, source] of [
        [2, LOCAL_PATH],
        [3, STATIC_PATH],
        [4, ORDINARY_MEM_PATH],
    ] as const) {
        assert.deepEqual(await update(client, version, source), []);
    }
    let diagnostics = await update(client, 5, SIBLING_PACKAGE_PATH);
    assert.equal(diagnostics[0].code, "E0201", describe(diagnostics));
    assert.ok(
        stringMatches(diagnostics[0].message, (message) =>
            message.startsWith("unknown function 'core.fmt.write_i32'"),
        ),
        describe(diagnostics),
    );
    const explicit = "use core.fmt as formatting; fn main() -> i32 { return 0; }";
    diagnostics = await update(client, 6, explicit);
    assert.equal(diagnostics[0].code, "E0204", describe(diagnostics));
    assert.equal(diagnostics[0].message, "module 'core.fmt' not found", describe(diagnostics));
    assert.deepEqual(await update(client, 7, LOCAL_PATH), []);
    renameSync(project.join("core/fmt"), project.join("core/src/fmt"));
    assert.deepEqual(await update(client, 8, TYPE_OPERAND_PATH), []);
    project.write("core/src/fmt/fmt.zeo", "fn (");
    for (const [version, source] of [
        [9, ORDINARY_MEM_PATH],
        [10, FIELD_METHOD],
    ] as const) {
        assert.deepEqual(await update(client, version, source), []);
    }
    assert.deepEqual(readFileSync(project.join(main), "utf8"), MEMBER_PATH);
    await client.shutdown();
});

testCase("modules_and_std::formatting_navigation_uses_package_modules", async (t) => {
    const project = formattingFixture(t);
    const main = "app/src/main.zeo";
    const uri = project.uri(main);
    const root = "use std; fn main() -> i32 { if std.fmt.format_i64(40) == 42 { return 0; } return 1; }";
    project.write(main, root);
    const client = await t.client({ capabilities: {}, rootUri: project.uri("app/") });
    client.open(uri, root);
    const explicit = root
        .replaceAll("use std;", "use std.fmt as hosted;")
        .replaceAll("std.fmt.format_i64", "hosted.format_i64");
    for (const [version, source] of [
        [1, root],
        [2, explicit],
    ] as const) {
        if (version === 2) {
            client.notify("textDocument/didChange", {
                textDocument: { uri, version },
                contentChanges: [{ text: source }],
            });
        }
        assert.deepEqual(await client.diagnostics(uri, version), []);
        const offset = findOffset(source, "format_i64");
        const params = { textDocument: { uri }, position: { line: 0, character: offset + 2 } };
        const definition = await client.request("textDocument/definition", params);
        assert.deepEqual(definition.result.uri, project.uri("std/src/fmt/fmt.zeo"), describe(definition));
        const hover = await client.request("textDocument/hover", params);
        assert.ok(
            (hover.result.contents.value ?? "").includes("format_i64(value: i64) -> i64"),
            describe(hover),
        );
    }
    const legacy = 'use intrinsic; fn main() -> i32 { _ = intrinsic.fmt.parse_i64_slice(b"42"); return 0; }';
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 3 },
        contentChanges: [{ text: legacy }],
    });
    const diagnostics = await client.diagnostics(uri, 3);
    assert.ok(
        describe(diagnostics).includes("unknown function 'intrinsic.fmt.parse_i64_slice'"),
        describe(diagnostics),
    );
    const params = { textDocument: { uri }, position: { line: 0, character: findOffset(legacy, "fmt.") } };
    const completion = await client.request("textDocument/completion", params);
    assert.ok(
        array(completion.result.items).every((item) => item.label !== "fmt"),
        describe(completion),
    );
    await client.shutdown();
});

testCase("modules_and_std::core_module_same_file_navigation_and_call_help", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        `manifest-version = 1
[package]
name = 'zeo-core'
version = '0.1.0'
source-root = 'src'
namespace = 'core'
minimum-compiler-version = '${t.version}'
[targets.test_core]
kind = 'executable'
root-module = 'tests.core'
integration-test = true
`,
    );
    project.write(
        "src/testing/testing.zeo",
        "pub fn expect(value: bool) -> Result<void, i32> { if !value { return Result.Err(1); } return Result.Ok; }",
    );
    const source =
        "use core;\npub fn is_digit(byte: u8) -> bool { return byte >= b'0' && byte <= b'9'; }\ntest \"digit\" { try core.testing.expect(is_digit(b'7')); }\n";
    project.write("src/ascii/ascii.zeo", source);
    const uri = project.uri("src/ascii/ascii.zeo");
    const client = await t.client({ capabilities: {}, rootUri: project.uri("") });
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const call = {
        textDocument: { uri },
        position: { line: 2, character: findOffset(required(source.split(/\r?\n/).at(2)), "is_digit") + 2 },
    };
    const definition = await client.request("textDocument/definition", call);
    assert.deepEqual(definition.result.uri, uri, describe(definition));
    assert.equal(definition.result.range.start.line, 1);
    const expect_call = {
        textDocument: { uri },
        position: { line: 2, character: findOffset(required(source.split(/\r?\n/).at(2)), "expect") + 2 },
    };
    const expect_definition = await client.request("textDocument/definition", expect_call);
    assert.deepEqual(
        expect_definition.result.uri,
        project.uri("src/testing/testing.zeo"),
        describe(expect_definition),
    );
    const expect_hover = await client.request("textDocument/hover", expect_call);
    assert.ok(
        (expect_hover.result.contents.value ?? "").includes("fn expect(value: bool)"),
        describe(expect_hover),
    );
    const hover = await client.request("textDocument/hover", call);
    assert.ok((hover.result.contents.value ?? "").includes("is_digit(byte: u8) -> bool"), describe(hover));
    const declaration_hover = await client.request("textDocument/hover", {
        textDocument: { uri },
        position: { line: 1, character: 9 },
    });
    assert.ok(
        (declaration_hover.result.contents.value ?? "").includes("is_digit(byte: u8) -> bool"),
        describe(declaration_hover),
    );
    const parameter_hover = await client.request("textDocument/hover", {
        textDocument: { uri },
        position: { line: 1, character: 17 },
    });
    assert.ok((parameter_hover.result.contents.value ?? "").includes("byte: u8"), describe(parameter_hover));
    const signature = await client.request("textDocument/signatureHelp", {
        textDocument: { uri },
        position: { line: 2, character: findOffset(required(source.split(/\r?\n/).at(2)), "b'7'") },
    });
    assert.ok(
        (signature.result.signatures[0].label ?? "").includes("is_digit(byte: u8) -> bool"),
        describe(signature),
    );
    await client.shutdown();
});

testCase("modules_and_std::editor_requires_an_explicit_intrinsic_or_package_import", async (t) => {
    const project = t.workspace("zeo lsp ü");
    const uri = project.uri("main.zeo");
    const client = await t.client();
    const bare = 'fn main() -> i32 { const data = b"X"; if mem.len(data) == 1 { return 42; } return 0; }';
    client.open(uri, bare);
    let diagnostics = await client.diagnostics(uri, 1);
    assert.ok(describe(diagnostics).includes("unqualified intrinsic namespace 'mem'"), describe(diagnostics));
    const missing = "use std; fn main() -> i32 { return std.mem.size_of(i32); }";
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: missing }],
    });
    diagnostics = await client.diagnostics(uri, 2);
    assert.ok(describe(diagnostics).includes("zeo-std"), describe(diagnostics));
    const completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 0, character: findOffset(missing, "size_of") },
    });
    assert.ok(!array(completion.result.items).some((item) => item.label === "size_of"), describe(completion));
    const qualified =
        'use intrinsic as ops; fn main() -> i32 { const data = b"X"; if ops.mem.len(data) == 1 { return 42; } return 0; }';
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 3 },
        contentChanges: [{ text: qualified }],
    });
    assert.deepEqual(await client.diagnostics(uri, 3), []);
    await client.shutdown();
});

testCase("modules_and_std::package_namespace_navigation_and_completion_respect_visibility", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write("src/main.zeo", "use std; fn main() -> i32 { return std.testing.expect(); }");
    const dependency = t.workspace("zeo lsp ü");
    dependency.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'std'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.lib]\nkind = 'static-library'\nroot-module = ''\n",
    );
    dependency.write(
        "src/testing/testing.zeo",
        "pub fn expect() -> i32 { return 42; } private fn hidden() -> i32 { return 0; }",
    );
    project.write(
        "package.toml",
        `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies.std]
path = ${JSON.stringify(dependency.root)}
`,
    );
    const output = t.compiler(["lock", project.join("package.toml")]);
    assert.ok(output.status === 0, describe(output.stderr));
    const uri = project.uri("src/main.zeo");
    const client = await t.client();
    let source = "use std; fn main() -> i32 { return std.testing.expect(); }";
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const position = { line: 0, character: findOffset(source, "expect") + 2 };
    const params = { textDocument: { uri }, position };
    let definition = await client.request("textDocument/definition", params);
    assert.deepEqual(definition.result.uri, dependency.uri("src/testing/testing.zeo"), describe(definition));
    assert.equal(definition.result.range.start.character, 7);
    const hover = await client.request("textDocument/hover", params);
    assert.ok((hover.result.contents.value ?? "").includes("i32"), describe(hover));
    source = "use std; fn main() -> i32 { return std.testing.ex; }";
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: source }],
    });
    await client.diagnostics(uri, 2);
    const completion = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 0, character: findOffset(source, "ex;") + 2 },
    });
    const items = array(completion.result.items);
    assert.ok(
        items.some((item) => item.label === "expect"),
        describe(completion),
    );
    assert.ok(!items.some((item) => item.label === "hidden"), describe(completion));
    for (const [version, member] of [
        [3, "hidden"],
        [4, "missing"],
    ] as const) {
        const source = `use std; fn main() -> i32 { return std.testing.${member}(); }`;
        client.notify("textDocument/didChange", {
            textDocument: { uri, version },
            contentChanges: [{ text: source }],
        });
        const diagnostics = await client.diagnostics(uri, version);
        assert.ok(array(diagnostics).length > 0, describe(diagnostics));
        const definition = await client.request("textDocument/definition", {
            textDocument: { uri },
            position: { line: 0, character: findOffset(source, member) + 2 },
        });
        assert.ok(definition.result === null, describe(definition));
    }
    source = "use std; fn main() -> i32 { return std.testing.added(); }";
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 5 },
        contentChanges: [{ text: source }],
    });
    client.notify("textDocument/didOpen", {
        textDocument: {
            uri: dependency.uri("src/testing/testing.zeo"),
            version: 1,
            text: "pub fn expect() -> i32 { return 42; } private fn hidden() -> i32 { return 0; } pub fn added() -> i32 { return 1; }",
        },
    });
    assert.deepEqual(await client.diagnostics(uri, 5), []);
    definition = await client.request("textDocument/definition", {
        textDocument: { uri },
        position: { line: 0, character: findOffset(source, "added") + 2 },
    });
    assert.deepEqual(definition.result.uri, dependency.uri("src/testing/testing.zeo"), describe(definition));
    assert.equal(definition.result.range.start.character, 86);
    await client.shutdown();
});

testCase("modules_and_std::std_namespace_completion_and_intrinsic_navigation", async (t) => {
    const project = t.workspace("zeo lsp ü");
    const dependency = t.workspace("zeo lsp ü");
    dependency.write(
        "package.toml",
        `manifest-version = 1
[package]
name = 'zeo-std'
version = '0.1.0'
source-root = 'src'
namespace = 'std'
minimum-compiler-version = '${t.version}'
[targets.lib]
kind = 'static-library'
root-module = ''
`,
    );
    dependency.write("src/testing/testing.zeo", "pub fn expect() -> i32 { return 42; }");
    dependency.write("src/console/console.zeo", "pub fn print() -> i32 { return 0; }");
    project.write(
        "package.toml",
        `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies.std]
path = ${JSON.stringify(dependency.root)}
`,
    );
    const output = t.compiler(["lock", project.join("package.toml")]);
    assert.ok(output.status === 0, describe(output.stderr));
    const source =
        'use std; fn main() -> i32 { const data = b"X"; unsafe { const pointer = std.mem.raw_slice(data); } return 0; }';
    const uri = project.uri("src/main.zeo");
    project.write("src/main.zeo", source);
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const complete = async (client: Client, offset: number) => {
        return await client.request("textDocument/completion", {
            textDocument: { uri },
            position: { line: 0, character: offset },
        });
    };
    const root = await complete(client, findOffset(source, "std.mem") + 4);
    const root_items = array(root.result.items);
    for (const name of ["mem", "testing", "console"]) {
        assert.ok(
            root_items.some((item) => item.label === name),
            describe(root),
        );
    }
    const mem = await complete(client, findOffset(source, "raw_slice"));
    const raw = required(array(mem.result.items).find((item) => item.label === "raw_slice"));
    assert.equal(raw.detail, "unsafe fn raw_slice(source: Slice<T>) -> RawPointer");
    const request = async (client: Client, method: string, offset: number) => {
        return await client.request(method, {
            textDocument: { uri },
            position: { line: 0, character: offset },
        });
    };
    const packageDefinition = await request(
        client,
        "textDocument/definition",
        findOffset(source, "use std") + 5,
    );
    assert.deepEqual(
        packageDefinition.result.uri,
        dependency.uri("package.toml"),
        describe(packageDefinition),
    );
    const namespace = await request(client, "textDocument/definition", findOffset(source, "std.mem") + 5);
    const intrinsic = await request(client, "textDocument/definition", findOffset(source, "raw_slice") + 2);
    assert.deepEqual(
        namespace.result.uri,
        intrinsic.result.uri,
        `${describe(namespace)} ${describe(intrinsic)}`,
    );
    const reference = fileURLToPath(new URL(string(intrinsic.result.uri)));
    assert.ok(readFileSync(reference, "utf8").includes("fn raw_slice(source: Slice<T>)"));
    const hover = await request(client, "textDocument/hover", findOffset(source, "raw_slice") + 2);
    assert.equal(hover.result.contents.value, "unsafe fn raw_slice(source: Slice<T>) -> RawPointer");
    const module_source = "use std; fn main() -> i32 { return std.testing.expect(); }";
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: module_source }],
    });
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    const module = await request(client, "textDocument/definition", findOffset(module_source, "testing") + 2);
    assert.deepEqual(module.result.uri, dependency.uri("src/testing/testing.zeo"), describe(module));
    await client.shutdown();
});

testCase("modules_and_std::locked_registry_package_namespace_navigates_to_cached_source", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies.std]\nregistry = 'team'\npackage = 'std'\nversion = '1.0.0'\n",
    );
    project.write("src/main.zeo", "use std; fn main() -> i32 { return std.testing.expect(); }");
    project.write(
        "packages/team/std/1.0.0/package.toml",
        "manifest-version = 1\n[package]\nname = 'std'\nversion = '1.0.0'\nsource-root = 'src'\n",
    );
    project.write("packages/team/std/1.0.0/src/testing/testing.zeo", "pub fn expect() -> i32 { return 42; }");
    const cache = project.join("packages");
    const output = t.compiler(["lock", project.join("package.toml"), "--package-cache", cache]);
    assert.ok(output.status === 0, describe(output.stderr));
    const uri = project.uri("src/main.zeo");
    const client = await t.client({
        capabilities: {},
        rootUri: project.uri(""),
        initializationOptions: { packageCache: "packages" },
    });
    client.open(uri, "use std; fn main() -> i32 { return std.testing.expect(); }");
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const definition = await client.request("textDocument/definition", {
        textDocument: { uri },
        position: { line: 0, character: 51 },
    });
    assert.deepEqual(
        definition.result.uri,
        project.uri("packages/team/std/1.0.0/src/testing/testing.zeo"),
        describe(definition),
    );
    await client.shutdown();
});

testCase("modules_and_std::inherent_methods_consts_and_intrinsic_comptime_features", async (t) => {
    const project = t.workspace("zeo lsp ü");
    const source =
        "use intrinsic;\npub const MAGIC: i32 = 42;\nstruct Counter { value: i32 }\nimpl Counter {\n    fn make(value: i32) -> Counter { return Counter { value }; }\n    fn inc(self: &Self) -> i32 { return self.value + MAGIC; }\n}\nfn helper() -> i32 {\n    const c = Counter.make(1);\n    comptime if (intrinsic.comptime.is_wasm()) { return c.inc(); }\n    return c.inc();\n}\nfn main() -> i32 {\n    const a = helper();\n    const b = Counter.;\n    const p = intrinsic.os;\n    const w = intrinsic.comptime.is_;\n    return a;\n}\n";
    const uri = project.uri("main.zeo");
    project.write("main.zeo", source);
    const client = await t.client();
    client.open(uri, source);
    const assoc = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 14, character: 22 },
    });
    const assoc_items = array(assoc.result.items);
    assert.ok(
        assoc_items.some((item) => item.label === "make"),
        describe(assoc),
    );
    const os_root = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 15, character: 26 },
    });
    const os_items = array(os_root.result.items);
    assert.ok(
        os_items.some((item) => item.label === "os"),
        describe(os_root),
    );
    const comptime = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 16, character: 36 },
    });
    const comptime_items = array(comptime.result.items);
    assert.ok(
        ["is_wasm", "is_x86_64", "is_aarch64"].every((label) =>
            comptime_items.some((item) => item.label === label),
        ),
        describe(comptime),
    );
    const fixed = source
        .replaceAll("Counter.;", "Counter.make(0).value;")
        .replaceAll("intrinsic.os;", "intrinsic.mem.size_of(i32);")
        .replaceAll(
            "intrinsic.comptime.is_;",
            "intrinsic.comptime.is_x86_64() || intrinsic.comptime.is_aarch64();",
        );
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: fixed }],
    });
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    const inc_line = index(fixed.split(/\r?\n/).findIndex((line) => line.trim() === "return c.inc();"));
    const inc_col = findOffset(required(fixed.split(/\r?\n/).at(inc_line)), "inc()") + 1;
    const def = await client.request("textDocument/definition", {
        textDocument: { uri },
        position: { line: inc_line, character: inc_col },
    });
    assert.deepEqual(def.result.uri, uri, describe(def));
    assert.equal(def.result.range.start.line, 5, describe(def));
    const hover = await client.request("textDocument/hover", {
        textDocument: { uri },
        position: { line: inc_line, character: inc_col },
    });
    assert.ok((hover.result.contents.value ?? "").includes("-> i32"), describe(hover));
    const ct_line = required(fixed.split(/\r?\n/).at(16));
    for (const name of ["is_x86_64", "is_aarch64"]) {
        const ct_col = findOffset(ct_line, name) + 2;
        const ct_hover = await client.request("textDocument/hover", {
            textDocument: { uri },
            position: { line: 16, character: ct_col },
        });
        assert.ok((ct_hover.result.contents.value ?? "").includes(`${name}() -> bool`), describe(ct_hover));
    }
    const const_col = findOffset(required(fixed.split(/\r?\n/).at(14)), "Counter.make");
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 3 },
        contentChanges: [{ text: source.replaceAll("Counter.;", "MA;") }],
    });
    const ma_comp = await client.request("textDocument/completion", {
        textDocument: { uri },
        position: { line: 14, character: const_col + 2 },
    });
    assert.ok(
        array(ma_comp.result.items).some((item) => item.label === "MAGIC"),
        describe(ma_comp),
    );
    await client.shutdown();
});

testCase("modules_and_std::intrinsic_operations_have_editor_signatures", async (t) => {
    const project = t.workspace("zeo lsp intrinsic api");
    const uri = project.uri("main.zeo");
    const source = `use intrinsic;
fn main() -> i32 {
    var value: i32 = 0;
    unsafe { const shared = intrinsic.mem.raw_ref(&value);
        const exclusive = intrinsic.mem.raw_ref_mut(&mut value); }
    const lease = intrinsic.mem.lease(&value);
    unsafe {
        _ = intrinsic.mem.slice_from_raw(lease, intrinsic.mem.raw_null(), 0);
        const ptr = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref(&value));
        _ = intrinsic.mem.ref_from_raw(lease, ptr);
        _ = intrinsic.mem.borrow_raw(ptr);
    }
    unsafe {
        const mut_ptr = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref_mut(&mut value));
        _ = intrinsic.mem.borrow_raw_mut(mut_ptr);
        const mut_lease = intrinsic.mem.lease_mut(&mut value);
        _ = intrinsic.mem.mut_from_raw(move mut_lease, mut_ptr);
        _ = intrinsic.mem.borrow_slice_raw(mut_ptr, 1);
        _ = intrinsic.mem.borrow_slice_raw_mut(mut_ptr, 1);
        const mut_lease_slice = intrinsic.mem.lease_mut(&mut value);
        _ = intrinsic.mem.slice_mut_from_raw(move mut_lease_slice, mut_ptr, 1);
    }
    var arr: [i32; 2] = [1, 2];
    const s_arr = intrinsic.mem.slice_from_array(&arr);
    _ = intrinsic.mem.split_at(s_arr, 1);
    var m_arr = intrinsic.mem.slice_mut_from_array(&mut arr);
    _ = intrinsic.mem.slice_as_const(&m_arr);
    _ = intrinsic.mem.slice_as_mut(&mut m_arr);
    _ = intrinsic.mem.split_at_mut(move m_arr, 1);
    const exclusive_lease = intrinsic.mem.lease_mut(&mut value);
    _ = move exclusive_lease;
    const missing = intrinsic.ffi.callback_null(Callback<i32>);
    _ = missing;
    const address = intrinsic.mem.raw_null();
    if intrinsic.mem.raw_is_null(address) {
        unsafe { intrinsic.mem.raw_copy(address, address, 0); }
    }
    return value;
}
fn convert<'a>(allocator: &'a HeapAllocator, storage: &mut [u8; 8]) -> Result<SmallCString<'a, 8>, TextError> {
    const text = "hi";
    const bytes = try intrinsic.text.c_string_into(&mut *storage, text);
    const heap = try intrinsic.text.c_string_heap(allocator, text);
    intrinsic.text.release(move heap);
    return intrinsic.text.c_string_small(8, allocator, text);
}
`;
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    for (const [name, asset, detail] of [
        ["raw_ref", "std-mem.zeo", "&T"],
        ["raw_ref_mut", "std-mem.zeo", "&mut T"],
        ["lease", "std-mem.zeo", "Lease<'a>"],
        ["lease_mut", "std-mem.zeo", "LeaseMut<'a>"],
        [
            "slice_from_raw",
            "std-mem.zeo",
            "-> Slice<'a> | (lease: Lease<'a>, data: RawPtr<T>, len: usize) -> Slice<'a, T>",
        ],
        [
            "slice_mut_from_raw",
            "std-mem.zeo",
            "-> SliceMut<'a> | (lease: LeaseMut<'a>, data: RawPtr<T>, len: usize) -> SliceMut<'a, T>",
        ],
        ["borrow_slice_raw", "std-mem.zeo", "-> Slice | (data: RawPtr<T>, len: usize) -> Slice<T>"],
        ["borrow_slice_raw_mut", "std-mem.zeo", "-> SliceMut | (data: RawPtr<T>, len: usize) -> SliceMut<T>"],
        ["slice_from_array", "std-mem.zeo", "-> Slice<T>"],
        ["slice_mut_from_array", "std-mem.zeo", "-> SliceMut<T>"],
        ["slice_as_const", "std-mem.zeo", "-> Slice<T>"],
        ["slice_as_mut", "std-mem.zeo", "-> SliceMut<T>"],
        ["split_at", "std-mem.zeo", "-> (Slice<T>, Slice<T>)"],
        ["split_at_mut", "std-mem.zeo", "-> (SliceMut<T>, SliceMut<T>)"],
        ["borrow_raw", "std-mem.zeo", "-> &T"],
        ["borrow_raw_mut", "std-mem.zeo", "-> &mut T"],
        ["ref_from_raw", "std-mem.zeo", "-> &'a T"],
        ["mut_from_raw", "std-mem.zeo", "-> &'a mut T"],
        ["raw_null", "std-mem.zeo", "-> RawPointer"],
        ["callback_null", "std-ffi.zeo", "-> CallbackType"],
        ["raw_is_null", "std-mem.zeo", "-> bool"],
        ["raw_copy", "std-mem.zeo", "length: usize"],
        ["c_string_into", "std-text.zeo", "Result<Slice, TextError>"],
        ["c_string_heap", "std-text.zeo", "Result<CString, TextError>"],
        ["c_string_small", "std-text.zeo", "SmallCString<'a, N>"],
    ] as const) {
        const [line, found] = required(
            findMap(Array.from(source.split(/\r?\n/).entries()), ([line, text]) =>
                mapOffset(text, `${name}(`, (found) => [line, found]),
            ),
        );
        const params = { textDocument: { uri }, position: { line, character: found + name.length } };
        const completion = await client.request("textDocument/completion", params);
        assert.ok(
            array(completion.result.items).some(
                (item) => item.label === name && string(item.detail).includes(detail),
            ),
            describe(completion),
        );
        const nav = { textDocument: { uri }, position: { line, character: found + 1 } };
        const hover = await client.request("textDocument/hover", nav);
        assert.ok(string(hover.result.contents.value).includes(detail), describe(hover));
        const definition = await client.request("textDocument/definition", nav);
        assert.ok(string(definition.result.uri).endsWith(asset), describe(definition));
    }
    await client.shutdown();
});
