import { cpSync, realpathSync } from "node:fs";
import { arch, release } from "node:os";
import { basename, delimiter, dirname, isAbsolute, join, resolve, sep } from "node:path";
import { extractTar, inventory } from "./archive.ts";
import * as io from "./bootstrap-host-io.ts";
import * as snapshot from "./bootstrap-snapshot.ts";
import {
    assertNewDirectory, bytes, command, copy, digest, direct, Evidence, EXE, isFile, jobs, json, mkdir,
    normalized, parents, read, require, same, saveSorted, sha, which, WINDOWS, write, type Env, type Inventory,
} from "./common.ts";
import * as corpus from "./corpus.ts";

export function readIndex() {
    const index = json<snapshot.SnapshotIndex>(snapshot.INDEX);
    require(index.format === 1 && same(Object.keys(index.hosts).sort(), Object.keys(snapshot.HOSTS).sort()),
        "Unexpected snapshot index");
    return index;
}

function archiveName(index: snapshot.SnapshotIndex, host: string) {
    return `zeo-bootstrap-v1-${host}-${index.source_revision.slice(0, 12)}.tar`;
}

export function unpackVerified(archive: string, checksum: string, destination: string) {
    const source = bytes(archive);
    require(sha(source) === checksum, "Archive SHA-256 mismatch: " + basename(archive));
    mkdir(destination);
    extractTar(source, destination);
}

async function hydrate(cache: string) {
    const pins = [
        ["zeo-std", "0.2.11", "9cc9a310c79bf79b70ec1ab40b5334b404a3dc6b130e38e50022aaa9698ff351"],
        ["zeo-core", "0.2.7", "4bc2a5af51f8ff9e250432a8b59246268a9a546015fb6bc668d51e7a5110d0e9"],
    ];
    for (const [name, version, checksum] of pins) {
        const filename = `${name}-${version}.tar.gz`;
        const url = `https://github.com/ctxshift/zeo-stdlib/releases/download/${name}-v${version}/${filename}`;
        const archive = join(dirname(cache), filename);
        const response = await fetch(url, { signal: AbortSignal.timeout(120_000) });
        require(response.ok && response.body, `Could not download ${url}: ${response.status}`);
        const chunks: Uint8Array[] = [];
        let size = 0;
        for await (const chunk of response.body) {
            size += chunk.length;
            require(size <= 64 * 1024 * 1024, "Package archive exceeds download limit: " + filename);
            chunks.push(chunk);
        }
        write(archive, Buffer.concat(chunks, size), { flag: "wx" });
        parents(join(cache, "zeo", name));
        unpackVerified(archive, checksum, join(cache, "zeo", name, version));
    }
}

async function prepare(bundles: string, suppliedCache: string | undefined, index: snapshot.SnapshotIndex, out: string) {
    const cache = suppliedCache ? realpathSync(suppliedCache) : join(out, "packages");
    if (!suppliedCache) await hydrate(cache);
    const archives = join(out, "archives");
    mkdir(archives);
    for (const [host, entry] of Object.entries(index.hosts)) {
        const bundle = join(bundles, "bootstrap-host-io-" + host, "h0/bundle");
        const packed = join(out, host);
        mkdir(packed);
        snapshot.pack({ bundle, bundleSha256: entry.host_io_manifest_sha256, revision: index.source_revision, packageCache: cache }, packed);
        const name = archiveName(index, host);
        const archive = join(packed, name);
        require(digest(archive) === entry.archive_sha256, "Indexed archive mismatch: " + host);
        require(digest(join(packed, "snapshot/snapshot.json")) === entry.manifest_sha256, "Indexed manifest mismatch: " + host);
        copy(archive, join(archives, name));
    }
}

export function checkToolPath(path: string) {
    for (const name of ["rustc", "cargo", "zeo", "zeo-dev", "lean", "lake", "elan"]) {
        require(!which(name, path), "Fallback tool on offline PATH: " + name);
    }
}

function offlineTools(out: string, evidence: Evidence) {
    const cc = io.tool(WINDOWS ? "cl.exe" : process.env.CC ?? "cc");
    const cmake = io.tool("cmake");
    const ninja = io.tool("ninja");
    const env = io.offlineEnvironment(cc, out);
    const directories = [dirname(cmake), dirname(ninja), ...env.PATH!.split(delimiter)];
    env.PATH = [...new Set(directories)].join(delimiter);
    if (!WINDOWS) env.CC = cc;
    checkToolPath(env.PATH);
    evidence.record("environment", env);
    evidence.record("node", { executable: process.execPath, version: process.version });
    const options = { cwd: out, env };
    if (WINDOWS) {
        evidence.run("linker", [join(dirname(cc), "link.exe"), "/?"], { ...options, codes: [0, 1100] });
    } else if (process.platform === "darwin") {
        evidence.run("linker", ["/usr/bin/ld", "-v"], { ...options, codes: [0, 1] });
        evidence.run("sdk", ["/usr/bin/xcrun", "--show-sdk-version"], options);
    } else {
        const linker = evidence.run("linker-path", [cc, "-print-prog-name=ld"], options).stdout.toString().trim();
        const path = which(linker, env.PATH);
        require(path, "Required linker unavailable: " + linker);
        evidence.run("linker", [path, "--version"], options);
        evidence.run("sdk", ["/usr/bin/getconf", "GNU_LIBC_VERSION"], options);
    }
    return env;
}

function projectProbe(fixture: string, std: snapshot.SnapshotPackage) {
    const manifest = join(fixture, "package.toml");
    write(manifest, snapshot.replaceOnce(normalized(bytes(manifest)).toString(),
        'std = { registry = "zeo",', 'std = { registry = "bootstrap",'));
    const lock = join(fixture, "package.lock");
    const data = normalized(bytes(lock)).toString();
    require(data.split(std.published_id).length === 3, "Unexpected probe Std lock references");
    write(lock, snapshot.replaceOnce(data.replaceAll(std.published_id, std.id!),
        `source = "registry:zeo"\ncontent-hash = "${std.published_content_hash}"`,
        `source = "registry:bootstrap"\ncontent-hash = "${std.content_hash}"`));
}

export function developmentArgs(args: string[], output: string, runtime: string) {
    const command = args[0];
    if (command === "build" || command === "emit-c") {
        const cache = args.indexOf("--cache-dir");
        require(cache >= 0, "Missing corpus cache argument");
        args.splice(cache, 2);
    }
    if (command === "emit-c") {
        args.splice(2, 2);
        const flags: string[] = [];
        for (const name of ["--profile", "--runtime-checks", "--float-mode"]) {
            const position = args.indexOf(name);
            if (position >= 0) flags.push(...args.splice(position, 2));
        }
        args.splice(2, 0, output, ...flags);
    }
    if (command === "build" || command === "test") {
        const diagnostic = args.findIndex(arg => arg.startsWith("--diagnostic-format="));
        args.splice(diagnostic >= 0 ? diagnostic : args.length, 0, "--runtime-root", runtime, "--no-cache");
    }
    return args;
}

function runEmittedProgram(root: string, generated: string, out: string, env: Env, evidence: Evidence) {
    const hashes = snapshot.emittedFiles(generated);
    const units = Object.keys(hashes).filter(name => name.endsWith(".c")).map(name => join(generated, name));
    const includes = ["source/compiler/src/native", "source/src/codegen/runtime"].map(name => join(root, name));
    const cwd = join(out, "native-witness");
    mkdir(cwd);
    const binary = join(cwd, "app" + EXE);
    const cc = WINDOWS ? io.tool("cl.exe", env.PATH) : env.CC!;
    const flags = WINDOWS
        ? ["/nologo", "/std:c17", "/utf-8", "/fp:strict", "/MT", "/Fe" + binary, ...includes.map(dir => "/I" + dir)]
        : ["-std=c17", "-ffp-contract=off", "-frounding-math", "-fexcess-precision=standard", "-o", binary, ...includes.map(dir => "-I" + dir)];
    evidence.run("compile-emitted", [cc, ...flags, ...units], { cwd, env });
    const result = evidence.run("run-emitted", [binary], { cwd, env });
    require(!result.stdout.length && !result.stderr.length, "Unexpected output from emitted corpus executable");
    evidence.record("emitted-program", { c: hashes, sha256: digest(binary) });
}
const CORPUS_PATHS = `invalid/package.toml
invalid/src/app/main.zeo
probe/package.lock
probe/package.toml
probe/reject/borrowed_node.zeo
probe/reject/incomplete_match.zeo
probe/reject/integer_width.zeo
probe/reject/live_region.zeo
probe/reject/missing_cleanup.zeo
probe/reject/missing_module.zeo
probe/reject/recursive_value.zeo
probe/src/driver/child.zeo
probe/src/driver/files.zeo
probe/src/driver/main.zeo
probe/src/expression/parse.zeo
probe/src/expression/tree.zeo
probe/src/expression/tree_test.zeo
runtime/trap.zeo
valid/package.toml
valid/src/app/counter.zeo
valid/src/app/counter_test.zeo
valid/src/app/main.zeo
valid/src/testing/testing.zeo
valid/src/tests/api/main.zeo
verification/README.md
verification/package.toml
verification/proofs/flag.caller_precondition.lean
verification/proofs/flag_round_trip.lean
verification/proofs/flag_round_trip.witness.lean
verification/proofs/flag_wire_codes.lean
verification/proofs/flag_wire_codes.witness.lean
verification/proofs/inline_bit_is_binary.lean
verification/proofs/inline_bit_is_binary.witness.lean
verification/proofs/next_code.requires_witness.lean
verification/proofs/next_code.total_correctness.lean
verification/proofs/paired_true_bit.lean
verification/proofs/paired_true_bit.witness.lean
verification/qualify.py
verification/src/app/main.zeo
verification/src/decode/flag.zeo
verification/src/encode/flag.zeo
verification/src/encode/flag_law.zeo
verification/src/laws/roundtrip/check.zeo
verification/src/laws/wire/check.zeo
verification/src/wire_spec/codes.zeo`.split(/\s+/).sort();

export function checkFixturePaths(inputs: corpus.Fixtures) {
    const actual = Object.entries(inputs).flatMap(([fixture, files]) => Object.keys(files).map(name => `${fixture}/${name}`)).sort();
    const paths = new Set(CORPUS_PATHS);
    const available = new Set(actual);
    const differences = [...actual.filter(name => !paths.has(name)), ...CORPUS_PATHS.filter(name => !available.has(name))].sort();
    require(!differences.length, "Unexpected corpus path differences: " + differences.join(", "));
}

export function abnormalExit(name: string, code: number | null) {
    return code === null || (!name.endsWith("-run") && code !== 0 && code !== 1);
}

function verifyCorpus(compiler: string, root: string, record: snapshot.SnapshotRecord, out: string, env: Env, evidence: Evidence) {
    const fixtures = join(out, "fixtures");
    const inputs = corpus.prepareFixtures(fixtures);
    projectProbe(join(fixtures, "probe"), record.dependencies.packages["zeo-std"]);
    inputs.probe = corpus.inventory(join(fixtures, "probe"));
    checkFixturePaths(inputs);
    const lane = join(out, "corpus");
    const result = corpus.runCorpus(compiler, lane, fixtures, inputs, join(root, "packages"), 180,
        { ...env, TMP: out, TEMP: out, TMPDIR: out },
        (args, output) => developmentArgs(args, output, join(root, "source")),
        [[lane, "<corpus>"], [out, "<witnesses>"], [root, "<snapshot>"]]);
    const { results, failures, kinds } = result;
    const witnesses = ["valid-check", "valid-emit", "invalid-check", "invalid-emit-c"];
    const failedName = (failure: string) => failure.split(":", 1)[0];
    const failed = new Set(failures.map(failedName));
    const blockers = [...new Set([
        ...Object.entries(results).filter(([name, value]) => abnormalExit(name, value.exit)).map(([name]) => name),
        ...witnesses.filter(name => failed.has(name) || !Object.hasOwn(results, name)),
    ])].sort();
    const parity = failures.filter(failure => Object.hasOwn(results, failedName(failure)) && !blockers.includes(failedName(failure)));
    const integrity = failures.filter(failure => !Object.hasOwn(results, failedName(failure)));
    evidence.record("corpus", { compiler_sha256: digest(compiler), fixture_inputs: inputs,
        observed: Object.fromEntries(Object.entries(results).map(([name, value]) => [name, value.exit])),
        required_bootstrap_witnesses: witnesses.sort(), bootstrap_blockers: blockers, parity_failures: parity, integrity_failures: integrity });
    require(!blockers.length && !integrity.length, "Bootstrap corpus requirements failed. See " + evidence.directory);
    runEmittedProgram(root, join(lane, "outputs/valid-emit"), out, env, evidence);
    console.log(`Shared corpus: ${Object.keys(results).length} observations, ${parity.length} parity failures`);
    return { results, kinds, inputs, parity };
}

function commandMetadata(receipt: string, locations: [string, string][], executable: string) {
    const data = json<{ command: string[]; cwd: string; exit: number }>(receipt);
    function relocate(value: string) {
        const index = value.startsWith("-D") ? value.indexOf("=") + 1 : 0;
        const argument = value.slice(index);
        for (const [path, logical] of locations) {
            if (argument === path || argument.startsWith(path + sep)) {
                return value.slice(0, index) + logical + argument.slice(path.length).split(sep).join("/");
            }
        }
        return value;
    }
    return { command: [executable, ...data.command.slice(1).map(relocate)], cwd: relocate(data.cwd), exit: data.exit };
}

export function emissionMetadata(path: string, root: string, manifest: string) {
    return { format: 1, snapshot_manifest_sha256: manifest,
        emit: commandMetadata(join(path, "evidence/emit-c.json"), [[path, "<output>"], [root, "<snapshot>"]], "<predecessor>") };
}

export function toolIdentity(path: string) {
    const result: Record<string, string> = { launcher: digest(path) };
    const shim = path.replace(/\.exe$/i, ".shim");
    if (/\.exe$/i.test(path) && isFile(shim)) {
        const match = /^path\s*=\s*"([^"]+)"\s*$/m.exec(read(shim).replace(/^\uFEFF/, ""));
        require(match && isAbsolute(match[1]), "Unknown tool shim: " + shim);
        result.shim = digest(shim);
        result.target = digest(match[1]);
    }
    return result;
}

function buildMetadata(stage: string, root: string) {
    const configure = join(stage, "evidence/configure.json");
    const { command } = json<{ command: string[] }>(configure);
    const tools = {
        cmake: command[0],
        ...Object.fromEntries([["cc", "-DCMAKE_C_COMPILER="], ["ninja", "-DCMAKE_MAKE_PROGRAM="]].map(([name, prefix]) => {
            const option = command.find(arg => arg.startsWith(prefix));
            require(option, "Missing configure option: " + prefix);
            return [name, option.slice(prefix.length)];
        })),
    };
    const locations: [string, string][] = [[stage, "<output>"], [root, "<snapshot>"],
        ...Object.entries(tools).map(([name, path]): [string, string] => [path, `<${name}>`])];
    return {
        tools: Object.fromEntries(Object.entries(tools).map(([name, path]) => [name, toolIdentity(path)])),
        versions: Object.fromEntries(Object.keys(tools).map(name => [name,
            ["stdout", "stderr"].map(stream => digest(join(stage, "evidence", name + "." + stream)))])),
        configure: commandMetadata(configure, locations, "<cmake>"),
        build: commandMetadata(join(stage, "evidence/build.json"), locations, "<cmake>"),
    };
}

function buildEnvironment(stage: string) {
    const env = json<Env>(join(stage, "evidence/environment.json"));
    for (const key of ["TMP", "TEMP", "TMPDIR"]) {
        require(env[key] === stage, `${basename(stage)} has no private ${key} directory`);
        delete env[key];
    }
    return env;
}

export function differences(reference: Inventory, candidate: Inventory) {
    return {
        missing: Object.keys(reference).filter(name => !Object.hasOwn(candidate, name)).sort(),
        extra: Object.keys(candidate).filter(name => !Object.hasOwn(reference, name)).sort(),
        changed: Object.keys(reference).filter(name => Object.hasOwn(candidate, name) && reference[name] !== candidate[name]).sort(),
    };
}

export function compareArtifacts(reference: Inventory, candidate: Inventory) {
    const result = differences(reference, candidate);
    require(Object.values(result).every(paths => !paths.length), "Fixed-point artifact mismatch: " + JSON.stringify(result));
}

export function mismatchControls(source: string, reference: Inventory, out: string) {
    const control = join(out, "mismatch-control");
    cpSync(join(source, "generated-c"), join(control, "generated-c"), { recursive: true });
    copy(join(source, "emission.json"), join(control, "emission.json"));
    const results: Inventory = {};
    for (const [name, delta] of [["generated-c/zeo_program.h", "\n/* mismatch */\n"], ["emission.json", " "]]) {
        const path = join(control, name);
        const original = bytes(path);
        write(path, Buffer.concat([original, Buffer.from(delta)]));
        const candidate = inventory(control);
        try {
            compareArtifacts(reference, candidate);
            throw Error("Fixed-point comparison accepted altered " + name);
        } catch (error) {
            require(error instanceof Error && error.message.startsWith("Fixed-point artifact mismatch:"), String(error));
            require(same(differences(reference, candidate), { missing: [], extra: [], changed: [name] }),
                "Mismatch control affected unexpected artifacts: " + name);
            results[name] = error.message;
        }
        write(path, original);
    }
    compareArtifacts(reference, inventory(control));
    return results;
}

function saveMetadata(path: string, data: unknown) {
    saveSorted(path, data);
    return digest(path);
}

function emissionInventory(path: string, root: string, manifest: string) {
    const generated = snapshot.emittedFiles(join(path, "generated-c"));
    const result: Inventory = { "generated-c": "directory" };
    for (const [name, checksum] of Object.entries(generated)) result["generated-c/" + name] = checksum;
    result["emission.json"] = saveMetadata(join(path, "emission.json"), emissionMetadata(path, root, manifest));
    return result;
}

export function requireParity(failures: string[], bootstrapOnly: boolean) {
    require(bootstrapOnly || !failures.length, "Full corpus failed. See evidence/corpus-comparison.json");
}

function replay(archivePath: string, index: snapshot.SnapshotIndex, out: string, count: number, bootstrapOnly: boolean) {
    const host = io.host();
    const entry = index.hosts[host];
    const archive = realpathSync(archivePath);
    const evidence = new Evidence(join(out, "evidence"));
    evidence.record("archive", { host, machine: arch(), os_release: release(), index_sha256: digest(snapshot.INDEX),
        source_revision: index.source_revision, path: archive, ...entry });
    const binary = "build/bin/zeo-dev" + EXE;
    const stages = Array.from({ length: 3 }, (_, number) => join(out, "stage" + number));
    const roots = Array.from({ length: 4 }, (_, number) => join(out, "src" + number));
    const builds: string[] = [];
    let env!: Env;
    let record!: snapshot.SnapshotRecord;
    for (const [number, root] of roots.entries()) {
        unpackVerified(archive, entry.archive_sha256, root);
        record = snapshot.verified(root, entry.manifest_sha256);
        require(record.host === host && record.source_revision === index.source_revision,
            "Snapshot host or revision does not match the index");
        if (number === 0) env = offlineTools(out, evidence);
        if (number === 3) break;
        const stage = stages[number];
        const tool = [process.execPath, join(import.meta.dirname, "bootstrap-snapshot.ts"), "build",
            "--snapshot", root, "--manifest-sha256", entry.manifest_sha256, "--jobs", String(count), "--out", stage];
        if (number > 0) tool.push("--stage0", join(stages[number - 1], binary));
        const programs = { cmake: "cmake", ninja: "ninja", cc: env.CC ?? "cl.exe" };
        const before = Object.fromEntries(Object.entries(programs).map(([name, program]) =>
            [name, toolIdentity(io.tool(program, env.PATH))]));
        evidence.run(basename(stage), tool, { cwd: out, env, timeout: 1800 });
        const metadata = buildMetadata(stage, root);
        require(same(before, metadata.tools), "Tool changed during " + basename(stage));
        if (number) builds.push(saveMetadata(join(stage, "build-inputs.json"), metadata));
    }
    const emitted = join(out, "stage2-emission");
    mkdir(emitted);
    const emission = new Evidence(join(emitted, "evidence"));
    const producer = join(stages[2], binary);
    emission.record("producer", { path: producer, sha256: digest(producer) });
    const generated = join(emitted, "generated-c");
    mkdir(generated);
    snapshot.emit(emission, producer, roots[3], generated,
        io.offlineEnvironment(io.tool(WINDOWS ? "cl.exe" : env.CC!, env.PATH), emitted, env));

    const indexed = snapshot.emittedFiles(join(roots[0], "c"));
    const outputs = [...stages.slice(1), emitted];
    const inventories = outputs.map((path, index) => emissionInventory(path, roots[index + 1], entry.manifest_sha256));
    const binaries = Object.fromEntries(stages.map(stage => [basename(stage), digest(join(stage, binary))]));
    const sameEnvironment = same(buildEnvironment(stages[1]), buildEnvironment(stages[2]));
    evidence.record("stages", { binaries, same_build_environment: sameEnvironment, indexed_c: indexed,
        emissions: Object.fromEntries(stages.map((path, i) => [basename(path), inventories[i]])),
        build_metadata: Object.fromEntries(stages.slice(1).map((path, i) => [basename(path), builds[i]])) });
    for (const path of outputs) compareArtifacts(indexed, snapshot.emittedFiles(join(path, "generated-c")));
    for (const candidate of inventories.slice(1)) compareArtifacts(inventories[0], candidate);
    require(builds[0] === builds[1], "Fixed-point native build metadata mismatch");
    require(sameEnvironment, "Fixed-point SDK or subprocess environment mismatch");
    evidence.record("mismatch-controls", mismatchControls(emitted, inventories[2], out));

    const [left, right] = [1, 2].map(number => {
        const lane = join(stages[number], "witnesses");
        mkdir(lane);
        return verifyCorpus(join(stages[number], binary), roots[number], record, lane, env, new Evidence(join(lane, "evidence")));
    });
    const comparison = corpus.compare(left.results, right.results, { ...left.kinds, ...right.kinds });
    evidence.record("corpus-comparison", { ...comparison, same_inputs: same(left.inputs, right.inputs),
        stage1_parity_failures: left.parity, stage2_parity_failures: right.parity });
    require(same(left.inputs, right.inputs) && same(left.kinds, right.kinds) && !Object.keys(comparison.mismatches).length,
        "Fixed-point corpus observations differ between Stage 1 and Stage 2");
    require(same(left.parity, right.parity), "Fixed-point corpus oracle results differ between Stage 1 and Stage 2");
    for (const stage of stages) {
        require(digest(join(stage, binary)) === binaries[basename(stage)], basename(stage) + " executable changed during corpus replay");
    }
    for (const root of roots) snapshot.verified(root, entry.manifest_sha256);
    requireParity(left.parity, bootstrapOnly);
    evidence.record("qualified", { host, source_revision: record.source_revision, bootstrap_only: bootstrapOnly,
        fixed_point: true, full_corpus_passed: !left.parity.length });
}

export async function main([mode, ...args]: string[]): Promise<number> {
    if (mode === "--help" || mode === "-h" || args.includes("--help") || args.includes("-h")) {
        console.log(`Usage: qualify-bootstrap-snapshot prepare --bundles DIR --out DIR [--package-cache DIR]
       qualify-bootstrap-snapshot replay --archive FILE --out DIR [--jobs N] [--bootstrap-only]`);
        return 0;
    }
    try {
        const index = readIndex();
        if (mode === "prepare") {
            const values = command(args, ["bundles", "out"], ["package-cache"]);
            const out = resolve(values.out);
            assertNewDirectory(out);
            await prepare(values.bundles, values["package-cache"] as string | undefined, index, out);
        } else {
            require(mode === "replay", "Expected prepare or replay");
            const values = command(args, ["archive", "out"], ["jobs"], ["bootstrap-only"]);
            const count = jobs(values.jobs, 4);
            const out = resolve(values.out);
            assertNewDirectory(out);
            replay(values.archive, index, out, count, Boolean(values["bootstrap-only"]));
        }
        return 0;
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        return 1;
    }
}
direct(import.meta, main);
