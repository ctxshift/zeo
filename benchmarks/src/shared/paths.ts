import { statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

function findRepositoryRoot(start: string): string {
    let directory = resolve(start);
    while (true) {
        if (statSync(join(directory, ".mise.toml"), { throwIfNoEntry: false })?.isFile() &&
            statSync(join(directory, "benchmarks"), { throwIfNoEntry: false })?.isDirectory()) return directory;
        const parent = dirname(directory);
        if (parent === directory) throw new Error(`cannot locate the benchmark repository from ${start}`);
        directory = parent;
    }
}

export const repositoryRoot = findRepositoryRoot(import.meta.dirname);
export const benchmarkRoot = join(repositoryRoot, "benchmarks");
export const evidenceRoot = join(benchmarkRoot, "evidence");
export const fixtureRoot = join(benchmarkRoot, "fixtures");
