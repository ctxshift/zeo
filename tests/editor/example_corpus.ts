import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { extname, join, relative, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { type Client, describe, repo, testCase } from "./harness.ts";

const coldDiagnostics = 45_000;
const warmDiagnostics = 8_000;
const examples = join(repo, "examples");
const excludedDirectories = new Set(["vendor", "build", "target", ".zeo-packages"]);

function entries(directory: string) {
    return readdirSync(directory, { withFileTypes: true }).sort((a, b) =>
        a.name < b.name ? -1 : a.name > b.name ? 1 : 0,
    );
}

function sources(directory: string): string[] {
    const files: string[] = [];
    for (const entry of entries(directory)) {
        const path = join(directory, entry.name);
        if (entry.isDirectory() && !excludedDirectories.has(entry.name)) {
            files.push(...sources(path));
        } else if (entry.isFile() && extname(path) === ".zeo") {
            files.push(path);
        }
    }
    return files;
}

function lawRoots(directory: string, manifest: string) {
    const sections = manifest.split(/^[ \t]*\[([^\]\r\n]+)\][ \t]*(?:#.*)?$/m);
    const tables = new Map<string, string>();
    for (let i = 1; i < sections.length; i += 2) tables.set(sections[i], sections[i + 1]);
    const laws = [...tables].filter(([name]) => name.startsWith("law-targets."));
    if (!laws.length) return [];
    const sourceRoot = /^[ \t]*source-root[ \t]*=[ \t]*(["'])([^"'\r\n]+)\1[ \t]*(?:#.*)?$/m.exec(
        tables.get("package") ?? "",
    );
    assert.ok(sourceRoot, "expected package source-root in " + directory);
    return laws.map(([name, table]) => {
        const module = /^[ \t]*root-module[ \t]*=[ \t]*(["'])([^"'\r\n]+)\1[ \t]*(?:#.*)?$/m.exec(table);
        assert.ok(module, "expected " + name + " root-module in " + directory);
        return join(directory, sourceRoot[2], ...module[2].split(".")) + sep;
    });
}

async function checkDocument(client: Client, path: string, tokens: boolean) {
    const uri = pathToFileURL(path).href;
    const text = readFileSync(path, "utf8");
    client.open(uri, text);
    try {
        assert.deepEqual(
            await client.diagnostics(uri, 1, tokens ? warmDiagnostics : coldDiagnostics),
            [],
            path,
        );
        if (tokens) {
            const response = await client.request("textDocument/semanticTokens/full", {
                textDocument: { uri },
            });
            const data = response.result?.data;
            assert.ok(Array.isArray(data) && data.length > 0, path + ": " + describe(response));
        } else {
            client.change(uri, text, 2);
            assert.deepEqual(await client.diagnostics(uri, 2, warmDiagnostics), [], path);
        }
    } finally {
        client.close(uri);
    }
}

testCase("example_corpus::loose_examples_have_clean_diagnostics_and_semantic_tokens", async (t) => {
    const files = entries(examples).filter((entry) => entry.isFile() && extname(entry.name) === ".zeo");
    assert.ok(files.length, "no loose examples");
    const client = await t.client();
    const errors: unknown[] = [];
    for (const file of files) {
        try {
            await checkDocument(client, join(examples, file.name), true);
        } catch (error) {
            errors.push(error);
        }
    }
    await client.shutdown();
    console.log("Checked", files.length, "loose examples,", errors.length, "failed");
    if (errors.length) throw new AggregateError(errors, "loose example diagnostics or tokens");
});

testCase("example_corpus::package_examples_have_clean_diagnostics", async (t) => {
    let packages = 0;
    let documents = 0;
    const errors: unknown[] = [];
    for (const entry of entries(examples)) {
        const directory = join(examples, entry.name);
        const manifest = join(directory, "package.toml");
        if (!entry.isDirectory() || !existsSync(manifest)) continue;
        if (existsSync(join(directory, "vendor.json")) && !existsSync(join(directory, "src/vendor"))) {
            errors.push(new Error(entry.name + ": vendor sources are unavailable"));
            continue;
        }
        packages++;
        const laws = lawRoots(directory, readFileSync(manifest, "utf8"));
        const files = sources(directory).filter((path) => !laws.some((root) => path.startsWith(root)));
        assert.ok(files.length, "no production sources in " + relative(repo, directory));
        console.log("Checking example package", entry.name, "(" + files.length + " sources)");
        const client = await t.client({ rootUri: pathToFileURL(directory + sep).href });
        for (const path of files) {
            documents++;
            try {
                await checkDocument(client, path, false);
            } catch (error) {
                errors.push(error);
            }
        }
        await client.shutdown();
    }
    assert.ok(packages > 0, "no example packages");
    console.log(
        "Checked",
        documents,
        "sources in",
        packages,
        "example packages;",
        errors.length,
        "failures or missing prerequisites",
    );
    if (errors.length) throw new AggregateError(errors, "package example diagnostics");
});
