import assert from "node:assert/strict";
import { copyFileSync, lstatSync, mkdirSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

export const packageStageDeadline = 120;

function copyTree(from: string, to: string) {
    const stat = lstatSync(from);
    if (stat.isDirectory()) {
        mkdirSync(to);
        for (const name of readdirSync(from)) copyTree(join(from, name), join(to, name));
    } else {
        assert(stat.isFile(), "Package cache entries must be regular files or directories");
        copyFileSync(from, to);
    }
}

export function stageLockedPackages(lock: string, from: string, to: string) {
    assert(lstatSync(from).isDirectory(), "Package cache root must be a real directory");
    const entries = readFileSync(lock, "utf8").replaceAll("\r\n", "\n").split(/^\[\[packages\]\]$/m).slice(1);
    const staged = new Set<string>();
    mkdirSync(to);
    for (const entry of entries) {
        const fields = entry.split(/^\[/m, 1)[0];
        const origin = fields.match(/^source = "([^"]+)"$/m)?.[1];
        if (origin === "path") continue;
        const registry = origin?.match(/^registry:([a-z0-9][a-z0-9-]*)$/)?.[1];
        const name = fields.match(/^name = "([a-z0-9][a-z0-9-]*)"$/m)?.[1];
        const version = fields.match(/^version = "([0-9][0-9A-Za-z.+-]*)"$/m)?.[1];
        assert(registry && name && version && /^content-hash = "sha256:[a-f0-9]{64}"$/m.test(fields),
            "Expected a locked registry package with a content hash");
        const key = [registry, name, version].join("/");
        assert(!staged.has(key), "Duplicate locked package " + key);
        staged.add(key);
        let input = from;
        for (const piece of [registry, name, version]) {
            input = join(input, piece);
            assert(lstatSync(input).isDirectory(), "Locked package path must contain only real directories");
        }
        mkdirSync(join(to, registry, name), { recursive: true });
        copyTree(input, join(to, key));
    }
    assert(staged.size > 0, "Expected locked registry packages");
}

if (import.meta.main) {
    try {
        const [lock, from, to] = process.argv.slice(2);
        stageLockedPackages(lock, from, to);
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}
