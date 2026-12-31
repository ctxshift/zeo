import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, relative } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { type Client, type EditorTest, type Workspace, describe, repo, testCase } from "./harness.ts";
import { array, offset, lastOffset } from "./values.ts";

// captured_document_lookup_survives_directory_alias_removal covers direct snapshot lookup.
// cancelled_snapshot_stops_analysis_without_affecting_another_session covers the Rust session flag.

function position(text: string, offset: number) {
    assert.ok(offset >= 0, "missing source position");
    const lines = text.slice(0, offset).split("\n");
    return { line: lines.length - 1, character: lines.at(-1)!.length };
}

function at(uri: string, text: string, offset: number) {
    return { textDocument: { uri }, position: position(text, offset) };
}

async function definition(client: Client, uri: string, source: string, offset: number) {
    const response = await client.request("textDocument/definition", at(uri, source, offset));
    assert.ok(response.result, describe(response));
    return response.result;
}

async function hover(client: Client, uri: string, source: string, offset: number) {
    const response = await client.request("textDocument/hover", at(uri, source, offset));
    assert.equal(typeof response.result?.contents?.value, "string", describe(response));
    return response.result.contents.value as string;
}

function cliDiagnostics(t: EditorTest, path: string, output: string) {
    const result = t.compiler(["emit-c", path, "-o", output, "--diagnostic-format=json"]);
    assert.equal(result.status, 1, result.stderr);
    const report = JSON.parse(result.stderr);
    assert.ok(Array.isArray(report.diagnostics) && report.diagnostics.length > 0, result.stderr);
    return report.diagnostics;
}

function workspaceManifest(project: Workspace, targets: string, extra = "") {
    return project.write(
        "package.toml",
        [
            "manifest-version = 1",
            "[package]",
            "name = 'editor'",
            "version = '0.1.0'",
            "source-root = 'src'",
            targets,
            extra,
        ].join("\n"),
    );
}

function target(name: string, kind: string, module: string, options = "") {
    return "[targets." + name + "]\nkind = '" + kind + "'\nroot-module = '" + module + "'\n" + options;
}

async function symbols(client: Client, uri: string) {
    const response = await client.request("textDocument/documentSymbol", { textDocument: { uri } });
    return array(response.result, describe(response)).map((symbol) => {
        const name = symbol.name as string;
        return name.startsWith('"') ? (JSON.parse(name) as string) : name;
    });
}

function noBuildArtifacts(project: Workspace) {
    for (const file of ["build", ".zeo-cache", ".zeo-packages"]) {
        assert.ok(!existsSync(project.join(file)), file);
    }
}

async function witDefinition(client: Client, project: Workspace, source: string, name: string) {
    const uri = project.uri("src/app/main.zeo");
    const location = await definition(client, uri, source, offset(source, "wit." + name) + 4);
    let path: string;
    try {
        path = fileURLToPath(location.uri);
    } catch (error) {
        throw new Error("invalid generated WIT definition URI: " + describe(location), { cause: error });
    }
    assert.ok(path.endsWith("generated.zeo"), describe(location));
    const fromProject = relative(project.root, path);
    assert.ok(isAbsolute(fromProject) || fromProject.startsWith(".."), describe(location));
    const text = readFileSync(path, "utf8");
    const { start, end } = location.range;
    assert.equal(start.line, end.line, describe(location));
    const row = text.split(/\r?\n/)[start.line];
    assert.equal(row.slice(start.character, end.character), name, describe(location));
    return { path, text, range: location.range };
}

async function generatedWit(t: EditorTest, world: string, wit: string, source: string, names: string[]) {
    const project = t.workspace("wit-navigation");
    workspaceManifest(project, target("app", "component", "app", "world = '" + world + "'"));
    const uri = project.uri("src/app/main.zeo");
    project.write("wit/api.wit", wit);
    project.write("src/app/main.zeo", source);
    const client = await t.client({ rootUri: project.uri("") });
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const generatedFiles = new Set<string>();
    for (const name of names) {
        generatedFiles.add((await witDefinition(client, project, source, name)).path);
    }
    noBuildArtifacts(project);
    await client.shutdown();
    for (const path of generatedFiles) assert.ok(!existsSync(path), path);
}

testCase("analysis::generated_wit_import_is_navigable_without_writing_to_the_project", async (t) => {
    await generatedWit(
        t,
        "demo:api/hello@0.1.0",
        "package demo:api@0.1.0; world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }",
        "use wit; pub fn run(value: i32) -> i32 { return wit.add(value, 1); }",
        ["add"],
    );
});

testCase("analysis::generated_wit_record_and_interface_function_are_navigable", async (t) => {
    await generatedWit(
        t,
        "demo:shapes/app@0.1.0",
        "package demo:shapes@0.1.0; interface math { record pair { x: s32, y: s32 } add: func(value: pair) -> pair; } world app { import math; export run: func(value: s32) -> s32; }",
        "use wit; pub fn run(value: i32) -> i32 { const input = wit.MathPair { x: value, y: 1 }; const answer = wit.math_add(input); return answer.x + answer.y; }",
        ["MathPair", "math_add"],
    );
});

testCase("analysis::wit_import_rename_reports_the_stale_binding_and_refreshes_navigation", async (t) => {
    const project = t.workspace("wit-binding-diagnostics");
    const path = "src/app/main.zeo";
    const uri = project.uri(path);
    const wit =
        "package demo:api@0.1.0; world hello { import add: func(value: s32) -> s32; export run: func(value: s32) -> s32; }";
    const source = "use wit; pub fn run(value: i32) -> i32 { return wit.add(value); }";
    workspaceManifest(project, [
        target("a_zeo", "component", "app", "world = 'demo:api/hello@0.1.0'"),
        target("b_native", "component", "native", "world = 'demo:api/hello@0.1.0'\nwit-bindings = 'native'"),
        target("c_command", "component", "checks", "world = 'wasi:cli/command@0.3.0'"),
    ].join("\n"));
    project.write("wit/api.wit", wit);
    project.write(path, source);
    project.write("src/native/main.zeo", "pub fn run(value: i32) -> i32 { return value; }");
    project.write("src/checks/main.zeo", "fn main() -> i32 { return 0; }");
    const client = await t.client({ rootUri: project.uri("") });
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const original = await witDefinition(client, project, source, "add");

    project.write("wit/api.wit", wit.replace("import add:", "import sum:"));
    client.notify("workspace/didChangeWatchedFiles", {
        changes: [{ uri: project.uri("wit/api.wit"), type: 2 }],
    });
    const diagnostics = await client.diagnostics(uri, 1);
    assert.equal(diagnostics.length, 1, describe(diagnostics));
    const [binding] = diagnostics;
    assert.equal(binding.code, "E0201", describe(binding));
    assert.match(binding.message, /unknown function 'wit\.add'/);
    const call = offset(source, "wit.add");
    assert.deepEqual(binding.range, { start: position(source, call), end: position(source, call + "wit.add".length) });

    const updated = source.replace("wit.add", "wit.sum");
    client.change(uri, updated, 2);
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    const replacement = await witDefinition(client, project, updated, "sum");
    assert.notEqual(replacement.path, original.path);
    assert.equal(readFileSync(original.path, "utf8"), original.text);
    assert.equal(readFileSync(project.join(path), "utf8"), source);
    noBuildArtifacts(project);
    await client.shutdown();
});

testCase("analysis::generated_wit_definitions_are_isolated_and_refresh_after_wit_edits", async (t) => {
    const wit =
        "package demo:api@0.1.0; world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }";
    const source = "use wit; pub fn run(value: i32) -> i32 { return wit.add(value, 1); }";
    const first = t.workspace("wit-first");
    const second = t.workspace("wit-second");
    for (const project of [first, second]) {
        workspaceManifest(project, target("app", "component", "app", "world = 'demo:api/hello@0.1.0'"));
        project.write("wit/api.wit", wit);
        project.write("src/app/main.zeo", source);
    }
    const firstFiles = readdirSync(first.root, { recursive: true }).sort();
    const secondFiles = readdirSync(second.root, { recursive: true }).sort();
    const client = await t.client({
        workspaceFolders: [
            { uri: first.uri(""), name: "first" },
            { uri: second.uri(""), name: "second" },
        ],
    });
    const firstUri = first.uri("src/app/main.zeo");
    const secondUri = second.uri("src/app/main.zeo");
    client.open(firstUri, source);
    assert.deepEqual(await client.diagnostics(firstUri, 1), []);
    const original = await witDefinition(client, first, source, "add");
    const originalTime = statSync(original.path, { bigint: true }).mtimeNs;
    client.open(secondUri, source);
    assert.deepEqual(await client.diagnostics(secondUri, 1), []);
    const independent = await witDefinition(client, second, source, "add");
    assert.notEqual(independent.path, original.path);
    assert.equal(independent.text, original.text);

    const edit = async (text: string) => {
        first.write("wit/api.wit", text);
        client.notify("workspace/didChangeWatchedFiles", {
            changes: [{ uri: first.uri("wit/api.wit"), type: 2 }],
        });
        assert.deepEqual(await client.diagnostics(firstUri, 1), []);
        return witDefinition(client, first, source, "add");
    };
    assert.deepEqual(await edit("\n" + wit + "\n"), original);
    assert.equal(statSync(original.path, { bigint: true }).mtimeNs, originalTime);
    const changed = await edit(wit.replace("import add:", "import abs: func() -> s32; import add:"));
    assert.notEqual(changed.path, original.path);
    assert.notEqual(changed.path, independent.path);
    assert.match(changed.text, /\bpub fn abs\(\) -> i32\b/);
    assert.notDeepEqual(changed.range, original.range);
    const damagedText = changed.text.replace("pub fn abs()", "pub fn bad()");
    assert.notEqual(damagedText, changed.text);
    writeFileSync(changed.path, damagedText);
    const repaired = await witDefinition(client, first, source, "add");
    assert.notEqual(repaired.path, changed.path);
    assert.equal(readFileSync(changed.path, "utf8"), damagedText);
    assert.equal(repaired.text, changed.text);
    assert.deepEqual(repaired.range, changed.range);
    unlinkSync(repaired.path);
    const recovered = await witDefinition(client, first, source, "add");
    assert.notEqual(recovered.path, repaired.path);
    assert.equal(recovered.text, changed.text);
    assert.deepEqual(recovered.range, changed.range);
    assert.deepEqual(await witDefinition(client, first, source, "add"), recovered);
    const generatedUri = pathToFileURL(recovered.path).href;
    client.open(generatedUri, recovered.text);
    await client.diagnostics(generatedUri, 1);
    assert.deepEqual(await witDefinition(client, first, source, "add"), recovered);
    client.change(generatedUri, "\n" + recovered.text, 2);
    await client.diagnostics(generatedUri, 2);
    const withoutOverlay = await witDefinition(client, first, source, "add");
    assert.notEqual(withoutOverlay.path, recovered.path);
    assert.equal(withoutOverlay.text, recovered.text);
    assert.deepEqual(withoutOverlay.range, recovered.range);
    assert.equal(readFileSync(recovered.path, "utf8"), recovered.text);
    assert.deepEqual(await witDefinition(client, first, source, "add"), withoutOverlay);
    assert.equal(readFileSync(original.path, "utf8"), original.text);
    assert.deepEqual(await witDefinition(client, second, source, "add"), independent);
    assert.deepEqual(readdirSync(first.root, { recursive: true }).sort(), firstFiles);
    assert.deepEqual(readdirSync(second.root, { recursive: true }).sort(), secondFiles);
    await client.shutdown();
    for (const path of [
        original.path,
        independent.path,
        changed.path,
        repaired.path,
        recovered.path,
        withoutOverlay.path,
    ]) {
        assert.ok(!existsSync(path), path);
        assert.ok(!existsSync(dirname(path)), dirname(path));
    }
});

testCase("analysis::generated_wit_definitions_refuse_temporary_paths_in_another_workspace", async (t) => {
    const first = t.workspace("wit-owner");
    const second = t.workspace("wit-other-workspace");
    const wit =
        "package demo:api@0.1.0; world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }";
    const source = "use wit; pub fn run(value: i32) -> i32 { return wit.add(value, 1); }";
    workspaceManifest(first, target("app", "component", "app", "world = 'demo:api/hello@0.1.0'"));
    first.write("wit/api.wit", wit);
    first.write("src/app/main.zeo", source);
    second.write("temp/marker.txt", "keep");
    const owner = { uri: first.uri(""), name: "owner" };
    const other = { uri: second.uri(""), name: "other" };
    const uri = first.uri("src/app/main.zeo");
    const tempDirectory = second.join("temp");
    const params = at(uri, source, offset(source, "wit.add") + 4);

    const client = await t.client({ workspaceFolders: [owner, other] }, tempDirectory);
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const refused = await client.request("textDocument/definition", params);
    assert.equal(refused.error?.code, -32603, describe(refused));
    assert.deepEqual(readdirSync(tempDirectory), ["marker.txt"]);
    await client.shutdown();

    const added = await t.client({ workspaceFolders: [owner] }, tempDirectory);
    added.open(uri, source);
    assert.deepEqual(await added.diagnostics(uri, 1), []);
    const cached = await witDefinition(added, first, source, "add");
    assert.equal(relative(tempDirectory, dirname(dirname(cached.path))), "");
    const existing = readdirSync(tempDirectory).sort();
    assert.equal(existing.length, 2);
    added.notify("workspace/didChangeWorkspaceFolders", { event: { added: [other], removed: [] } });
    added.change(uri, source, 2);
    assert.deepEqual(await added.diagnostics(uri, 2), []);
    const stale = await added.request("textDocument/definition", params);
    assert.equal(stale.error?.code, -32603, describe(stale));
    assert.deepEqual(readdirSync(tempDirectory).sort(), existing);
    await added.shutdown();
    assert.deepEqual(readdirSync(tempDirectory), ["marker.txt"]);
});

testCase("analysis::analyzes_a_saved_file_without_native_tools_or_build_artifacts", async (t) => {
    const project = t.workspace("saved-analysis");
    const source = "fn main() -> i32 { return 42; }";
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    assert.deepEqual(await symbols(client, uri), ["main"]);
    assert.deepEqual(readdirSync(project.root), ["main.zeo"]);
    await client.shutdown();
});

testCase("analysis::analyzes_named_test_bodies_without_a_main_function", async (t) => {
    const project = t.workspace("named-tests");
    const cliProject = t.workspace("named-test-discovery");
    const manifest = workspaceManifest(cliProject, target("app", "executable", ""));
    const source = 'test "broken" { if 1 {} }\n';
    cliProject.write("src/main.zeo", source);
    project.write("main.zeo", source);
    const uri = project.uri("main.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    const condition = diagnostics.find(
        (item) => item.code === "E0301" && item.message.includes("expected bool"),
    );
    assert.ok(condition, describe(diagnostics));
    const start = offset(source, "if 1") + "if ".length;
    assert.deepEqual(condition.range, { start: position(source, start), end: position(source, start + 1) });
    const discovered = t.compiler(["test", manifest, "--list"], cliProject.root);
    assert.equal(discovered.status, 0, discovered.stderr);
    assert.match(discovered.stdout, /\bbroken\b/);
    client.change(uri, 'test "good" { }\n', 2);
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    await client.shutdown();
});

testCase("analysis::analyzes_named_tests_in_imported_modules", async (t) => {
    const project = t.workspace("imported-tests");
    const source = "use helper as h; fn main() -> i32 { return h.answer(); }";
    project.write("main.zeo", source);
    const library = "pub fn answer() -> i32 { return 42; }\n";
    project.write("helper/value.zeo", library + 'test "broken" { if 42 {} }');
    const uri = project.uri("main.zeo");
    const helper = project.uri("helper/value.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(helper, undefined);
    assert.match(describe(diagnostics), /expected bool/);
    client.open(helper, library + 'test "good" { }');
    assert.deepEqual(await client.diagnostics(helper, 1), []);
    await client.shutdown();
});

testCase("analysis::semantic_symbols_follow_imports_and_shadowed_local_bindings", async (t) => {
    const project = t.workspace("shadowed-bindings");
    const library = "pub fn answer() -> i32 { return 42; }";
    project.write("helper/lib.zeo", library);
    const source =
        "use helper as h; fn main() -> i32 { const value = h.answer(); { const value = 1; const inner = value; } return value; }";
    const uri = project.uri("main.zeo");
    project.write("main.zeo", source);
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const imported = await definition(client, uri, source, offset(source, "answer()"));
    assert.equal(imported.uri, project.uri("helper/lib.zeo"));
    assert.deepEqual(imported.range.start, position(library, offset(library, "answer")));
    const use = offset(source, "= value;") + 2;
    for (const [usage, declaration] of [
        [use, "value = 1"],
        [lastOffset(source, "value;"), "value = h"],
    ] as const) {
        const location = await definition(client, uri, source, usage);
        assert.equal(location.uri, uri);
        assert.deepEqual(location.range.start, position(source, offset(source, declaration)));
    }
    assert.equal(await hover(client, uri, source, use), "value: i32");
    await client.shutdown();
});

testCase("analysis::semantic_record_and_field_references_use_the_resolved_owner", async (t) => {
    const client = await t.client();
    const uri = "untitled:record-field.zeo";
    const source =
        "struct First { value: i32 } struct Second { value: i32 } fn main() -> i32 { const item = Second { value: 42 }; return item.value; }";
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const record = await definition(client, uri, source, offset(source, "= Second") + 2);
    assert.deepEqual(record.range.start, position(source, offset(source, "Second")));
    const use = lastOffset(source, "value;");
    const field = await definition(client, uri, source, use);
    assert.deepEqual(field.range.start, position(source, offset(source, "Second { value") + 9));
    const fieldHover = await hover(client, uri, source, use);
    assert.equal(fieldHover.replace(/^value: /, ""), "i32");
    await client.shutdown();
});

testCase(
    "analysis::semantic_generics_associated_items_and_generated_records_keep_source_origins",
    async (t) => {
        const project = t.workspace("generic-origins");
        const client = await t.client();
        const uri = project.uri("main.zeo");
        const source = readFileSync(join(repo, "examples/generics_comptime.zeo"), "utf8");
        project.write("main.zeo", source);
        client.open(uri, source);
        assert.deepEqual(await client.diagnostics(uri, 1), []);
        const missing: string[] = [];
        for (const [usage, skip, declaration, name] of [
            ["add::<i32>", 0, "fn add<", "add"],
            ["total(value)", 0, "comptime fn total(", "total"],
            ["= Packet", 2, "comptime struct Packet", "Packet"],
            ["Self.BONUS", 5, "const BONUS", "BONUS"],
            ["-> Self.Output", 8, "type Output", "Output"],
            ["Self.normalize(Self.read", 5, "fn normalize(value: Self.Output)", "normalize"],
        ] as const) {
            const response = await client.request(
                "textDocument/definition",
                at(uri, source, offset(source, usage) + skip),
            );
            const locations = Array.isArray(response.result) ? response.result : [response.result];
            const expected = position(source, offset(source, declaration) + offset(declaration, name));
            if (
                !locations.some(
                    (location) =>
                        location?.uri === uri &&
                        location.range?.start?.line === expected.line &&
                        location.range?.start?.character === expected.character,
                )
            ) {
                missing.push(usage + ": " + describe(response));
            }
        }
        await client.shutdown();
        assert.deepEqual(missing, [], "definitions missing the expected source origins");
    },
);

testCase("analysis::generated_fields_navigate_to_the_builder_in_the_correct_file", async (t) => {
    const project = t.workspace("generated-field");
    const client = await t.client();
    const uri = project.uri("main.zeo");
    const source =
        "struct Original { x: i32 } schema Fields = reflect.fields(Original); comptime struct Made = reflect.record(Fields); fn main() -> i32 { const value = Made { x: 42 }; return value.x; }";
    project.write("main.zeo", source);
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const location = await definition(client, uri, source, lastOffset(source, "x;"));
    assert.equal(location.uri, uri);
    assert.deepEqual(location.range.start, position(source, offset(source, "Made =")));
    await client.shutdown();
});

testCase("analysis::semantic_trivia_compound_fields_and_cross_file_generation", async (t) => {
    const project = t.workspace("cross-file-generation");
    const library =
        "pub fn value() -> i32 { return 42; } struct Original { x: i32 } pub schema Fields = reflect.fields(Original);";
    project.write("helper/lib.zeo", library);
    const source =
        "use helper as h; struct Array { values: [i32; 2] } comptime struct Made = reflect.record(h.Fields); fn main() -> i32 { const a = Array { values: [1, 2] }; const item = Made { x: h /* π */ . value() }; return item /* π */ . x + a . values[0]; }";
    const uri = project.uri("main.zeo");
    project.write("main.zeo", source);
    const client = await t.client();
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const value = await definition(client, uri, source, offset(source, "value()"));
    assert.equal(value.uri, project.uri("helper/lib.zeo"));
    const alias = await definition(client, uri, source, offset(source, "h /*"));
    assert.equal(alias.uri, uri);
    assert.deepEqual(alias.range.start, position(source, offset(source, "h;")));
    const field = await definition(client, uri, source, lastOffset(source, "x +"));
    assert.equal(field.uri, uri);
    assert.deepEqual(field.range.start, position(source, offset(source, "Made =")));
    assert.equal(await hover(client, uri, source, lastOffset(source, "values[")), "[i32; 2]");
    await client.shutdown();
});

function cliRange(text: string, span: { byte_start: number; byte_end: number }) {
    const bytes = Buffer.from(text);
    return {
        start: position(text, bytes.subarray(0, span.byte_start).toString("utf8").length),
        end: position(text, bytes.subarray(0, span.byte_end).toString("utf8").length),
    };
}

function asLsp(diagnostics: any[], source: string, editorUri?: string) {
    return diagnostics.map((diagnostic) => ({
        source: "zeo",
        code: diagnostic.code,
        severity: diagnostic.severity === "warning" ? 2 : 1,
        message: [diagnostic.message, ...array(diagnostic.notes)].join("\n"),
        range: cliRange(source, diagnostic.primary),
        relatedInformation: diagnostic.related.map((span: any) => ({
            message: span.label,
            location: { uri: editorUri ?? pathToFileURL(span.path).href, range: cliRange(source, span) },
        })),
    }));
}

testCase("analysis::saved_diagnostics_match_cli_and_unsaved_sibling_modules_use_frozen_text", async (t) => {
    const project = t.workspace("diagnostic-overlay");
    const source = "use helper; fn main() -> i32 { return helper.value(); }";
    const bad = "pub fn value() -> i32 { return true; }";
    const good = "pub fn value() -> i32 { return 42; }\nfn frozen() -> void {}";
    const latest = "pub fn value() -> i32 { return false; }\nfn updated() -> void {}";
    const differentDisk = "pub fn value() -> bool { return true; }";
    const path = project.write("main.zeo", source);
    project.write("helper/value.zeo", bad);
    const main = project.uri("main.zeo");
    const sibling = project.uri("helper/value.zeo");
    const output = project.join("unused.c");
    const cli = cliDiagnostics(t, path, output);
    const client = await t.client();
    const readBoth = async (version: number | undefined) => {
        const [importer, dependency] = await client.diagnosticsFor([
            { uri: main, version: 1 },
            { uri: sibling, version },
        ]);
        assert.deepEqual(importer, []);
        return dependency;
    };
    client.open(main, source);
    const saved = await readBoth(undefined);
    assert.deepEqual(saved, asLsp(cli, bad));
    client.open(sibling, good, 7);
    assert.deepEqual(await readBoth(7), []);
    const frozen = symbols(client, sibling);
    project.write("helper/value.zeo", differentDisk);
    assert.deepEqual(await frozen, ["value", "frozen"]);
    client.notify("workspace/didChangeWatchedFiles", { changes: [{ uri: sibling, type: 2 }] });
    assert.deepEqual(await readBoth(7), []);
    assert.equal(await hover(client, main, source, offset(source, "value()")), "fn value() -> i32");
    assert.deepEqual(await symbols(client, sibling), ["value", "frozen"]);
    client.change(sibling, latest, 8);
    assert.match(describe(await readBoth(8)), /expected i32, found bool/);
    assert.deepEqual(await symbols(client, sibling), ["value", "updated"]);
    assert.equal(await hover(client, main, source, offset(source, "value()")), "fn value() -> i32");
    client.close(sibling);
    assert.match(describe(await client.diagnostics(main, 1)), /expected i32, found bool/);
    assert.equal(readFileSync(project.join("helper/value.zeo"), "utf8"), differentDisk);
    assert.ok(!existsSync(output));
    await client.shutdown();
});

testCase("analysis::sessions_isolate_target_width_inputs_and_comptime_limits", async (t) => {
    const source =
        "use intrinsic; fn choose() -> i32 { if intrinsic.comptime.pointer_bits() != intrinsic.comptime.input.expected() { while true {} } return 42; } fn main() -> i32 { return intrinsic.comptime.eval(choose()); }";
    // The Rust library test also checks concurrent Session instances directly.
    const projects = [16, 64, 32].map((pointerBits) => {
        const project = t.workspace("comptime-project-" + pointerBits);
        project.write("main.zeo", source);
        project.write("expected.txt", pointerBits === 64 ? "64" : "16");
        return { pointerBits, root: project.uri(""), uri: project.uri("main.zeo") };
    });
    const client = await t.client({
        workspaceFolders: projects.map(({ root, pointerBits }) => ({ uri: root, name: String(pointerBits) })),
        initializationOptions: {
            projects: Object.fromEntries(
                projects.map(({ root, pointerBits }) => [
                    root,
                    {
                        pointerBits,
                        comptimeSteps: 100,
                        comptimeInputs: { expected: "expected.txt" },
                    },
                ]),
            ),
        },
    });
    for (const { uri } of projects) client.open(uri, source);
    const evaluated = await client.diagnosticsFor(projects.map(({ uri }) => ({ uri, version: 1 })));
    for (const [i, { pointerBits }] of projects.entries()) {
        if (pointerBits === 32) assert.match(describe(evaluated[i]), /limit/);
        else assert.deepEqual(evaluated[i], []);
    }
    const large = "fn main() -> i32 { const big: usize = 70000; return 42; }";
    for (const { uri } of [...projects].reverse()) client.change(uri, large, 2);
    const ranges = await client.diagnosticsFor(projects.map(({ uri }) => ({ uri, version: 2 })));
    for (const [i, { pointerBits }] of projects.entries()) {
        if (pointerBits === 16) assert.match(describe(ranges[i]), /outside usize range/);
        else assert.deepEqual(ranges[i], []);
    }
    await client.shutdown();
});

testCase("analysis::preserves_declarations_and_unsaved_membership_when_a_file_is_incomplete", async (t) => {
    const project = t.workspace("incomplete");
    const uri = project.uri("main.zeo");
    const extra = project.uri("extra.zeo");
    const source = "struct Item { value: i32 } fn available() -> i32 { return 42; } fn unfinished(";
    const client = await t.client({ rootUri: project.uri("") });
    client.open(uri, source);
    assert.ok((await client.diagnostics(uri, 1)).length > 0);
    const partial = await symbols(client, uri);
    for (const name of ["Item", "available"]) assert.ok(partial.includes(name), describe(partial));
    client.open(extra, "fn another() -> i32 { return true; }", 2);
    assert.ok((await client.diagnostics(extra, 2)).length > 0);
    assert.ok((await symbols(client, extra)).includes("another"));
    const workspaceSymbols = async () => {
        const response = await client.request("workspace/symbol", { query: "" });
        return array(response.result, describe(response));
    };
    const combined = await workspaceSymbols();
    for (const [name, owner] of [
        ["Item", uri],
        ["available", uri],
        ["another", extra],
    ]) {
        assert.ok(
            combined.some((symbol) => symbol.name === name && symbol.location?.uri === owner),
            describe(combined),
        );
    }
    client.close(extra);
    assert.deepEqual(await client.diagnostics(extra, undefined), []);
    const closed = await client.request("textDocument/documentSymbol", { textDocument: { uri: extra } });
    assert.ok(
        closed.result === null || closed.result?.length === 0 || closed.error?.code === -32602,
        describe(closed),
    );
    const remaining = await workspaceSymbols();
    assert.ok(!remaining.some((symbol) => symbol.name === "another"), describe(remaining));
    assert.ok(
        remaining.some((symbol) => symbol.name === "available" && symbol.location?.uri === uri),
        describe(remaining),
    );
    assert.deepEqual(readdirSync(project.root), []);
    await client.shutdown();
});

testCase("analysis::retains_resolved_signatures_when_a_function_body_has_errors", async (t) => {
    const source =
        "struct Item { value: i32 } fn valid(value: &Item) -> i32 { return value.value; } fn main() -> i32 { return true; }";
    const client = await t.client();
    const uri = "untitled:error-signature.zeo";
    client.open(uri, source);
    assert.match(describe(await client.diagnostics(uri, 1)), /expected i32, found bool/);
    assert.equal(await hover(client, uri, source, offset(source, "valid(")), "fn valid(value: &Item) -> i32");
    await client.shutdown();
});

testCase("analysis::integration_target_editor_reports_private_imports", async (t) => {
    const project = t.workspace("private-integration-import");
    workspaceManifest(
        project,
        target("app", "executable", "app") +
            "\n" +
            target("verify_api", "executable", "tests.api", "integration-test = true"),
    );
    project.write(
        "src/app/main.zeo",
        "pub fn open() -> i32 { return 42; }\nprivate fn hidden() -> i32 { return 7; }\nfn main() -> i32 { return 0; }\n",
    );
    const source = 'use app;\ntest "API" { if !(app.hidden() == 7) { return Result.Err(1); } }\n';
    const uri = project.uri("src/tests/api/main.zeo");
    project.write("src/tests/api/main.zeo", source);
    for (const options of [{}, { target: "verify_api" }]) {
        const client = await t.client({ rootUri: project.uri(""), initializationOptions: options });
        client.open(uri, source);
        const diagnostics = await client.diagnostics(uri, 1);
        client.change(uri, source.replace("hidden() == 7", "open() == 42"), 2);
        assert.deepEqual(await client.diagnostics(uri, 2), []);
        const hidden = diagnostics.find(
            (item) => item.code === "E0203" && item.message.includes("not visible"),
        );
        assert.ok(hidden, describe({ options, diagnostics }));
        const start = offset(source, "app.hidden");
        assert.deepEqual(hidden.range, {
            start: position(source, start),
            end: position(source, start + "app.hidden".length),
        });
        assert.ok(
            array(hidden.relatedInformation).some(
                (label) =>
                    label.location?.uri === project.uri("src/app/main.zeo") &&
                    label.message === "file-private function declared here",
            ),
            describe(hidden),
        );
        await client.shutdown();
    }
});

testCase("analysis::manifest_editor_checks_paired_test_files", async (t) => {
    const project = t.workspace("paired-editor-tests");
    workspaceManifest(project, target("app", "executable", "app"));
    project.write("src/app/main.zeo", "fn main() -> i32 { return 0; }");
    const uri = project.uri("src/app/main_test.zeo");
    const source = 'test "invalid expectation" { if 42 {} }';
    project.write("src/app/main_test.zeo", source);
    for (const options of [{}, { target: "app" }]) {
        const client = await t.client({ rootUri: project.uri(""), initializationOptions: options });
        client.open(uri, source);
        const diagnostics = await client.diagnostics(uri, 1);
        client.change(uri, 'test "valid expectation" { if true {} }', 2);
        assert.deepEqual(await client.diagnostics(uri, 2), []);
        const invalid = diagnostics.find(
            (item) => item.code === "E0301" && item.message.includes("expected bool, found"),
        );
        assert.ok(invalid, describe({ options, diagnostics }));
        const start = offset(source, "42");
        assert.deepEqual(invalid.range, {
            start: position(source, start),
            end: position(source, start + "42".length),
        });
        await client.shutdown();
    }
});

testCase("analysis::manifest_targets_are_explicit_and_analysis_does_not_run_build_steps", async (t) => {
    const project = t.workspace("manifest-targets");
    const targets = target("app", "executable", "app") + "\n" + target("lib", "static-library", "lib");
    const manifest = workspaceManifest(project, targets);
    const app = "fn main() -> i32 { return true; }";
    const api = "export C fn answer() -> i32 { return 42; }";
    const appUri = project.uri("src/app/main.zeo");
    const apiUri = project.uri("src/lib/api.zeo");
    const helperUri = project.uri("src/lib/new.zeo");
    project.write("src/app/main.zeo", app);
    project.write("src/lib/api.zeo", api);
    const appClient = await t.client({ rootUri: project.uri(""), initializationOptions: { target: "app" } });
    appClient.open(appUri, app);
    assert.match(describe(await appClient.diagnostics(appUri, 1)), /expected i32, found bool/);
    await appClient.shutdown();
    const unselected = t.compiler(["check", manifest], project.root);
    assert.equal(unselected.status, 1, unselected.stderr);
    assert.match(unselected.stderr, /target|expected i32, found bool/);

    const client = await t.client({ rootUri: project.uri(""), initializationOptions: { target: "lib" } });
    client.open(apiUri, api);
    assert.deepEqual(await client.diagnostics(apiUri, 1), []);
    client.open(helperUri, "fn helper() -> i32 { return 42; }", 10);
    const overlay = "export C fn answer() -> i32 { return helper(); }";
    client.change(apiUri, overlay, 9);
    assert.deepEqual(await client.diagnostics(apiUri, 9), []);
    assert.equal((await definition(client, apiUri, overlay, offset(overlay, "helper("))).uri, helperUri);
    workspaceManifest(
        project,
        targets,
        "[build-steps.generate]\ntool = 'must-not-execute'\ncache = false\noutputs.generated = 'output.zeo'\n",
    );
    client.notify("workspace/didChangeWatchedFiles", {
        changes: [{ uri: project.uri("package.toml"), type: 2 }],
    });
    assert.match(describe(await client.diagnostics(apiUri, 9)), /build step/);
    noBuildArtifacts(project);
    assert.ok(!existsSync(project.join("package.lock")));
    assert.ok(!existsSync(project.join("output.zeo")));
    assert.equal(readFileSync(project.join("src/lib/api.zeo"), "utf8"), api);
    await client.shutdown();
});

testCase("analysis::resolves_locked_dependencies_read_only_and_reports_missing_sources", async (t) => {
    const project = t.workspace("readonly-dependency");
    const manifest = workspaceManifest(
        project,
        target("app", "executable", ""),
        "[dependencies.dep]\npath = 'dependency'",
    );
    project.write(
        "dependency/package.toml",
        "manifest-version = 1\n[package]\nname = 'dependency'\nversion = '0.1.0'\nsource-root = '.'\n",
    );
    const source = "use dep; fn main() -> i32 { return dep.value(); }";
    const uri = project.uri("src/main.zeo");
    const dependencyUri = project.uri("dependency/value.zeo");
    project.write("src/main.zeo", source);
    const dependency = project.write("dependency/value.zeo", "pub fn value() -> i32 { return 42; }");
    const client = await t.client({ rootUri: project.uri("") });
    client.open(uri, source);
    assert.match(describe(await client.diagnostics(uri, 1)), /missing lockfile/);
    const lock = project.join("package.lock");
    assert.ok(!existsSync(lock));
    const result = t.compiler(["lock", manifest], project.root);
    assert.equal(result.status, 0, result.stderr);
    const original = readFileSync(lock);
    client.notify("workspace/didChangeWatchedFiles", {
        changes: [{ uri: project.uri("package.lock"), type: 1 }],
    });
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    client.open(dependencyUri, "pub fn value() -> i32 { return false; }", 5);
    assert.match(describe(await client.diagnostics(dependencyUri, 5)), /expected i32, found bool/);
    client.close(dependencyUri);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    unlinkSync(dependency);
    client.notify("workspace/didChangeWatchedFiles", { changes: [{ uri: dependencyUri, type: 3 }] });
    assert.ok((await client.diagnostics(uri, 1)).length > 0);
    assert.deepEqual(readFileSync(lock), original);
    noBuildArtifacts(project);
    await client.shutdown();
});

testCase("analysis::syntax_and_ownership_diagnostics_keep_cli_ranges_and_related_locations", async (t) => {
    const project = t.workspace("diagnostic-ranges");
    const client = await t.client();
    const uri = project.uri("unicode.zeo");
    const output = project.join("unused.c");
    const controls = [
        "// 💡\r\nfn first() -> i32 { return 1; }\r\nfn main(\r\n",
        "fn available() -> i32 { return 1; } /* unterminated",
        "resource struct Thing { value: i32 } fn main() -> i32 { const value = Thing { value: 1 }; return 0; }",
        "use intrinsic; resource struct Thing { value: i32 }\r\nfn main() -> i32 { const value = Thing { value: 1 }; intrinsic.ownership.leak(move value); return value.value; }",
        "fn bad() -> i32 { return false; } fn also_bad() -> bool { return 42; } fn main() -> i32 { return 0; }",
    ];
    const errors = [];
    for (const [i, source] of controls.entries()) {
        const path = project.write("unicode.zeo", source);
        const cli = cliDiagnostics(t, path, output);
        if (i === 0) client.open(uri, source);
        else client.change(uri, source, i + 1);
        try {
            assert.deepEqual(await client.diagnostics(uri, i + 1), asLsp(cli, source, uri));
            if (source.includes("return value.value;")) {
                assert.equal(cli.length, 1, describe(cli));
                const related = array(cli[0].related);
                assert.equal(related.length, 1, describe(cli));
                const start = offset(source, "value = Thing");
                assert.equal(related[0].label, "storage declared here", describe(related));
                assert.deepEqual(cliRange(source, related[0]), {
                    start: position(source, start),
                    end: position(source, start + "value".length),
                });
            }
        } catch (error) {
            errors.push(error);
        }
        if (source.endsWith("/* unterminated")) {
            try {
                const comment = cli.find((diagnostic: any) =>
                    diagnostic.message.includes("unterminated comment"),
                );
                assert.ok(
                    comment?.notes?.includes("Close this comment with */."),
                    "CLI is missing the unterminated-comment note: " + describe(cli),
                );
            } catch (error) {
                errors.push(error);
            }
        }
    }
    assert.ok(!existsSync(output));
    await client.shutdown();
    if (errors.length) throw new AggregateError(errors, "CLI and LSP diagnostics differ");
});

testCase(
    "analysis::target_membership_follows_overlaid_zeo_imports_without_loading_foreign_headers",
    async (t) => {
        const project = t.workspace("target-membership");
        workspaceManifest(project, target("app", "executable", "app"));
        const source = "fn main() -> i32 { return 0; }";
        const uri = project.uri("src/app/main.zeo");
        const nested = project.uri("src/shared/nested/main.zeo");
        project.write("src/app/main.zeo", source);
        project.write("src/shared/nested/main.zeo", "pub fn nested() -> i32 { return 42; }");
        const client = await t.client({ rootUri: project.uri("") });
        client.open(uri, source);
        assert.deepEqual(await client.diagnostics(uri, 1), []);
        const imports = "use shared.nested;\nfn main() -> i32 { return nested.nested(); }\n";
        client.change(uri, imports, 2);
        assert.deepEqual(await client.diagnostics(uri, 2), []);
        assert.equal((await definition(client, uri, imports, offset(imports, ".nested();") + 1)).uri, nested);
        const foreign =
            'cpp import cpp_api from "missing.hpp" { answer; }\n' +
            'c import c_api from "missing.h" { answer; }\n' +
            imports;
        client.change(uri, foreign, 3);
        const diagnostics = describe(await client.diagnostics(uri, 3));
        const navigation = await client.request(
            "textDocument/definition",
            at(uri, foreign, offset(foreign, ".nested();") + 1),
        );
        noBuildArtifacts(project);
        await client.shutdown();
        const errors = [];
        for (const header of [/missing\.hpp/, /missing\.h(?!pp)/]) {
            if (!header.test(diagnostics))
                errors.push(new Error("Missing header diagnostic " + header + ": " + diagnostics));
        }
        if (navigation.result?.uri !== nested) {
            // The Rust library exposes target membership directly. Its stdio
            // server cannot return this definition when the foreign load fails.
            errors.push(
                new Error(
                    "Missing nested module definition with unresolved foreign headers: " +
                        describe(navigation),
                ),
            );
        }
        if (errors.length)
            throw new AggregateError(errors, "overlaid target membership and foreign diagnostics");
    },
);

testCase("analysis::associated_references_select_only_the_member", async (t) => {
    const client = await t.client();
    const uri = t.workspace("associated-references").uri("main.zeo");
    const source = `interface Capacity {
    const N: usize = 8;
    type Output = i32;
    fn read(value: &Self) -> Self.Output;
}
fn take<'a, T: Capacity>(value: SmallCString<'a, T.N>) -> SmallCString<'a, T. /* N */ N> {
    return move value;
}
fn main() -> i32 { return 0; }`;
    client.open(uri, source);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const qualifier = offset(source, "T.N");
    const constant = position(source, offset(source, "N: usize"));
    for (const cursor of [qualifier, qualifier + 1, offset(source, "N */")]) {
        const response = await client.request("textDocument/definition", at(uri, source, cursor));
        assert.equal(response.error, undefined, describe(response));
        for (const location of [response.result].flat()) {
            assert.notDeepEqual(location?.range?.start, constant);
        }
    }
    for (const [name, declaration, usage] of [
        ["N", offset(source, "N: usize"), qualifier + 2],
        ["Output", offset(source, "Output ="), offset(source, "Self.Output") + 5],
    ] as const) {
        const location = (start: number) => ({
            uri,
            range: { start: position(source, start), end: position(source, start + name.length) },
        });
        for (const cursor of [declaration, usage]) {
            for (const includeDeclaration of [true, false]) {
                const response = await client.request("textDocument/references", {
                    ...at(uri, source, cursor),
                    context: { includeDeclaration },
                });
                const uses = name === "N" ? [usage, lastOffset(source, "N>")] : [usage];
                const expected = includeDeclaration ? [declaration, ...uses] : uses;
                assert.deepEqual(new Set(array(response.result)), new Set(expected.map(location)));
                assert.equal(response.result.length, expected.length);
            }
        }
    }
    await client.shutdown();
});
