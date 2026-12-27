import { writeFileSync } from "node:fs";
import { join } from "node:path";

const variantCount = 48;
const functionsPerFile = 4;
const variants = Array.from({ length: variantCount }, (_, i) => `V${i}`);
const selectors = Array.from({ length: 24 }, (_, i) => `select_${i}`);

export type MatchRevision = "original" | "private" | "observed";

export function writeMatchPackage(directory: string): string {
    const manifest = join(directory, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
[package]
name = "scaled-match"
version = "0.1.0"
source-root = "."
[targets.fixture]
kind = "executable"
root-module = ""
`);
    writeFileSync(join(directory, "a.zeo"), `enum Choice { ${variants.join(", ")} }\n`);
    const arms = variants.map((variant, i) => `        Choice.${variant} => ${i + 1},`).join("\n");
    for (let first = 0; first < selectors.length; first += functionsPerFile) {
        const functions = selectors.slice(first, first + functionsPerFile);
        writeFileSync(join(directory, `block_${first}.zeo`), functions.map(name =>
            `fn ${name}(value: Choice) -> i32 {\n    return match value {\n${arms}\n    };\n}\n`).join("\n"));
    }
    writeMatchRevision(directory, "original");
    return manifest;
}

export function writeMatchRevision(directory: string, revision: MatchRevision, nativeOffset = false): void {
    const observed = revision === "observed";
    const tags = [0, variantCount / 2, variantCount - 1];
    const witnesses = selectors.flatMap(name => tags.map((tag, index) =>
        `    if ${name}(Choice.${variants[tag]}) != ${tag + 1} { return ${index + 11}; }`)).join("\n");
    writeFileSync(join(directory, "main.zeo"), `private fn adjustment(value: i32) -> i32 { return value + ${revision === "original" ? 42 : 43}; }
fn main() -> i32 {
${witnesses}
    return adjustment(0) + observed(0);
}
`);
    const result = observed ? 1 : 0;
    const native = nativeOffset ? "extern C fn batch_fixture_offset() -> i32;\n" : "";
    const body = nativeOffset ? `unsafe { return ${result} + batch_fixture_offset(); }` : `return ${result};`;
    writeFileSync(join(directory, "observed.zeo"),
        `${native}pub fn observed(value: ${observed ? "i64" : "i32"}) -> i32 { _ = value; ${body} }\n`);
}

export function withoutLastMatchArm(source: string): string {
    return source.replace(`        Choice.V${variantCount - 1} => ${variantCount},\n`, "");
}
