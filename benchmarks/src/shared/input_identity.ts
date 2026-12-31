import { globSync, existsSync } from "node:fs";
import { legacyRuntime, runtime, runtimeAssets, runtimeDirectory } from "./runtime_inputs.ts";
import type { Dirent } from "node:fs";
import { basename, extname, join } from "node:path";
import { digest, files, relativePath } from "./harness.ts";
import { benchmarkRoot, repositoryRoot } from "./paths.ts";

export const inputSchema = 2;

const sourceExtensions = new Set([
    ".ts", ".mts", ".cts", ".js", ".mjs", ".cjs",
    ".c", ".h", ".cc", ".cpp", ".cxx", ".hpp", ".hxx", ".rs",
    ".zeo", ".wit", ".patch", ".toml", ".lock",
]);
const fixtureDataExtensions = new Set([".json", ".tsv"]);
const excludedDirectories = new Set([
    "docs", "evidence", "reports", "results", "lsp-history", "logs", "artifacts",
    "target", "node_modules", ".git", ".zeo-cache", ".zeo-packages",
]);
const excludedFileExtensions = new Set([".log", ".md", ".rst"]);
const excludedFiles = new Set(["report.json", "history.jsonl"]);

function exclude(entry: Dirent): boolean {
    return entry.isDirectory() ? excludedDirectories.has(entry.name) :
        excludedFiles.has(entry.name) || excludedFileExtensions.has(extname(entry.name));
}

function hashes(base: string, paths: string[]): Record<string, string> {
    const entries = paths.map(path => ({ path, key: relativePath(base, path) }));
    entries.sort((left, right) => left.key < right.key ? -1 : Number(left.key > right.key));
    return Object.fromEntries(entries.map(({ key, path }) => [key, digest(path)]));
}

export function benchmarkInputs(base = repositoryRoot): Record<string, string> {
    const paths = ["benchmarks", "scripts/benchmarks"].flatMap(directory => files(join(base, directory), exclude));
    return hashes(base, paths.filter(path => {
        const extension = extname(path);
        return sourceExtensions.has(extension) ||
            (fixtureDataExtensions.has(extension) && relativePath(base, path).split("/").includes("fixtures"));
    }));
}

export function fixtureInputs(fixture: string): Record<string, string> {
    return hashes(fixture, files(fixture, exclude));
}

export function pairedRuntimeInputs(base: string): Record<string, string> {
    const shared = runtimeDirectory(base);
    const inputs = hashes(base, [...files(join(base, "compiler/src/native")), ...files(join(base, shared))]);
    for (const [name, hash] of Object.entries(inputs)) {
        if (name.startsWith(shared + "/")) {
            const other = shared === runtime ? legacyRuntime : runtime;
            inputs[other + name.slice(shared.length)] = hash;
        }
    }
    for (const asset of runtimeAssets) {
        if (existsSync(join(base, asset))) inputs[asset] = digest(join(base, asset));
    }
    return inputs;
}

export function stagedRuntimeInputs(base: string) {
    return hashes(base, files(base));
}

export function selfBuildSourceInputs(base = repositoryRoot): Record<string, string> {
    const paths = ["compiler/package.toml", "compiler/package.lock"].map(path => join(base, path));
    for (const directory of ["compiler/src", "runtime"]) {
        paths.push(...files(join(base, directory)));
    }
    return hashes(base, paths);
}

export function legacyBenchmarkInputs(): Record<string, string> {
    // Unversioned manifests used benchmark-relative names from the flat layout.
    const paths = globSync([
        "src/*/*.ts", "fixtures/generators/*.ts", "fixtures/runtime/*.c", "fixtures/runtime/*.h",
        "fixtures/templates/*.zeo", "tests/harness/*.ts", "tests/compiler/*_test.ts",
    ], { cwd: benchmarkRoot, exclude: ["src/runtime/policy_io.ts"] });
    const entries = paths.map(path => {
        const name = basename(path);
        return [extname(name) === ".zeo" ? "templates/" + name : name, digest(join(benchmarkRoot, path))];
    });
    return Object.fromEntries(entries.sort(([left], [right]) => left < right ? -1 : Number(left > right)));
}
