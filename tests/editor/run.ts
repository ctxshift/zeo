import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, realpathSync, statSync } from "node:fs";
import { parseArgs } from "node:util";
import { cases, CoverageSkip, EditorTest, runCompiler } from "./harness.ts";
import "./analysis.ts";
import "./editing_and_tokens.ts";
import "./example_corpus.ts";
import "./interop_navigation.ts";
import "./modules_and_std.ts";
import "./surface_parity.ts";
import "./workspace_targets.ts";

function binary(path: string, flag: string) {
    const resolved = realpathSync(path);
    assert.ok(statSync(resolved).isFile(), `${flag} must point to a file`);
    const digest = createHash("sha256").update(readFileSync(resolved)).digest("hex");
    console.log(`${flag} ${resolved} (SHA-256 ${digest})`);
    return resolved;
}

async function main() {
    const { values } = parseArgs({
        options: {
            list: { type: "boolean" },
            lsp: { type: "string" },
            compiler: { type: "string" },
            case: { type: "string", multiple: true },
        },
    });
    const all = [...cases.keys()].sort();
    const selected = values.case ?? all;
    for (const name of selected) assert.ok(cases.has(name), `unknown editor case: ${name}`);
    assert.equal(new Set(selected).size, selected.length, "duplicate --case selection");
    assert.ok(selected.length > 0, "no editor tests selected");
    if (values.list) {
        for (const name of selected) console.log(name);
        return;
    }
    assert.ok(values.lsp && values.compiler, "supply both --lsp PATH and --compiler PATH, or use --list");
    const lsp = binary(values.lsp, "--lsp");
    const compiler = binary(values.compiler, "--compiler");
    const versionResult = runCompiler(compiler, ["--version"]);
    assert.equal(versionResult.status, 0, versionResult.stderr);
    const version = /^zeo (\S+)/.exec(versionResult.stdout)?.[1];
    assert.ok(version, `unexpected compiler version: ${versionResult.stdout}`);
    console.log(`Running ${selected.length} editor cases with zeo ${version}`);

    let failed = 0;
    let skipped = 0;
    for (const name of selected) {
        const test = new EditorTest(lsp, compiler, version);
        try {
            try {
                await cases.get(name)!(test);
            } finally {
                await test.dispose();
            }
            console.log(`ok ${name}`);
        } catch (error) {
            if (error instanceof CoverageSkip) {
                skipped++;
                console.log(`skip ${name}: ${error.message}`);
            } else {
                failed++;
                console.error(`FAIL ${name}`, error);
            }
        }
    }
    const passed = selected.length - failed - skipped;
    console.log(
        `Editor protocol: ${passed} passed, ${failed} failed, ${skipped} skipped (${selected.length} selected)`,
    );
    if (failed || skipped) process.exitCode = 1;
}

main().catch((error) => {
    console.error(error);
    process.exitCode = 1;
});
