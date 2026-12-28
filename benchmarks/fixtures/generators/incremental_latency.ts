import assert from "node:assert/strict";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { newDirectory } from "../../src/shared/harness.ts";
import { fixtureRoot, repositoryRoot } from "../../src/shared/paths.ts";
import { oracle } from "../../src/runtime/runtime.ts";
import { generate } from "./generate.ts";

export const workloads = ["atomics", "parser"] as const;
export type Workload = typeof workloads[number];
type Revision = "original" | "private" | "public" | "invalid";

export const parserSize = { modules: 8, numbersPerModule: 128 };
export const seed = 17;

export function latencyFixture(root: string, workload: Workload) {
    newDirectory(root);
    const src = join(root, "src");
    const manifest = join(root, "package.toml");
    let edited: string;
    let original: string;
    let native = "";
    if (workload === "parser") {
        const { modules, numbersPerModule } = parserSize;
        generate("parser", src, modules, numbersPerModule);
        for (let part = 0; part < modules; part++) {
            const file = join(src, `part${part}`, "run.zeo");
            const source = readFileSync(file, "utf8");
            assert.ok(source.includes("return total;") && source.includes("48 + seed % 10"));
            writeFileSync(file, source.replace("return total;", "return intrinsic.num.wrapping_add(total, parser.adjust(0));")
                .replace("48 + seed % 10", "48 + leading_digit(seed)") +
                "\nprivate fn leading_digit(seed: i32) -> i32 { return seed % 10; }\n");
        }
        const support = join(src, "native");
        newDirectory(support);
        for (const file of ["native.c", "manual.h"]) copyFileSync(join(fixtureRoot, "runtime", file), join(support, file));
        native = '[c]\nsources = ["src/native/native.c"]\n\n';
        edited = join(src, "parser", "parse.zeo");
        original = readFileSync(edited, "utf8");
    } else {
        newDirectory(src);
        edited = join(src, "main.zeo");
        original = readFileSync(join(repositoryRoot, "examples", "atomics.zeo"), "utf8").replaceAll("\r\n", "\n");
        assert.ok(original.includes("wrapping_fetch_add(shared, 2)"));
        original = original.replace("wrapping_fetch_add(shared, 2)", "wrapping_fetch_add(shared, 2 + adjust(0))");
    }
    writeFileSync(manifest, `manifest-version = 1
[package]
name = "latency-${workload}"
version = "0.1.0"
source-root = "src"

${native}[targets.app]
kind = "executable"
root-module = ""
`);

    function writeRevision(revision: Revision) {
        const body = revision === "invalid" ? "true" : revision === "original" ? "0" : "1";
        const parameter = revision === "public" ? "u16" : "u8";
        const offset = revision === "public" ? " + 1" : "";
        writeFileSync(edited, original + `
private fn calibration() -> i32 { return ${body}; }
pub fn adjust(input: ${parameter}) -> i32 { _ = input; return calibration()${offset}; }
`);
    }
    writeRevision("original");
    return { manifest, writeRevision };
}

export function expectedBehavior(workload: Workload, revision: Exclude<Revision, "invalid">, rounds: number) {
    const offset = revision === "original" ? 0 : revision === "private" ? 1 : 2;
    if (workload === "atomics") return { exit: 42 + offset, checksum: null };
    const { modules, numbersPerModule } = parserSize;
    const base = oracle({ name: "parser", modules, size: numbersPerModule }, seed, rounds);
    return { exit: 42, checksum: (base + Math.imul(modules * offset, rounds)) | 0 };
}
