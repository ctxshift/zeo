import { createHash } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { root } from "./runtime.ts";

const manifestParser = [
    "resolver/manifest.zeo",
    "resolver/law_manifest.zeo",
    "resolver/packages.zeo",
    "resolver/directory.zeo",
    "resolver/lock.zeo",
    "resolver/write_lock.zeo",
    "resolver/payload.zeo",
];

function fingerprint(source: string, files: string[]) {
    const digest = createHash("sha256");
    const length = Buffer.alloc(8);
    for (const file of files) {
        // Latin-1 preserves all byte values while normalizing CRLF.
        const bytes = Buffer.from(readFileSync(join(source, file), "latin1").replaceAll("\r\n", "\n"), "latin1");
        length.writeBigUInt64LE(BigInt(bytes.length));
        digest.update(length);
        digest.update(bytes);
    }
    return digest.digest("hex").slice(0, 12);
}

export function main(args: string[]) {
    const { values } = parseArgs({
        args,
        options: { check: { type: "boolean" }, "source-root": { type: "string" }, help: { type: "boolean", short: "h" } },
    });
    if (values["source-root"] === "") throw Error("Expected a nonempty value for --source-root");
    if (values.help) {
        console.log("Usage: node scripts/dev.ts compiler build-identity [--check] [--source-root PATH]");
        return;
    }

    const source = resolve(values["source-root"] ?? root, "compiler/src");
    const path = join(source, "build_identity/build_identity.zeo");
    const original = new TextDecoder("utf-8", { fatal: true }).decode(readFileSync(path)).replaceAll("\r\n", "\n");
    // Order normalized relative POSIX paths by case-sensitive ordinal comparison.
    const language = ["lexer", "parser"].flatMap(module =>
        readdirSync(join(source, module))
            .filter(file => file.endsWith(".zeo") && !file.endsWith("_test.zeo"))
            .map(file => module + "/" + file))
        .sort((a, b) => a < b ? -1 : a > b ? 1 : 0);
    const fingerprints = {
        LANGUAGE_SURFACE: fingerprint(source, [...language, "lsp/frontend.zeo"]),
        MANIFEST_PARSER: fingerprint(source, manifestParser),
    };
    let updated = original;
    for (const [name, value] of Object.entries(fingerprints)) {
        const declaration = new RegExp(`const ${name}: Text = "[0-9a-f]{12}";`, "g");
        if (Array.from(original.matchAll(declaration)).length !== 1) {
            throw Error(`Expected one ${name} declaration in ${path}`);
        }
        updated = updated.replace(declaration, `const ${name}: Text = "${value}";`);
    }
    if (updated !== original) {
        if (values.check) {
            throw Error("Build-info source fingerprints are stale. Run node scripts/dev.ts compiler build-identity.");
        }
        writeFileSync(path, updated);
    }
    console.log(`{"LANGUAGE_SURFACE": "${fingerprints.LANGUAGE_SURFACE}", "MANIFEST_PARSER": "${fingerprints.MANIFEST_PARSER}"}`);
}
