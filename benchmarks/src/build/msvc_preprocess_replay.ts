import assert from "node:assert/strict";
import { copyFileSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { capture, validBuild } from "./build_trace.ts";
import { GeneratedPackReader, parseGeneratedPack } from "./generated_pack.ts";
import { cli, digest, newDirectory, runCli } from "../shared/harness.ts";
import { repositoryRoot } from "../shared/paths.ts";

await runCli(import.meta.main, async () => {
    const args = cli("msvc_preprocess_replay.ts --cache PATH --index FILE --output NEW_DIRECTORY [--runtime-root PATH] [--native-list FILE]", {
        cache: { type: "string" }, index: { type: "string" }, output: { type: "string" },
        "runtime-root": { type: "string" }, "native-list": { type: "string" },
    });
    if (!args) return 0;
    assert.equal(process.platform, "win32");
    assert.equal(process.arch, "x64");
    const cache = resolve(args.required("cache"));
    const index = resolve(args.required("index"));
    const output = resolve(args.required("output"));
    const runtime = resolve(args.values["runtime-root"] ?? repositoryRoot);
    const source = join(output, "source");
    const temp = join(output, "tmp");
    newDirectory(output);
    mkdirSync(source);
    mkdirSync(temp);
    const env = { ...process.env, TMP: temp, TEMP: temp, TMPDIR: temp };
    assert.ok(!env.CL && !env._CL_, "MSVC options must come from the recorded command");
    const rows = readFileSync(index, "utf8").trimEnd().split(/\r?\n/).map(line => line.split("\t"));
    const packed = rows[0][0] === "zeo-cg-index-v4";
    assert.ok(packed || rows[0][0] === "zeo-cg-index-v3", "unknown generated index schema");
    const packs = new GeneratedPackReader(cache);
    const names = [];
    for (const row of rows.slice(1)) {
        const [kind, name, , expected] = row;
        if (packed && kind === "pack") {
            packs.begin(parseGeneratedPack(row));
            continue;
        }
        if (kind !== "unit") {
            packs.finish();
            continue;
        }
        assert.match(name, /^(?:program|zeo_[a-z0-9_]+)\.c$/);
        assert.match(expected, /^[0-9a-f]{64}$/);
        const bytes = packs.take(expected);
        if (bytes) writeFileSync(join(source, name), bytes);
        else {
            const blob = join(cache, "generated", `${expected}.c`);
            assert.equal(digest(blob), expected, `invalid retained source for ${name}`);
            copyFileSync(blob, join(source, name));
        }
        names.push(name);
    }
    packs.finish();
    assert.ok(names.length > 48);
    assert.equal(new Set(names).size, names.length);

    const ref = [];
    const batches = [];
    const flags = ["/nologo", "/std:c17", "/utf-8", "/Z7", "/O2", "/fp:strict", "/P", "/EP"];
    const roots = [`/I${runtime}/compiler/src/native`, `/I${runtime}/src/codegen/runtime`];
    const nativeSources = args.values["native-list"]
        ? readFileSync(args.values["native-list"], "utf8").trimEnd().split(/\r?\n/).map(path => resolve(path))
        : [];
    const jobs = [];
    for (let first = 0; first < names.length; first += 48) {
        jobs.push({ kind: "generated", first, sources: names.slice(first, first + 48) });
    }
    for (const [first, path] of nativeSources.entries()) jobs.push({ kind: "native", first, sources: [path] });
    const report = { schema: 1, index: digest(index), flags, roots, units: names.length,
        native: nativeSources.map(path => ({ path, sha256: digest(path) })), batches };
    const receipt = join(output, "receipt.json");
    for (const sweep of ["initial", "replay"]) {
        for (const [job, { kind, first, sources }] of jobs.entries()) {
            const stage = join(output, `${sweep}-${kind}-${first}`);
            mkdirSync(stage);
            const argv = ["cl.exe", ...flags, `/Fi${stage}/`, ...roots, ...sources.map(name => `/Tc${name}`)];
            const result = await capture(argv, stage, 45, env, source);
            assert.ok(validBuild(result), readFileSync(result.stderr, "utf8").slice(-2000));
            const files = readdirSync(stage).filter(name => name.endsWith(".i"));
            assert.equal(files.length, sources.length);
            const hashes = files.map(name => [name, digest(join(stage, name))]);
            if (sweep === "initial") ref.push(hashes);
            else assert.deepEqual(hashes, ref[job], `preprocessor transcript changed for ${kind} batch ${first}`);
            const bytes = files.reduce((total, name) => total + statSync(join(stage, name)).size, 0);
            batches.push({ sweep, kind, first, units: files.length, elapsed_seconds: result.wall_seconds, bytes });
            writeFileSync(receipt, JSON.stringify(report, null, 2) + "\n");
        }
        for (const kind of ["generated", "native"]) {
            const measured = batches.filter(batch => batch.sweep === sweep && batch.kind === kind);
            if (!measured.length) continue;
            const seconds = measured.reduce((sum, batch) => sum + batch.elapsed_seconds, 0);
            const bytes = measured.reduce((sum, batch) => sum + batch.bytes, 0);
            console.log(`${sweep} ${kind} ${seconds.toFixed(3)} s across ${measured.length} processes and ${bytes} transcript bytes`);
        }
    }
    return 0;
});
