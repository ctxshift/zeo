import { copyFileSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, realpathSync,
    renameSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, win32, posix } from "node:path";
import { HOSTS, cliOptions, equal, errorText, fullMatch, hex, isObject, isWithin, keysAre, lines, machine,
    numeric, own, parseJson, posixRelative, readFields, readText, require, resolvedOutput, sha, shaBytes,
    subset, system, utf8, windows, type Host } from "./evidence.ts";
import * as corpus from "./corpus.ts";

const EXE = windows ? "zeo-dev.exe" : "zeo-dev";
const COUNT = 52;
const GENERATED = /zeo_(?:entry\.c|program\.h|unit_[0-9]+\.c)/;
const FLAGS = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict",
    "--target", "zeo-dev", "--locked", "--package-cache"];
const METADATA = "emission.json";
const MANIFEST = "proof/manifest.json";
const REPORT = "proof/report.json";
const PRODUCER = "zeo_executable_sha256";
const PROOF_CASES = new Set([...corpus.corpus()].filter(step => step.artifact === "proof").map(step => step.name));
const PROVENANCE_CONTROLS = ["manifest-producer", "report-producer", "manifest-digest"];
const PROOF_CONTROLS = [...PROVENANCE_CONTROLS, "proof-metadata", "proof-json-bytes", "lean-bytes"];
const STAGES = ["stage1", "stage2"] as const;

function checkedCopy(source: string, destination: string, expected: string) {
    require(lstatSync(source, { throwIfNoEntry: false })?.isFile() && sha(source) === expected,
        "Digest mismatch or missing regular file: " + source);
    copyFileSync(source, destination);
    require(sha(destination) === expected, "Copied bytes changed: " + source);
}

function readReceipt(path: string) {
    const receipt = readFields(path, true);
    require(hex(receipt.revision, 40), "Invalid source revision in receipt");
    require(own(HOSTS, receipt.host), "Missing or invalid host in receipt");
    for (const key of ["source_archive_sha256", "stage0_archive_sha256", "compiler_lock_sha256",
        "fixed_point_sha256", "stage0_sha256", "bridge_sha256", "stage1_sha256", "stage2_sha256"]) {
        require(hex(receipt[key]), "Invalid receipt digest: " + key);
    }
    return receipt;
}

export function generatedFiles(directory: string) {
    require(corpus.isDirectory(directory), "Missing generated directory: " + directory);
    const files = corpus.inventory(directory, { directories: true });
    const names = Object.keys(files);
    require(subset(["zeo_entry.c", "zeo_program.h"], names) && names.some(name => name.startsWith("zeo_unit_"))
        && names.every(name => fullMatch(GENERATED, name) && (files[name]?.bytes ?? 0) > 0),
        "Unexpected generated C inputs: " + directory);
    return files;
}

export function inventoryText(files: corpus.FileInventory) {
    return Object.keys(files).sort().map(name => files[name]!.sha256 + "  " + name + "\n").join("");
}

export function stageInventory(path: string, files: corpus.FileInventory) {
    const data = readFileSync(path);
    require(utf8(data).replace(/\r\n/g, "\n") === inventoryText(files), "C inventory does not match " + basename(path));
    return shaBytes(data);
}

export function emissionMetadata(receipt: Record<string, string>, packages: corpus.FileInventory, manifestDigest: string) {
    return {
        revision: receipt.revision, host: receipt.host, source_archive_sha256: receipt.source_archive_sha256,
        stage0_archive_sha256: receipt.stage0_archive_sha256, compiler_lock_sha256: receipt.compiler_lock_sha256,
        argv: ["<producer>", "emit-c", "bundle/compiler/package.toml", "<generated>", ...FLAGS, "bundle/packages"],
        package_inventory_sha256: corpus.fileInventorySha256(packages), source_manifest_sha256: manifestDigest,
    };
}

export function emissionCommands(path: string) {
    const commands = lines(readText(path, true)).filter(line => line.startsWith("-- ") &&
        (line.includes(";emit-c;") || /[\\/]stage-bridge[\\/]bin[\\/]zeo-dev(?:\.exe)?(?:;|$)/i.test(line)))
        .map(line => line.slice(3).split(";"));
    require(commands.length === 4, "Expected the bridge and three compiler emissions in install.stdout");
    const paths = windows ? win32 : posix;
    const seed = commands[0][0];
    const original = paths.dirname(paths.dirname(paths.dirname(seed)));
    require(paths.isAbsolute(seed) && (!windows || paths.parse(seed).root.length > 1)
        && original !== paths.dirname(paths.dirname(seed)),
        "Installer did not log absolute emission paths");
    for (const [index, command] of commands.entries()) {
        const producer = ["0", "-bridge", "1", "2"][index];
        const executable = paths.join(original, "stage" + producer, "bin", EXE);
        const expected = producer === "-bridge" ? [executable] : [executable, "emit-c",
            paths.join(original, producer === "0" ? "emitter/compiler/package.toml" : "bundle/compiler/package.toml"),
            paths.join(original, producer === "0" ? "stage-bridge-c" : "stage" + index + "-c"),
            ...FLAGS, paths.join(original, "bundle/packages")];
        const norm = (value: string, index: number) => windows && [0, 2, 3, expected.length - 1].includes(index)
            ? value.replace(/\//g, "\\").toLowerCase() : value;
        require(equal(command.map(norm), expected.map(norm)), "Unexpected Stage " + producer + " emission command");
    }
}

export function mismatches(reference: string, candidate: string) {
    const left = corpus.inventory(reference, { directories: true });
    const right = corpus.inventory(candidate, { directories: true });
    return [...new Set([...Object.keys(left), ...Object.keys(right)])].sort().filter(name => !equal(left[name], right[name]));
}

export function controls(reference: string, candidate: string, evidence: string) {
    const scratch = join(dirname(evidence), "control-work");
    corpus.copyTree(candidate, scratch);
    const generated = join(scratch, "generated-c");
    const unit = readdirSync(generated).filter(name => name.startsWith("zeo_unit_")).sort()
        .map(name => join(generated, name)).map(path => ({ path, size: statSync(path).size }))
        .sort((a, b) => a.size - b.size)[0].path;
    return Object.fromEntries([["c-unit", unit], ["header", join(generated, "zeo_program.h")],
        ["metadata", join(scratch, METADATA)]].map(([label, path]) => {
        const relative = posixRelative(scratch, path);
        const original = readFileSync(path);
        if (label === "metadata") {
            const altered = parseJson(original);
            altered.argv[altered.argv.indexOf("--runtime-checks") + 1] = "off";
            writeFileSync(path, corpus.reportBytes(altered));
        } else {
            writeFileSync(path, Buffer.concat([original, Buffer.from("\n/* deliberate qualification mismatch */\n")]));
        }
        copyFileSync(path, join(evidence, "control-" + basename(path)));
        const actual = mismatches(reference, scratch);
        writeFileSync(path, original);
        return [label, { changed: relative, mismatches: actual, rejected: equal(actual, [relative]) }];
    }));
}

export function verifyEmissions(build: string, replayEvidence: string, evidence: string, receipt: Record<string, string>,
    packageInputs: corpus.FileInventory, report: any) {
    emissionCommands(join(replayEvidence, "install.stdout"));
    copyFileSync(join(replayEvidence, "install.stdout"), join(evidence, "install.stdout"));
    for (const [index, stage] of STAGES.entries()) {
        const emitted = "stage" + (index + 2) + "-c";
        const source = join(build, emitted);
        const inventoryName = emitted + ".sha256";
        const files = generatedFiles(source);
        const retained = join(evidence, inventoryName);
        copyFileSync(join(build, inventoryName), retained);
        const inventoryHash = stageInventory(retained, files);
        report.stages[stage].inventory_sha256 = inventoryHash;
        require(inventoryHash === receipt.fixed_point_sha256,
            inventoryName + " raw digest does not match fixed_point_sha256 in receipt");
        const destination = join(evidence, stage + "-emission");
        mkdirSync(destination);
        corpus.copyTree(source, join(destination, "generated-c"));
        require(equal(generatedFiles(join(destination, "generated-c")), files), emitted + ": copy changed emitted files");
        const metadata = emissionMetadata(receipt, packageInputs, sha(join(build, "bundle/compiler/package.toml")));
        writeFileSync(join(destination, METADATA), corpus.reportBytes(metadata));
        Object.assign(report.stages[stage], { emitted_tree: emitted, files, metadata_sha256: sha(join(destination, METADATA)) });
    }
    const first = join(evidence, "stage1-emission");
    const second = join(evidence, "stage2-emission");
    report.emission_mismatches = mismatches(first, second);
    if (!report.emission_mismatches.length) report.corruption_controls = controls(first, second, evidence);
}

function maskDigest(data: Buffer, field: string, identity: string, count: number) {
    const pattern = new RegExp('("' + field + '"[ \\t\\r\\n\\v\\f]*:[ \\t\\r\\n\\v\\f]*")' + identity + '(")', "g");
    let matches = 0;
    const masked = data.toString("latin1").replace(pattern, (_match, prefix, suffix) => {
        matches++;
        return prefix + "x".repeat(64) + suffix;
    });
    require(matches === count, "Unexpected number of proof provenance fields: " + field);
    return Buffer.from(masked, "latin1");
}

export function verifyProof(output: string, observation: corpus.Observation, identity: string): corpus.Observation {
    const files = corpus.inventory(output);
    require(equal(files, observation.files), "Retained proof files differ from the corpus observation");
    const payload = corpus.proofPayload(output, files, identity);
    const canonicalReport = parseJson(String(payload[REPORT]));
    const hasEnvelope = own(canonicalReport, PRODUCER);
    require(!hasEnvelope || canonicalReport[PRODUCER] === identity, "Proof report producer provenance mismatch");
    delete canonicalReport[PRODUCER];
    const manifest = readFileSync(join(output, MANIFEST));
    const report = readFileSync(join(output, REPORT));
    const maskedReport = maskDigest(maskDigest(report, PRODUCER, identity, 1 + Number(hasEnvelope)),
        "manifest_sha256", shaBytes(manifest), 1);
    payload[MANIFEST] = [String(payload[MANIFEST]), maskDigest(manifest, PRODUCER, identity, 1)];
    payload[REPORT] = [corpus.canonicalJson(canonicalReport), maskedReport];
    return { ...observation, proofPayload: payload };
}

export function verifyProofControls(output: string, baseline: corpus.Observation, identity: string, evidence: string, name: string) {
    const checks: Record<string, unknown> = {};
    const wrong = (identity[0] === "0" ? "1" : "0").repeat(64);
    for (const label of PROOF_CONTROLS) {
        const altered = join(evidence, "proof-controls", name, label);
        corpus.copyTree(output, altered);
        const manifest = join(altered, MANIFEST);
        const report = join(altered, REPORT);
        const document = parseJson(readFileSync(report));
        if (label === "manifest-producer") {
            const inputs = parseJson(readFileSync(manifest));
            inputs[PRODUCER] = wrong;
            corpus.save(manifest, inputs);
            document.inputs = inputs;
            document.manifest_sha256 = sha(manifest);
        } else if (label === "report-producer") {
            document[PRODUCER] = wrong;
        } else if (label === "manifest-digest") {
            document.manifest_sha256 = "0".repeat(64);
        } else if (label === "proof-metadata") {
            document.qualification_control = true;
        }
        const provenance = PROVENANCE_CONTROLS.includes(label);
        if (provenance || label === "proof-metadata") corpus.save(report, document);
        else {
            const path = label === "proof-json-bytes" ? report : join(altered, "proof/Obligations.lean");
            writeFileSync(path, "\n", { flag: "a" });
        }
        let candidate = { ...baseline, files: corpus.inventory(altered) };
        try {
            candidate = verifyProof(altered, candidate, identity);
        } catch (error) {
            const reason = errorText(error);
            checks[label] = { rejected: provenance && reason.includes("provenance"), error: reason };
            continue;
        }
        const comparison = corpus.compare({ [name]: baseline }, { [name]: candidate }, { [name]: "proof" }, true);
        checks[label] = { rejected: !provenance && equal(comparison.mismatches, { [name]: ["files"] }),
            mismatches: comparison.mismatches };
    }
    return checks;
}

type Lane = Awaited<ReturnType<typeof corpus.replay>>;

export function compareLanes(first: Lane, second: Lane, evidence: string, receipt: Record<string, string>, report: any) {
    const kinds = { ...first[2], ...second[2] };
    report.raw_corpus = corpus.compare(first[0], second[0], kinds);
    const proofErrors: Record<string, string> = report.proof_errors = {};
    const checks: Record<string, ReturnType<typeof verifyProofControls>> = report.proof_controls = {};
    const validated = { stage1: { ...first[0] }, stage2: { ...second[0] } };
    for (const stage of STAGES) {
        const values = validated[stage];
        const identity = receipt[stage + "_sha256"];
        for (const name of [...PROOF_CASES].filter(name => own(values, name)).sort()) {
            const key = stage + "/" + name;
            if (!values[name].proofPayload) {
                proofErrors[key] = "Corpus did not validate the proof export";
                continue;
            }
            const output = join(evidence, stage + "-corpus/outputs", name);
            try {
                const checked = verifyProof(output, values[name], identity);
                values[name] = checked;
                if (stage === "stage2") checks[name] = verifyProofControls(output, checked, identity, evidence, name);
            } catch (error) {
                proofErrors[key] = errorText(error);
            }
        }
    }
    const different = receipt.stage1_sha256 !== receipt.stage2_sha256;
    report.corpus = { ...corpus.compare(validated.stage1, validated.stage2, kinds, different && !Object.keys(proofErrors).length),
        artifact_kinds_match: equal(first[2], second[2]) };
}

export async function runLanes(output: string, evidence: string, build: string, payload: string, receipt: Record<string, string>,
    report: any, timeout: number, runner: Pick<typeof corpus, "capture" | "replay"> = corpus) {
    const fixtures = join(output, "fixtures");
    const inputs = report.fixtures = corpus.prepareFixtures(fixtures);
    const runtime = join(output, "tool/share/zeo");
    mkdirSync(runtime, { recursive: true });
    for (const name of ["source", "packages"]) corpus.copyTree(join(payload, name), join(runtime, name));
    copyFileSync(join(payload, "distribution.json"), join(runtime, "distribution.json"));
    const packages = join(runtime, "packages");
    require(equal(corpus.inventory(packages, { directories: true }), report.packages), "Copied offline packages changed");
    const runtimeInputs = corpus.inventory(runtime, { directories: true });
    report.runtime_payload_sha256 = corpus.fileInventorySha256(runtimeInputs);
    const compiler = join(output, "tool/bin", EXE);
    mkdirSync(dirname(compiler));
    const lanes: Partial<Record<typeof STAGES[number], Lane>> = {};
    for (const stage of STAGES) {
        const source = join(build, stage, "bin", EXE);
        const identity = receipt[stage + "_sha256"];
        const lane = report.stages[stage];
        const name = stage + "-corpus";
        const archived = join(output, name);
        try {
            checkedCopy(source, compiler, identity);
            const [result] = await runner.capture([compiler, "--build-info"], output, join(evidence, stage + "-info"), timeout);
            require(result.exit === 0, stage + " --build-info failed");
            const observed = await runner.replay(compiler, output, name, fixtures, inputs, packages, timeout);
            const [values, failures, kinds] = observed;
            const names = Object.keys(values).sort();
            Object.assign(lane, { observations: names.length, observation_names: names, corpus_failures: failures,
                c_inventory_sha256: Object.fromEntries(Object.entries(values).filter(([name]) => kinds[name] === "c")
                    .map(([name, value]) => [name, corpus.fileInventorySha256(value.files)])) });
            require(equal(corpus.inventory(runtime, { directories: true }), runtimeInputs), "Runtime payload changed");
            require(sha(compiler) === identity && sha(source) === identity, stage + " compiler changed during corpus");
            lanes[stage] = observed;
        } catch (error) {
            lane.error = errorText(error);
        } finally {
            if (corpus.isDirectory(archived)) {
                const retained = join(evidence, name);
                mkdirSync(retained);
                for (const part of ["evidence", "outputs", "runtime-cases"]) {
                    if (corpus.isDirectory(join(archived, part))) renameSync(join(archived, part), join(retained, part));
                }
            }
        }
    }
    if (lanes.stage1 && lanes.stage2) compareLanes(lanes.stage1, lanes.stage2, evidence, receipt, report);
}

function inventoryHashes(inventory: corpus.FileInventory, prefix = "") {
    return Object.fromEntries(Object.entries(inventory).map(([name, info]) =>
        [prefix + name.replace(/\/+$/, ""), info ? info.sha256 : "directory"]));
}

export function installedSourceEntries(archive: Record<string, unknown>) {
    const directories = ["compiler", "runtime", "verification"];
    const wasiAssets = ["assets/wasi-wit-0.3.0.tar.gz", "assets/wasi-wit-0.3.1.tar.gz"];
    for (const name of [...directories, "assets"]) {
        require(archive[name] === "directory", "Missing installed source directory in distribution: " + name);
    }
    for (const name of wasiAssets) require(hex(archive[name]), "Missing installed WASI asset in distribution: " + name);
    return Object.entries(archive).filter(([name]) => {
        const group = name.split("/", 1)[0];
        return directories.includes(group) || name === "assets" || wasiAssets.includes(name);
    });
}

export function verifyInstalledSources(source: string, archive: Record<string, unknown>) {
    const hashes = inventoryHashes(corpus.inventory(source, { directories: true }));
    require(equal(hashes, Object.fromEntries(installedSourceEntries(archive))),
        "Installed source payload differs from the verified distribution");
    return hashes;
}

async function qualify(args: Record<string, string>, output: string, evidence: string, report: any, timeout: number) {
    const replay = realpathSync.native(args.replay);
    const build = join(replay, "build");
    const replayEvidence = join(replay, "evidence");
    const payload = join(replay, "active/share/zeo");
    const receiptPath = join(build, "receipt.txt");
    copyFileSync(receiptPath, join(evidence, "receipt.txt"));
    const receipt = report.receipt = readReceipt(receiptPath);
    require(receipt.host === args.host && HOSTS[args.host as Host][0] === system
        && receipt.revision === args.revision && receipt.source_archive_sha256 === args["archive-sha256"],
        "Replay host, source revision or archive digest does not match the declared candidate");
    require(readText(join(replayEvidence, "install.exit")).trim() === "0", "The installer did not record a successful exit");
    require(readFileSync(receiptPath).equals(readFileSync(join(payload, "receipt.txt"))), "Installed receipt differs from build receipt");
    require(sha(join(payload, "stage2-c.sha256")) === receipt.fixed_point_sha256, "Installed fixed-point inventory digest mismatch");
    const distribution = join(build, "bundle/distribution.json");
    const distributionBytes = readFileSync(distribution);
    require(distributionBytes.equals(readFileSync(join(payload, "distribution.json"))), "Installed distribution manifest differs from the bundle");
    copyFileSync(distribution, join(evidence, "distribution.json"));
    const metadata = parseJson(distributionBytes);
    require(isObject(metadata) && numeric(metadata.format) && Number(metadata.format) === 1 && metadata.host === args.host
        && metadata.revision === args.revision && metadata.lock_sha256 === receipt.compiler_lock_sha256
        && metadata.stage0_sha256 === receipt.stage0_archive_sha256, "Distribution manifest does not match the release receipt");
    const lock = "compiler/package.lock";
    require(sha(join(build, "bundle", lock)) === receipt.compiler_lock_sha256
        && sha(join(payload, "source", lock)) === receipt.compiler_lock_sha256, "Compiler lock differs from the release receipt");
    const packages = corpus.inventory(join(payload, "packages"), { directories: true });
    const archive = metadata.payload;
    require(isObject(archive), "Missing distribution payload inventory");
    require(Object.keys(packages).length && equal(packages, corpus.inventory(join(build, "bundle/packages"), { directories: true }))
        && equal(inventoryHashes(packages, "packages/"), Object.fromEntries(Object.entries(archive).filter(([name]) => name.startsWith("packages/")))),
        "Offline package cache differs from the verified distribution");
    report.packages = packages;
    const sourceHashes = verifyInstalledSources(join(payload, "source"), archive);
    const manifest = "compiler/package.toml";
    require(sha(join(build, "bundle", manifest)) === sourceHashes[manifest], "Bundled compiler manifest differs from the verified distribution");
    for (const stage of STAGES) {
        const identity = sha(join(build, stage, "bin", EXE));
        report.stages[stage] = { producer_sha256: identity };
        require(identity === receipt[stage + "_sha256"], stage + " binary digest differs from receipt");
    }
    require(sha(join(replay, "active/bin", EXE)) === receipt.stage2_sha256, "Published compiler is not the rebuilt Stage 2 executable");
    try {
        verifyEmissions(build, replayEvidence, evidence, receipt, packages, report);
    } catch (error) {
        report.emission_error = errorText(error);
    }
    await runLanes(output, evidence, build, payload, receipt, report, timeout);
}

export function accepted(report: any): boolean {
    const comparison = report.corpus ?? {};
    const checks = report.corruption_controls ?? {};
    const proof = report.proof_controls ?? {};
    return !own(report, "error") && !own(report, "emission_error") && equal(report.emission_mismatches, [])
        && keysAre(checks, ["c-unit", "header", "metadata"]) && Object.values(checks).every((check: any) => check.rejected)
        && keysAre(report.stages, STAGES) && Object.values(report.stages).every((lane: any) =>
            !own(lane, "error") && lane.observations === COUNT && equal(lane.corpus_failures, []))
        && equal(report.proof_errors, {}) && keysAre(proof, PROOF_CASES)
        && Object.values(proof).every((cases: any) => keysAre(cases, PROOF_CONTROLS)
            && Object.values(cases).every((check: any) => check.rejected))
        && Boolean(comparison.artifact_kinds_match) && equal(comparison.mismatches, {});
}

export async function main(argv: string[]): Promise<number> {
    let args: Record<string, string> | null;
    let timeout: number;
    let output: string;
    let evidence: string;
    try {
        args = cliOptions(argv, "qualify-fixed-point", ["replay", "output", "host", "revision", "archive-sha256"], ["timeout"]);
        if (!args) return 0;
        args.revision = args.revision.toLowerCase();
        args["archive-sha256"] = args["archive-sha256"].toLowerCase();
        timeout = Number(args.timeout ?? 300);
        require(own(HOSTS, args.host), "invalid host");
        require(hex(args.revision, 40) && hex(args["archive-sha256"]), "expected a full commit ID and SHA-256");
        require(Number.isFinite(timeout) && timeout > 0, "timeout must be finite and positive");
        output = resolvedOutput(args.output);
        evidence = join(output, "evidence");
        require(!isWithin(resolvedOutput(args.replay), output), "place the qualification output outside the retained replay");
        require(!existsSync(output), "could not create fresh qualification output: " + output);
        mkdirSync(dirname(output), { recursive: true });
        mkdirSync(output);
        mkdirSync(evidence);
    } catch (error) {
        console.error("qualify-fixed-point: " + errorText(error));
        return 2;
    }
    const report: any = {
        format: 1, matrix: corpus.MATRIX, required_observations: COUNT,
        declared: { host: args.host, revision: args.revision, archive_sha256: args["archive-sha256"] },
        host_environment: { system, machine, node: process.versions.node,
            native: Object.fromEntries(["CC", "SDKROOT", "WindowsSDKVersion", "VCToolsVersion"]
                .filter(name => process.env[name] !== undefined).map(name => [name, process.env[name]])) },
        stages: {},
    };
    try {
        await qualify(args, output, evidence, report, timeout);
    } catch (error) {
        report.error = errorText(error);
    }
    report.passed = accepted(report);
    const summary = join(evidence, "fixed-point.json");
    writeFileSync(summary, corpus.reportBytes(report));
    console.log((report.passed ? "PASS" : "FAIL") + " current release fixed point: " + summary);
    return report.passed ? 0 : 1;
}
