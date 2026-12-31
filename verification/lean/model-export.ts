import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { packageDir, requireExit, run, target } from "./check.ts";

type Selector = { declaration: string; source: string };
type Manifest = {
    state: string;
    roots: Selector[];
    functions: { selector: Selector; lean_name: string }[];
    model_sha256: string;
    obligations_sha256: string;
    configuration: { runtime_checks: boolean };
};

export const fixtureDir = join(packageDir, "tests");
export const entryPoint = "\nfn main() -> i32 { return 0; }\n";

export function modelWorkspace(prefix: string) {
    mkdirSync(target, { recursive: true });
    const directory = mkdtempSync(join(target, prefix));
    console.log(`Evidence directory ${directory}`);
    return directory;
}

export function stageLawInputs(cwd: string, file: string, source: string, laws: string) {
    mkdirSync(cwd);
    writeFileSync(join(cwd, file), source);
    writeFileSync(join(cwd, "laws.toml"), laws);
}

export function invokeVerifier(zeo: string, cwd: string, source: string, action: "export" | "check", expected = 0) {
    const log = join(cwd, `${action}.log`);
    const result = run([
        zeo, "verify", action, source, "--laws", "laws.toml", "-o", action,
        "--profile", "iteration", "--runtime-checks", "on",
        ...(action === "check" ? ["--proofs", "proofs"] : []),
    ], cwd, log, { ZEO_VERIFY_SEMANTICS: packageDir, ...process.env }, 240_000);
    requireExit(result, expected, log);
    return { result, log, out: join(cwd, action) };
}

function exportedFile(out: string, file: string, expected: string) {
    const bytes = readFileSync(join(out, file));
    assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, `Artifact digest differs for ${file}`);
    return bytes.toString("utf8");
}

export function exportModel(zeo: string, cwd: string, source: string, roots: string[]) {
    const { out } = invokeVerifier(zeo, cwd, source, "export");
    const manifest: Manifest = JSON.parse(readFileSync(join(out, "manifest.json"), "utf8"));
    assert.equal(manifest.state, "exported");
    assert.equal(manifest.configuration.runtime_checks, true);
    assert.deepEqual(manifest.roots.map(root => root.source), roots.map(() => source));
    assert.deepEqual(manifest.roots.map(root => root.declaration).sort(), [...roots].sort());
    const model = exportedFile(out, "Model.lean", manifest.model_sha256);
    exportedFile(out, "Obligations.lean", manifest.obligations_sha256);
    const name = (declaration: string) => {
        const functions = manifest.functions.filter(entry =>
            entry.selector.source === source && entry.selector.declaration === declaration);
        assert.equal(functions.length, 1, `Expected one exported function named ${declaration}`);
        assert.match(functions[0].lean_name, /^ZeoGenerated\.[A-Za-z0-9_]+$/);
        return functions[0].lean_name;
    };
    return { out, model, name };
}
