import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { cli, digest, runCli } from "../shared/harness.ts";
import { GeneratedPackReader, parseGeneratedPack, type GeneratedPack } from "./generated_pack.ts";

type Unit = { name: string; label: string; sha: string; pack?: GeneratedPack };
type Use = { external: number; inline: number; prototypes: number; inlinePrototypes: number; references: number };

const sha256 = (text: string) => createHash("sha256").update(text).digest("hex");
const specializationFile = (symbol: string) => `zeo_spec_${sha256(symbol).slice(0, 16)}.c`;
const identifier = /\bzeo_fn_[A-Za-z0-9_]+\b/g;
const signature = /^(?!(?:ZEO_MUSTTAIL[ \t]+)?return\b)((?:static inline )?)[A-Za-z_][\w *]*? (zeo_fn_[\w]+)\([^;\n]*\)\s*([;{])\s*$/;
const hash = /^[0-9a-f]{64}$/;
const ownerFile = /^zeo_spec_[0-9a-f]{16}\.c$/;
const metadata = new Map([["hdr", "zeo_program.h"], ["spec", ".spec-units"], ["plan", ".test-plan"]]);

function snapshot(cache: string, index?: string) {
    if (!index) {
        const inventories = [["codegen", /^[0-9a-f]{64}\.index$/], ["observed", /^cg-index-[0-9a-f]{64}\.txt$/]] as const;
        const candidates = inventories.flatMap(([directory, pattern]) => {
            const path = join(cache, directory);
            return existsSync(path) ? readdirSync(path).filter(name => pattern.test(name)).map(name => join(path, name)) : [];
        });
        assert.equal(candidates.length, 1, "select exactly one generated inventory with --index");
        index = candidates[0];
    }
    const document = readFileSync(index, "utf8");
    const newline = document.indexOf("\n");
    const body = document.slice(newline + 1);
    const [schema, checksum, ...extra] = document.slice(0, newline).split("\t");
    const legacy = schema === "zeo-cg-index-v1";
    const packed = schema === "zeo-cg-index-v4";
    assert.ok(legacy || packed || schema === "zeo-cg-index-v3", "unknown generated index schema");
    assert.deepEqual(extra, [], "generated index header fields");
    assert.equal(checksum, sha256(body), "generated index checksum");
    assert.ok(body.endsWith("\n"), "unterminated generated index");
    const lines = body.slice(0, -1).split("\n");
    if (!legacy) {
        const [tag, key, source, ...rest] = lines.shift()?.split("\t") ?? [];
        assert.equal(tag, "snapshot");
        assert.deepEqual(rest, [], "snapshot fields");
        assert.match(key, hash);
        assert.match(source, hash);
        assert.equal(basename(index), `${key}.index`, "snapshot key does not match index filename");
    }
    const units: Unit[] = [];
    const names = new Set<string>();
    let spec: string | undefined;
    let pack: GeneratedPack | undefined;
    let remaining = 0;
    for (const line of lines) {
        const fields = line.split("\t");
        const [tag, name, label] = fields;
        if (packed && tag === "pack") {
            assert.equal(remaining, 0, "missing packed unit records");
            pack = parseGeneratedPack(fields);
            remaining = pack.count;
            continue;
        } else if (tag === "unit") {
            assert.equal(fields.length, legacy ? 5 : 4, `invalid unit field count for ${name}`);
            assert.match(name, /^[\w.-]+\.c$/);
            assert.ok(label.trim(), "empty unit label");
            assert.equal(ownerFile.test(name), label.startsWith("spec:"), `misplaced specialization ${name}`);
            if (legacy) assert.match(fields[3], hash);
            const sha = fields[legacy ? 4 : 3];
            assert.match(sha, hash);
            units.push({ name, label, sha, pack });
            pack = undefined;
            if (remaining) remaining--;
        } else {
            assert.equal(remaining, 0, "missing packed unit records");
            assert.equal(fields.length, 3, line);
            assert.ok(metadata.has(tag), `unknown generated index record ${tag}`);
            assert.equal(name, metadata.get(tag));
            assert.match(label, hash);
            if (tag === "spec") spec = label;
        }
        assert.ok(!names.has(name), `duplicate generated unit or metadata ${name}`);
        names.add(name);
    }
    assert.equal(remaining, 0, "missing packed unit records");
    assert.ok(spec && units.length, "snapshot contains no specialization list or C units");
    return { units, spec, indexDigest: digest(index) };
}

export function specializationCensus(cache: string, index?: string) {
    const { units, spec, indexDigest } = snapshot(cache, index);
    const checkedArtifact = (sha: string, suffix: string) => {
        assert.match(sha, hash);
        const file = join(cache, "generated", sha + suffix);
        const bytes = readFileSync(file);
        assert.equal(createHash("sha256").update(bytes).digest("hex"), sha, file);
        return bytes;
    };
    const instances = new Map<string, { symbol: string | null; label: string; units: Record<string, Use> }>();
    const list = checkedArtifact(spec, ".spec").toString("utf8");
    assert.ok(list.endsWith("\n"), "unterminated specialization list");
    for (const line of list.slice(0, -1).split("\n")) {
        const [file, label, ...rest] = line.split("\t");
        assert.match(file, ownerFile);
        assert.ok(label && !rest.length && !instances.has(file), line);
        instances.set(file, { symbol: null, label, units: {} });
    }
    const indexedOwners = units.filter(unit => ownerFile.test(unit.name));
    assert.equal(indexedOwners.length, instances.size, "index and specialization list owner count");
    for (const { name, label } of indexedOwners) assert.equal(label, `spec:${instances.get(name)?.label}`, name);
    const ordinarySymbols = new Set<string>();
    const generatedBytesByUnit: Record<string, number> = {};
    const unitDigests: Record<string, string> = {};
    const packs = new GeneratedPackReader(cache);
    for (const { name, sha, pack } of units) {
        assert.equal(basename(name), name);
        assert.ok(!Object.hasOwn(generatedBytesByUnit, name), name);
        if (pack) packs.begin(pack);
        const bytes = packs.take(sha) ?? checkedArtifact(sha, ".c");
        generatedBytesByUnit[name] = bytes.length;
        unitDigests[name] = sha;
        const code = bytes.toString("utf8").replace(/\/\*[\s\S]*?\*\/|\/\/(?:\\\r?\n|[^\r\n])*|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'/g,
            token => token.replace(/[^\r\n]/g, " ")).replace(/^[ \t]*#(?:\\\r?\n|[^\r\n])*/gm, "");
        for (const line of code.split("\n")) {
            if (!line.includes("zeo_fn_")) continue;
            const declaration = signature.exec(line);
            for (const match of line.matchAll(identifier)) {
                const written = match[0];
                const hasInlineSuffix = written.endsWith("__inline");
                const symbol = hasInlineSuffix ? written.slice(0, -"__inline".length) : written;
                const file = specializationFile(symbol);
                const external = !hasInlineSuffix && declaration?.[2] === written && declaration[3] === "{";
                if (external && ownerFile.test(name) && name !== file) {
                    assert.ok(symbol.endsWith("_poll") && specializationFile(symbol.slice(0, -5)) === name,
                        `wrong external symbol ${symbol} in ${name}`);
                }
                if (ordinarySymbols.has(symbol)) continue;
                const item = instances.get(file);
                if (!item) {
                    ordinarySymbols.add(symbol);
                    continue;
                }
                assert.ok(item.symbol === null || item.symbol === symbol, `specialization symbol collision for ${file}`);
                item.symbol = symbol;
                if (external) assert.equal(name, file, `misplaced external specialization ${symbol}`);
                const use = item.units[name] ??= { external: 0, inline: 0, prototypes: 0, inlinePrototypes: 0, references: 0 };
                if (declaration?.[2] !== written) use.references += 1;
                else if (declaration[3] === ";") {
                    if (hasInlineSuffix) use.inlinePrototypes += 1;
                    else use.prototypes += 1;
                } else if (hasInlineSuffix) use.inline += 1;
                else use.external += 1;
            }
        }
    }
    packs.finish();
    const definitions: Record<string, { name: string; instances: number }> = {};
    let externalDefinitions = 0, duplicateExternalDefinitions = 0, inlineCopies = 0;
    let genericInstances = 0, generatedEntries = 0, missingExternalDefinitions = 0;
    let prototypes = 0, inlinePrototypes = 0, repeatedPrototypesInUnit = 0, foreignConsumerUnits = 0;
    let ownerUnitBytes = 0;
    const ownerUnits = new Set<string>();
    for (const [file, { symbol, label, units: uses }] of instances) {
        const argumentsStart = label.indexOf("::<");
        if (argumentsStart >= 0) {
            const definition = symbol === null ? file : symbol.replace(/_g[0-9a-f]{16}$|_\d+$/, "");
            const definitionInfo = definitions[definition] ??= { name: label.slice(0, argumentsStart), instances: 0 };
            definitionInfo.instances += 1;
            genericInstances += 1;
        } else {
            generatedEntries += 1;
        }
        let external = 0;
        for (const [unit, use] of Object.entries(uses)) {
            if (use.external && !ownerUnits.has(unit)) {
                ownerUnits.add(unit);
                ownerUnitBytes += generatedBytesByUnit[unit];
            }
            external += use.external;
            inlineCopies += use.inline;
            prototypes += use.prototypes;
            inlinePrototypes += use.inlinePrototypes;
            repeatedPrototypesInUnit += Math.max(0, use.prototypes - 1) + Math.max(0, use.inlinePrototypes - 1);
            if (!use.external && use.references) foreignConsumerUnits += 1;
        }
        externalDefinitions += external;
        if (external === 0) missingExternalDefinitions += 1;
        duplicateExternalDefinitions += Math.max(0, external - 1);
    }
    return {
        summary: { generatedUnits: units.length, generatedBytes: Object.values(generatedBytesByUnit).reduce((a, b) => a + b, 0),
            instances: instances.size, genericInstances, generatedEntries, definitions: Object.keys(definitions).length, externalDefinitions,
            missingExternalDefinitions, duplicateExternalDefinitions, inlineCopies, prototypes, inlinePrototypes, repeatedPrototypesInUnit,
            foreignConsumerUnits, ownerUnits: ownerUnits.size, ownerUnitBytes },
        definitions, instances: [...instances].sort(([a], [b]) => a.localeCompare(b)).map(([, item]) => item),
        generatedBytesByUnit, unitDigests, indexDigest,
    };
}

await runCli(import.meta.main, async () => {
    const args = cli("specialization_census.ts --cache DIR [--index FILE]", {
        cache: { type: "string" }, index: { type: "string" },
    });
    if (!args) return 0;
    const cache = resolve(args.required("cache"));
    const index = args.values.index;
    const census = specializationCensus(cache, index && resolve(index));
    console.log(JSON.stringify(census, null, 2));
    return 0;
});
