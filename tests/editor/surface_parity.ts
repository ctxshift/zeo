import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { type Client, type EditorTest, describe, repo, testCase } from "./harness.ts";
import { array, offset, string } from "./values.ts";

const assets = ["std-mem.zeo", "std-ffi.zeo", "std-text.zeo"];
const namespaces =
    "mem num arena region storage map text atomic cell sync env io fs os time net poll cpu thread cancel task view ffi ownership closure comptime test".split(
        " ",
    );
const contextual =
    "None Some Ok Err OutOfMemory schema portable inline local export repr transparent derive own c".split(
        " ",
    );

function read(relative: string) {
    return readFileSync(join(repo, relative), "utf8").replaceAll("\r\n", "\n");
}

function coreGuide(t: EditorTest): string {
    const guide = t.compiler(["guide", "core", "--format=json"]);
    assert.equal(guide.status, 0, guide.stderr);
    const report = JSON.parse(guide.stdout);
    assert.equal(report.topic, "core");
    return string(report.body).replaceAll("\r\n", "\n");
}

function listed(body: string, heading: string) {
    const line = body.split("\n").find((line) => line.startsWith(heading + ": "));
    assert.ok(line, "missing guide heading " + heading);
    return line.slice(heading.length + 2).split(", ");
}

function assetFromGuide(body: string, name: string) {
    const start = offset(body, "\n" + name + "\n") + name.length + 2;
    const lines = body.slice(start).trimEnd().split("\n");
    const next = lines.findIndex((line) => /^std-\w+\.zeo$/.test(line));
    return (next >= 0 ? lines.slice(0, next) : lines).join("\n").trimEnd();
}

function referenceOperations(t: EditorTest, text: string, asset: string) {
    const declarations = text
        .split("\n")
        .map((line) => line.trim())
        .filter((line) => line && !line.startsWith("//"));
    const prototypes: string[] = [];
    const names = declarations.map((line) => {
        const declaration = /^(?:unsafe )?fn (\w+)\((.*);$/.exec(line);
        assert.ok(declaration, "invalid reference declaration: " + line);
        const [, name, signature] = declaration;
        const overloads: string[] = [];
        let depth = 1;
        let start = 0;
        for (let i = 0; i < signature.length; i++) {
            if (signature[i] === "(") depth++;
            if (signature[i] === ")") depth--;
            assert.ok(depth >= 0, line);
            // A top-level alternative opens another full signature.
            if (depth === 0 && signature.startsWith(" | (", i)) {
                overloads.push(signature.slice(start, i));
                i += " | (".length - 1;
                start = i + 1;
                depth = 1;
            }
        }
        assert.equal(depth, 0, line);
        overloads.push(signature.slice(start));
        for (const overload of overloads) {
            const [first, ...parameterAlternatives] = overload.split(" | ");
            const parameters = parameterAlternatives.map((part, i) => ", alternative" + i + ": " + part);
            prototypes.push("extern C fn " + name + "(" + first + parameters.join("") + ";");
        }
        return name;
    });
    assert.equal(new Set(names).size, names.length, "exactly one declaration per operation");
    const workspace = t.workspace("intrinsic-reference");
    const path = workspace.write(asset, prototypes.join("\n") + "\n");
    const result = t.compiler(["fmt", path], workspace.root);
    assert.equal(result.status, 0, asset + ": " + result.stderr);
    return names;
}

async function completion(client: Client, uri: string, version: number, prefix: string) {
    const line = "fn main() -> i32 { _ = " + prefix + "; return 0; }";
    const text = "use intrinsic;\n" + line;
    if (version === 1) client.open(uri, text);
    else client.change(uri, text, version);
    await client.diagnostics(uri, version);
    const params = {
        textDocument: { uri },
        position: { line: 1, character: offset(line, prefix) + prefix.length },
    };
    const response = await client.request("textDocument/completion", params);
    return { items: array(response.result?.items, describe(response)), params };
}

testCase("surface_parity::intrinsic_reference_assets_match_the_compiler", async (t) => {
    const guide = coreGuide(t);
    const memory = read("assets/std-mem.zeo");
    assert.ok(!memory.includes("AllocationError"));
    for (const signature of [
        "unsafe fn slice_from_raw(lease: Lease<'a>, data: RawPointer, len: usize) -> Slice<'a> | (lease: Lease<'a>, data: RawPtr<T>, len: usize) -> Slice<'a, T>;",
        "unsafe fn slice_mut_from_raw(lease: LeaseMut<'a>, data: RawPointer, len: usize) -> SliceMut<'a> | (lease: LeaseMut<'a>, data: RawPtr<T>, len: usize) -> SliceMut<'a, T>;",
        "unsafe fn borrow_slice_raw(data: RawPointer, len: usize) -> Slice | (data: RawPtr<T>, len: usize) -> Slice<T>;",
        "unsafe fn borrow_slice_raw_mut(data: RawPointer, len: usize) -> SliceMut | (data: RawPtr<T>, len: usize) -> SliceMut<T>;",
    ]) {
        assert.ok(memory.includes(signature), signature);
    }
    const client = await t.client();
    const uri = "untitled:intrinsic-surface.zeo";
    let version = 0;
    const root = await completion(client, uri, ++version, "intrinsic.");
    assert.deepEqual(root.items.map((item) => item.label).sort(), [...namespaces].sort());
    for (const item of root.items) assert.ok(string(item.detail).trim(), describe(item));
    const comptime = [...guide.matchAll(/^  comptime fn (\w+)\(/gm)].map((match) => match[1]);
    assert.ok(comptime.includes("eval"));
    assert.equal(new Set(comptime).size, comptime.length);
    const properties = await completion(client, uri, ++version, "intrinsic.comptime.");
    assert.deepEqual(properties.items.map((item) => item.label).sort(), comptime.sort());
    for (const asset of assets) {
        const text = read("assets/" + asset).trimEnd();
        assert.equal(assetFromGuide(guide, asset), text, asset);
        const namespace = asset.slice(4, -4);
        const expected = referenceOperations(t, text, asset);
        const prefix = "intrinsic." + namespace + ".";
        const { items, params } = await completion(client, uri, ++version, prefix);
        assert.deepEqual(items.map((item) => item.label).sort(), expected.sort(), asset);
        const name = expected[0];
        await completion(client, uri, ++version, prefix + name);
        const location = await client.request("textDocument/definition", params);
        assert.equal(
            readFileSync(fileURLToPath(location.result?.uri), "utf8").replaceAll("\r\n", "\n").trimEnd(),
            text,
        );
    }
    await client.shutdown();
});

type Rule = { name?: string; match?: string };

function grammar(): Rule[] {
    return JSON.parse(read("editors/vscode/syntaxes/zeo.tmLanguage.json")).patterns;
}

function rule(patterns: Rule[], scope: string) {
    const matching = patterns.filter((pattern) => pattern.name === scope);
    assert.equal(matching.length, 1, scope);
    return string(matching[0].match);
}

function alternatives(pattern: string, suffix: string) {
    assert.ok(pattern.startsWith("\\b(?:") && pattern.endsWith(suffix), pattern);
    return pattern.slice(5, -suffix.length).split("|");
}

testCase("surface_parity::textmate_matches_the_compiler_vocabulary_exactly", (t) => {
    const guide = coreGuide(t);
    const patterns = grammar();
    const controls = [
        "keyword.control.zeo",
        "storage.modifier.zeo",
        "storage.type.zeo",
        "constant.language.zeo",
    ];
    const reserved = controls.flatMap((scope) => alternatives(rule(patterns, scope), ")\\b"));
    assert.deepEqual(new Set(reserved), new Set([...listed(guide, "Reserved keywords"), ...contextual]));
    const types = alternatives(rule(patterns, "support.type.zeo"), ")\\b");
    assert.deepEqual(new Set(types), new Set(listed(guide, "Built-in types")));
    const namespacePattern = rule(patterns, "support.other.namespace.zeo");
    assert.deepEqual(
        new Set(alternatives(namespacePattern, ")(?=\\s*\\.)")),
        new Set([...namespaces, "intrinsic", "std", "core", "reflect"]),
    );

    const operators = "keyword.operator.zeo";
    const punctuation = "punctuation.separator.zeo";
    assert.ok(
        patterns.findIndex((rule) => rule.name === operators) <
            patterns.findIndex((rule) => rule.name === punctuation),
    );
    const pattern = rule(patterns, operators);
    const suffix = "|[=+*/%~&|^!<>-]";
    assert.ok(pattern.endsWith(suffix), pattern);
    const alternativesPattern = pattern.slice(0, -suffix.length);
    const spellings = alternativesPattern.match(/(?:\\.|[^|])+/g) ?? [];
    const names = spellings.map((spelling) => {
        assert.ok(!/(?:^|[^\\])[.*+^]/.test(spelling), spelling + " must escape metacharacters");
        return spelling.replace(/\\(.)/g, "$1");
    });
    // The offline guide does not enumerate compound operators. Compare against the Zeo lexer table.
    const scanner = read("compiler/src/lexer/scanner.zeo");
    const table = /const operators: \[Slice; MULTI_CHAR_OPERATOR_COUNT\] = \[([^\]]+)\]/.exec(scanner);
    assert.ok(table, "missing compound operator table");
    const expected = [...table[1].matchAll(/b"([^"]+)"/g)].map((match) => match[1]);
    assert.equal(names.length, expected.length);
    assert.deepEqual(new Set(names), new Set(expected));
    const regex = new RegExp("^(?:" + pattern + ")");
    for (const operator of expected) assert.equal(regex.exec(operator)?.[0], operator);
});

testCase("surface_parity::textmate_primitive_pattern_covers_the_compiler_widths_and_scalar_names", (t) => {
    const pattern = rule(grammar(), "support.type.primitive.zeo");
    assert.equal(pattern, "\\b(?:[iu](?:[1-9]|[1-9][0-9]|1[01][0-9]|12[0-8])|[iu]size|f32|f64|bool|void)\\b");
    const grammarType = new RegExp("^(?:" + pattern + ")$");
    const valid = ["f32", "f64", "bool", "void", "isize", "usize"];
    const invalid = ["i01", "f128", "b32", "usize_suffix"];
    for (const prefix of ["i", "u"]) {
        for (let width = 0; width <= 256; width++) {
            (width >= 1 && width <= 128 ? valid : invalid).push(prefix + width);
        }
    }
    for (const name of valid) assert.ok(grammarType.test(name), name);
    for (const name of invalid) assert.ok(!grammarType.test(name), name);
    const workspace = t.workspace("primitives");
    const suffix = "\nfn main() -> i32 { return 0; }\n";
    const declarations = (names: string[]) =>
        names
            .map((name, i) =>
                name === "void"
                    ? "fn type" + i + "() -> void {}"
                    : "fn type" + i + "(value: " + name + ") -> " + name + " { return value; }",
            )
            .join("\n");
    const good = workspace.write("valid.zeo", declarations(valid) + suffix);
    const positive = t.compiler(["check", good, "--diagnostic-format=json"], workspace.root);
    assert.equal(positive.status, 0, positive.stderr);
    // The checker caps errors in one invocation. Keep every invalid width in the probe.
    for (let start = 0; start < invalid.length; start += 8) {
        const batch = invalid.slice(start, start + 8);
        const bad = workspace.write("invalid.zeo", declarations(batch) + suffix);
        const negative = t.compiler(["check", bad, "--diagnostic-format=json"], workspace.root);
        assert.equal(negative.status, 1, negative.stderr);
        const diagnostics = array(JSON.parse(negative.stderr).diagnostics);
        for (const [i, name] of batch.entries()) {
            assert.ok(
                diagnostics.some(
                    (diagnostic) =>
                        diagnostic.severity === "error" &&
                        diagnostic.primary?.line === i + 1 &&
                        string(diagnostic.message).includes("type"),
                ),
                "missing type rejection for " + name,
            );
        }
    }
});
