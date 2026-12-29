import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test, type TestContext } from "node:test";
import { specializationCensus } from "../../src/build/specialization_census.ts";

const sha = (text: Buffer | string) => createHash("sha256").update(text).digest("hex");
const symbol = "zeo_fn_f0_example_g1111111111111111";
const owner = `zeo_spec_${sha(symbol).slice(0, 16)}.c`;
const label = "example::<i32>";
const body = `int ${symbol}(void) {\n    return 4;\n}\n`;

function fixture(t: TestContext) {
    const parent = resolve(tmpdir());
    const cache = mkdtempSync(join(parent, "zeo-census-"));
    t.after(() => {
        assert.equal(dirname(cache), parent);
        rmSync(cache, { recursive: true });
    });
    for (const directory of ["codegen", "generated", "observed"]) mkdirSync(join(cache, directory));
    function artifact(suffix: string, input: string) {
        const digest = sha(input);
        writeFileSync(join(cache, "generated", digest + suffix), input);
        return digest;
    }
    const metadata = `spec\t.spec-units\t${artifact(".spec", `${owner}\t${label}\n`)}`;
    function unit(name: string, input: string, indexedLabel = name === owner ? `spec:${label}` : `pkg:/${name}.zeo`) {
        return `unit\t${name}\t${indexedLabel}\t${artifact(".c", input)}`;
    }
    function index(rows: string[], key = sha("snapshot"), schema = "zeo-cg-index-v3") {
        const contents = [`snapshot\t${key}\t${sha("source")}`, ...rows, metadata].join("\n") + "\n";
        const path = join(cache, "codegen", `${key}.index`);
        writeFileSync(path, `${schema}\t${sha(contents)}\n${contents}`);
        return path;
    }
    return { cache, artifact, metadata, unit, index };
}

test("reads authoritative packed units and rejects a corrupt pack", t => {
    const f = fixture(t);
    const rows = [`unit\t${owner}\tspec:${label}\t${sha(body)}`];
    assert.ok(Buffer.byteLength(body) < 128);
    const pack = Buffer.concat([Buffer.from([Buffer.byteLength(body)]), Buffer.from(body)]);
    const packHash = sha(pack);
    mkdirSync(join(f.cache, "generated-packs"));
    const path = join(f.cache, "generated-packs", packHash + ".pack");
    writeFileSync(path, pack);
    const index = f.index([`pack\t${packHash}\t1`, ...rows], sha("snapshot"), "zeo-cg-index-v4");
    assert.equal(specializationCensus(f.cache, index).summary.generatedBytes, body.length);
    const wrongUnit = `unit\t${owner}\tspec:${label}\t${sha("different unit")}`;
    const wrongIndex = f.index([`pack\t${packHash}\t1`, wrongUnit], sha("wrong unit"), "zeo-cg-index-v4");
    assert.throws(() => specializationCensus(f.cache, wrongIndex), /packed unit checksum/);
    writeFileSync(path, pack.subarray(0, -1));
    assert.throws(() => specializationCensus(f.cache, index), /generated pack checksum/);
});

test("uses indexed units even when other revisions' blobs remain", t => {
    const f = fixture(t);
    const ownerRecord = f.unit(owner, body);
    const identical = `int call(void) { return ${symbol}(); }\n`;
    f.artifact(".c", body + "/* other revision */\n");
    const index = f.index([ownerRecord, f.unit("a.c", identical), f.unit("b.c", identical)]);
    const expected = specializationCensus(f.cache, index);
    assert.equal(expected.summary.generatedUnits, 3);
    assert.equal(expected.summary.generatedBytes, body.length + 2 * identical.length);
    assert.equal(expected.summary.foreignConsumerUnits, 2);
    f.index([ownerRecord], sha("different snapshot"));
    assert.throws(() => specializationCensus(f.cache), /select exactly one/);
    assert.deepEqual(specializationCensus(f.cache, index), expected);
});

test("reads the historical observed index and its generated-content column", t => {
    const f = fixture(t);
    const blob = f.artifact(".c", body);
    const contents = `unit\t${owner}\tspec:${label}\t${sha("object cache key")}\t${blob}\n${f.metadata}\n`;
    writeFileSync(join(f.cache, "observed", `cg-index-${sha("observation")}.txt`), `zeo-cg-index-v1\t${sha(contents)}\n${contents}`);
    assert.equal(specializationCensus(f.cache).summary.generatedBytes, body.length);
});

test("rejects unknown records, extra fields, mismatched labels and misplaced owners", t => {
    const f = fixture(t);
    const record = f.unit(owner, body);
    assert.throws(() => specializationCensus(f.cache, f.index([record, `bad\tforeign.dat\t${sha("bad")}`])), /unknown generated index record/);
    assert.throws(() => specializationCensus(f.cache, f.index([record + "\textra"])), /invalid unit field count/);
    assert.throws(() => specializationCensus(f.cache, f.index([record, record])), /duplicate generated unit/);
    assert.throws(() => specializationCensus(f.cache, f.index([f.unit(owner, body, "spec:other::<i32>")])), /spec:other/);
    assert.throws(() => specializationCensus(f.cache, f.index([f.unit("foreign.c", body, `spec:${label}`)])), /misplaced specialization/);
    assert.throws(() => specializationCensus(f.cache, f.index([record, f.unit("foreign.c", body)])), /misplaced external specialization/);
    assert.throws(() => specializationCensus(f.cache, f.index([f.unit(owner, body.replace(symbol, "zeo_fn_other"))])), /wrong external symbol/);
});

test("counts real references, deliberate inline copies and repeated prototypes", t => {
    const f = fixture(t);
    const inline = `${symbol}__inline`;
    const consumer = `#line 8 "src/${symbol}.zeo"
#define UNUSED_GENERATED_IDENTIFIER ${symbol}
const char *message = "${symbol} \\\" ${inline}";
int character = '${symbol}';
// ${symbol}
/*
int ${symbol}(void) {
   ${inline}();
}
*/
int ${symbol}(void);
int ${symbol}(void);
static inline int ${inline}(void);
static inline int ${inline}(void) {
    return 4;
}
int use(void) {
    return ${symbol}() + ${inline}();
}
`;
    const report = specializationCensus(f.cache, f.index([f.unit(owner, body), f.unit("foreign.c", consumer)]));
    assert.deepEqual(report.instances[0].units["foreign.c"], { external: 0, inline: 1, prototypes: 2, inlinePrototypes: 1, references: 2 });
    assert.equal(report.summary.inlineCopies, 1);
    assert.equal(report.summary.repeatedPrototypesInUnit, 1);
});

test("reports missing and duplicate bodies within their indexed owner", t => {
    const f = fixture(t);
    assert.equal(specializationCensus(f.cache, f.index([f.unit(owner, `/* ${symbol} */\n`)])).summary.missingExternalDefinitions, 1);
    assert.equal(specializationCensus(f.cache, f.index([f.unit(owner, body + body)])).summary.duplicateExternalDefinitions, 1);
});

test("counts direct and musttail returns as references to one prototype", t => {
    const f = fixture(t);
    const consumer = `int ${symbol}(void);
int direct(void) {
return ${symbol}();
}
int tail(void) {
ZEO_MUSTTAIL return ${symbol}();
}
`;
    const report = specializationCensus(f.cache, f.index([f.unit(owner, body), f.unit("foreign.c", consumer)]));
    assert.deepEqual(report.instances[0].units["foreign.c"], { external: 0, inline: 0, prototypes: 1, inlinePrototypes: 0, references: 2 });
    assert.equal(report.summary.foreignConsumerUnits, 1);
    assert.equal(report.summary.repeatedPrototypesInUnit, 0);
});
