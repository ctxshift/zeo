import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { isIP } from "node:net";
import { join } from "node:path";
import { readTar, readZip, sourceTar, tarRegular } from "./archives.ts";
import { FIXTURE_IGNORES, FIXTURE_SOURCES, GENERATED_FIXTURE_CONTENTS, MATRIX, corpus, fileInventorySha256,
    reportBytes, type FileInventory } from "./corpus.ts";
import { HOSTS, LSP_EXIT, LSP_INITIALIZE, LSP_INITIALIZED, PARITY_CHECKS, ROOT, RUST_ARCHIVES, RUST_TAG, SOURCE,
    STAGES, WINDOWS_HOSTED, authenticate, cliOptions, equal, errorText, fullMatch, hex, integer, isObject, keysAre,
    lines, lspReply, lspShutdown, numeric, own, parseJson, pinnedRustName, readFields, readJson, readLspFrame, readText,
    require, requireCandidate, shaBytes, sourceLspVersion, subset, utf8, writeJson, type Host } from "./evidence.ts";
import { EvidencePath, checkAuditPaths, checkGraphAndLsp, checkObservedBuildTools, compilerSettingMatches, nativePath,
    type NativeTools } from "./cutover-offline.ts";
import { checkNativeImage } from "./native-image.ts";
import { emissionMetadata, installedSourceEntries, inventoryText } from "./qualify-fixed-point.ts";

const OFFLINE_COMMANDS = ("install check resolve analyze graph build executable run test lint fmt fmt-check lsp lsp-build "
    + "export lean-version suggest proof rollback-stage0 reactivate replay run-image test-image").split(" ");
const POSIX_COMMANDS = "archive-compile-a archive-compile-b archive-link-a archive-link-b archive-dependencies archive-reuse".split(" ");
const POSIX_FAILURES = "output-directory link-failure compile-failure missing-host-asset".split(" ");
const AUDIT_DENIALS = "direct indirect sibling-image long-nonce nested-image".split(" ");
const OBSERVATIONS = [...[...corpus()].map(step => step.name),
    "probe-build-fold", "probe-build-missing-assembler", "probe-build-missing-source", "probe-build-unknown-symbol",
    "trap-debug-run", "trap-iteration-run", "trap-shipping-run",
    "valid-debug-run", "valid-iteration-run", "valid-shipping-run", "valid-unchecked-run"].sort();
const C_OBSERVATIONS = [...corpus()].filter(step => step.artifact === "c").map(step => step.name);
const PROOF_OBSERVATIONS = [...corpus()].filter(step => step.artifact === "proof").map(step => step.name);
const HISTORICAL_SEED = "b5e698e39a356f5495461ce2b74c758d22140e81";
const GENERATED_C = /zeo_(?:entry\.c|program\.h|unit_[0-9]+\.c)/;
const PROOF_CONTROLS = ["manifest-producer", "report-producer", "manifest-digest", "proof-metadata", "proof-json-bytes", "lean-bytes"];
const ENDPOINTS = ["external-ipv4", "loopback-InterNetwork", "loopback-InterNetworkV6"];
type RustDigests = Readonly<Record<Host, string>>;
type CutoverInputs = {
    policyRoot: string;
    fixtureInventory: (root: string, revision: string) => Record<string, FileInventory>;
    rustDigests: RustDigests;
};

function publicIpv4(address: unknown) {
    if (typeof address !== "string" || isIP(address) !== 4) return false;
    const [a, b, c, d] = address.split(".").map(Number);
    if (a === 192 && b === 0 && c === 0 && (d === 9 || d === 10)) return true;
    return a !== 0 && a !== 10 && a !== 127 && a < 224
        && !(a === 100 && b >= 64 && b <= 127) && !(a === 169 && b === 254)
        && !(a === 172 && b >= 16 && b <= 31) && !(a === 192 && b === 168)
        && !(a === 192 && b === 0 && (c === 0 || c === 2))
        && !(a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100)))
        && !(a === 203 && b === 0 && c === 113);
}

function loopbackIpv6(address: string) {
    if (typeof address !== "string" || isIP(address) !== 6 || address.includes("%")) return false;
    return new URL("http://[" + address + "]/").hostname === "[::1]";
}

export function checkWindowsHost(directory: string, approved: any, worker: Record<string, string>) {
    const path = join(directory, "host-evidence/result.txt");
    authenticate(path, approved.host_result_sha256);
    const hosted = readFields(path);
    require(hosted.result === "qualified" && hosted.network === WINDOWS_HOSTED, "Windows controller did not qualify");
    require(["host", "revision", "archive_sha256", "lean_sha256", "interpreter_controls"]
        .every(key => own(hosted, key) && own(worker, key) && hosted[key] === worker[key]), "Windows worker and controller disagree");
    authenticate(join(directory, "offline/result.txt"), hosted.worker_receipt_sha256);
    const controlLog = join(directory, "host-evidence/network-controls.jsonl");
    authenticate(controlLog, hosted.network_controls_sha256);
    const rows = lines(readText(controlLog)).map(parseJson);
    require(rows.length === 7, "missing Windows network controls");
    const phases = [["before-policy", "agent"], ["before-policy", "worker-child"],
        ["before-replay", "agent"], ["before-replay", "worker-child"],
        ["after-replay", "agent"], ["after-replay", "worker-child"], ["after-policy", "worker-child"]];
    for (const [index, row] of rows.entries()) {
        require(equal([row.phase, row.identity], phases[index]), "unexpected Windows network probe order");
        const endpoints = row.endpoints;
        require(Array.isArray(endpoints) && equal(endpoints.map(endpoint => endpoint.name), ENDPOINTS), "missing Windows control endpoint");
        const [outside, local4, local6] = endpoints.map(endpoint => endpoint.address);
        require(publicIpv4(outside) && local4 === "127.0.0.1" && loopbackIpv6(local6),
            "expected distinct external IPv4, IPv4 loopback and IPv6 loopback controls");
        for (const [which, endpoint] of endpoints.entries()) {
            const first = rows[0].endpoints[which];
            require(["address", "port", "name"].every(key => endpoint[key] === first[key])
                && Number.isInteger(endpoint.port) && endpoint.port > 0 && endpoint.port <= 65535, "Windows network endpoints changed");
            require(endpoint.status === (index === 3 || index === 5 ? "AccessDenied" : "connected"),
                "Windows network isolation control failed");
        }
    }
}

export function checkArchive(directory: string, archiveSha: string, receipt: Record<string, string>, leanSha: string,
    policyRoot = ROOT) {
    const path = join(directory, "source.tar");
    authenticate(path, archiveSha);
    const member = sourceTar(path);
    require(shaBytes(member("compiler/package.lock")) === receipt.compiler_lock_sha256, "source archive compiler lock mismatch");
    const metadata = parseJson(member("distribution.json"));
    require(numeric(metadata.format) && Number(metadata.format) === 1 && metadata.revision === receipt.revision
        && metadata.host === receipt.host && metadata.lock_sha256 === receipt.compiler_lock_sha256
        && metadata.stage0_sha256 === receipt.stage0_archive_sha256, "source archive manifest differs from installer receipt");
    const lean = join(policyRoot, "scripts/self-hosted-release/lean.json");
    const snapshot = join(policyRoot, "docs/bootstrap-snapshot-v1.json");
    for (const [name, pin] of [["release/lean.json", lean], ["index.json", snapshot]]) {
        const content = member(name);
        require(equal(parseJson(content), readJson(pin)) && shaBytes(content) === metadata.payload[name], name + ": archive policy pin mismatch");
    }
    const host = receipt.host;
    require(readJson(lean)[host].sha256 === leanSha, "Lean archive does not match host pin");
    const frozen = readJson(snapshot).hosts[host].archive_sha256;
    require(shaBytes(member("snapshot.tar")) === frozen && receipt.stage0_archive_sha256 === frozen
        && metadata.payload["snapshot.tar"] === frozen, "frozen Stage 0 archive does not match host pin");
    const version = sourceLspVersion(member);
    let policies: string[] = [];
    if (host.startsWith("windows-")) {
        const name = "release/test-windows-audit.cmake";
        const controls = member(name);
        require(shaBytes(controls) === metadata.payload[name], "Windows audit controls differ from the archive manifest");
        const profiles = [...controls.toString("latin1").matchAll(/foreach\(policy ([a-z ]+)\)/g)].map(match => match[1]);
        require(equal(profiles, ["ordinary allow forbid"]) || equal(profiles, ["ordinary allow console forbid"]),
            "unknown Windows mixed-process audit profile");
        policies = profiles[0].split(" ");
    }
    return { policies, version };
}

function auditStatus(offline: string, name: string, expected: number | undefined) {
    const status = readText(join(offline, name + ".exit")).trim();
    require(fullMatch(/[0-9]+/, status) && (expected === undefined || status === String(expected)),
        "offline " + name + " failed or has an unexpected exit");
    return Number(status);
}

function checkAuditControls(offline: string, system: string, windowsPolicies: string[], root: EvidencePath, network: string) {
    for (const name of AUDIT_DENIALS) {
        const code = auditStatus(offline, name, system === "Linux" ? 0 : system === "Windows" ? 126 : undefined);
        require(system !== "Darwin" || code !== 0, name + ": seatbelt process denial missing");
    }
    for (const number of [1, 2, 3]) {
        for (const kind of windowsPolicies) {
            const name = "mixed-" + kind + "-" + number;
            const work = root.join("mixed-process-controls", kind + "-" + number);
            const args = lines(readText(join(offline, name + ".command.txt")));
            const mode = network === "pending-hosted-windows-controls" ? "smoke" : "offline";
            const workload = kind === "ordinary" || kind === "console" ? kind : "mixed";
            require(args.length === 6 && nativePath("windows-x64", args[0]).equals(root.join("control/windows-audit.exe"))
                && args[1] === mode && equal(args.slice(2, 5).map(arg => new EvidencePath(arg, true).key),
                    [work, work.join("allow.txt"), work.join("probe.exe")].map(path => path.key))
                && args[5] === workload, name + ": wrong Windows mixed-process audit command");
            const denied = kind === "forbid";
            auditStatus(offline, name, denied ? 126 : 37);
            const stderr = readText(join(offline, name + ".stderr"), true);
            const marker = [...stderr.matchAll(/^audit forbidden exec (.+)$/gm)].map(match => match[1]);
            const want = ["mixed-process-controls", kind + "-" + number, "marker.exe"];
            require(denied ? marker.length === 1 && equal(nativePath("windows-x64", marker[0]).parts.slice(-3), want) : !marker.length,
                name + ": expected mixed process marker classification");
            if (!denied) {
                const expected = windowsPolicies.includes("console") ? "reaped" : "detached";
                const cleanup = new RegExp("^audit " + expected + " idle MSVC PDB server ", "m").test(stderr);
                require(cleanup === (kind !== "ordinary"), name + ": mixed process server cleanup mismatch");
                if (cleanup && expected === "reaped") {
                    const events = [...stderr.matchAll(/^audit (exec .*marker\.exe|stopping idle MSVC PDB server .*)$/gm)];
                    require(events.length === 2 && events[0][1].startsWith("exec "),
                        name + ": child marker must precede compiler server shutdown");
                }
            }
        }
    }
}

function checkNativeTools(offline: string, approved: any, host: Host): NativeTools {
    const path = join(offline, "native-tools.sha256");
    authenticate(path, approved.native_tools_sha256);
    const windows = host.startsWith("windows-");
    const tools: NativeTools = new Map();
    for (const line of lines(readText(path))) {
        const separator = line.indexOf("  ");
        require(separator >= 0, "invalid native tool inventory entry");
        const digest = line.slice(0, separator);
        const tool = new EvidencePath(line.slice(separator + 2), windows);
        require(hex(digest) && tool.absolute && !tools.has(tool.key) && !tool.parts.includes(".."),
            "invalid or duplicate native tool inventory entry");
        tools.set(tool.key, { path: tool, digest });
    }
    const paths = [...tools.values()].map(entry => entry.path);
    const names = new Set(paths.map(tool => tool.name.toLowerCase()));
    if (windows) {
        require(subset(["cl.exe", "link.exe", "lib.exe", "cmake.exe", "ninja.exe", "rc.exe", "mt.exe"], names),
            "Windows compiler, SDK or build tools missing");
        const arch = host.split("-").at(-1);
        require(["rc.exe", "mt.exe"].every(name => paths.some(tool => tool.name.toLowerCase() === name
            && tool.parent.name.toLowerCase() === arch)), "Windows SDK tool paths do not match host architecture");
    } else if (host === "macos-arm64") {
        require(subset(["clang", "ld", "ar", "xcrun", "cmake", "ninja"], names), "macOS native tools missing");
    } else {
        const arch = host === "linux-x64" ? "x86_64" : "aarch64";
        const prefix = "(?:" + arch + "-linux-gnu-)?";
        require(subset(["cmake", "ninja"], names)
            && [...names].some(name => fullMatch(new RegExp(prefix + "(?:gcc|clang)(?:-[0-9]+)?"), name))
            && [...names].some(name => fullMatch(new RegExp(prefix + "(?:ld(?:\\.bfd|\\.lld)?|lld)"), name))
            && (names.has("ar") || names.has(arch + "-linux-gnu-ar")), "Linux native tools missing");
    }
    return tools;
}

function checkNativeEnvironment(offline: string, tools: NativeTools, host: Host, native: Record<string, string>) {
    if (host.startsWith("windows-")) {
        const sdk = native.WindowsSDKVersion.replace(/[\\/]+$/, "");
        const arch = host.split("-").at(-1);
        require(fullMatch(/[0-9]+(?:\.[0-9]+){3}/, sdk) && fullMatch(/[0-9]+(?:\.[0-9]+){2}/, native.VCToolsVersion)
            && ["rc.exe", "mt.exe"].every(name => [...tools.values()].some(({ path }) =>
                equal(path.parts.slice(-3).map(part => part.toLowerCase()), [sdk, arch, name]))),
            "fixed-point Windows SDK paths differ from tool inventory");
    } else if (host === "macos-arm64") {
        const sdk = new EvidencePath(native.SDKROOT, false);
        require(sdk.absolute && sdk.parent.name === "SDKs" && sdk.suffix === ".sdk"
            && tools.has(sdk.parent.parent.join("usr/bin/clang").key), "fixed-point macOS SDK differs from tool inventory");
    }
    if (own(native, "CC")) {
        const compiler = nativePath(host, native.CC);
        require(compilerSettingMatches(compiler, checkObservedBuildTools(offline, host, tools), host, tools),
            "fixed-point CC differs from the installer resolved C compiler");
    }
}

export function checkOffline(directory: string, approved: any, host: Host, revision: string, archiveSha: string, policyRoot = ROOT) {
    const offline = join(directory, "offline");
    authenticate(join(offline, "result.txt"), approved.offline_result_sha256);
    authenticate(join(offline, "receipt.txt"), approved.installer_receipt_sha256);
    const receipt = readFields(join(offline, "receipt.txt"));
    const result = readFields(join(offline, "result.txt"));
    requireCandidate(receipt, host, revision, archiveSha);
    require(result.host === host && result.revision === revision && result.archive_sha256 === archiveSha, "offline candidate mismatch");
    require(result.interpreter_controls === "direct,indirect,bundled" && hex(result.lean_sha256), "missing offline controls");
    const [system, , network] = HOSTS[host];
    if (system === "Windows" && result.network === "pending-hosted-windows-controls") {
        require(result.result === "audited", "Windows worker did not finish the audit");
        checkWindowsHost(directory, approved, result);
    } else {
        require(result.result === "qualified" && result.network === network, "offline process or network qualification failed");
    }

    for (const name of OFFLINE_COMMANDS) auditStatus(offline, name, 0);
    auditStatus(offline, "publish-existing", 1);
    if (system !== "Windows") {
        for (const name of POSIX_COMMANDS) auditStatus(offline, name, 0);
        for (const name of POSIX_FAILURES) auditStatus(offline, name, 1);
    }
    const { policies, version } = checkArchive(directory, archiveSha, receipt, result.lean_sha256, policyRoot);
    const tools = checkNativeTools(offline, approved, host);
    const leanDirectory = readJson(join(policyRoot, "scripts/self-hosted-release/lean.json"))[host].directory;
    const cwd = readText(join(offline, "replay.command.txt")).split("\n", 1)[0].replace(/^cwd=/, "");
    checkAuditControls(offline, system, policies, nativePath(host, cwd), result.network);
    const root = checkAuditPaths(offline, host, result, leanDirectory, tools);
    checkGraphAndLsp(offline, host, root, version);
    for (const [name, expected] of [["lean-version", "version 4.24.0"], ["executable", "offline package"],
        ["test", "arrival fills the last slot"]]) {
        require(readFileSync(join(offline, name + ".stdout")).includes(expected), name + ": offline witness missing");
    }
    for (const [name, state] of [["export", "exported"], ["suggest", "candidates"], ["proof", "verified"]]) {
        require(readJson(join(offline, name, "report.json")).state === state, name + ": proof witness missing");
    }
    for (const stage of ["stage2-c", "stage3-c"]) authenticate(join(offline, stage + ".sha256"), receipt.fixed_point_sha256);
    const rollback = lines(readText(join(offline, "rollback.sha256")));
    const old = receipt.stage0_sha256;
    const current = receipt.stage2_sha256;
    require(old !== current && equal(rollback, [old + "  frozen-v1-stage0", current + "  candidate",
        old + "  rollback", current + "  reactivation"]), "offline Stage 0 rollback identity mismatch");
}

function git(root: string, args: string[], input?: string) {
    const result = spawnSync("git", ["--no-replace-objects", ...args], { cwd: root, input, maxBuffer: 64 * 1024 * 1024 });
    if (result.error) throw result.error;
    require(result.status === 0, "could not read fixture Git objects: " + result.stderr.toString().trim());
    return result.stdout;
}

const fixtureCache = new Map<string, Record<string, FileInventory>>();
export function expectedFixtureInventory(root: string, revision: string) {
    const key = root + "\0" + revision;
    const cached = fixtureCache.get(key);
    if (cached) return cached;
    const tree = git(root, ["ls-tree", "-r", "-z", revision, "--", ...Object.values(FIXTURE_SOURCES)]);
    const files: Record<string, FileInventory> = Object.fromEntries(Object.keys(FIXTURE_SOURCES).map(name => [name, {}]));
    const blobs: { oid: string; group: string; relative: string }[] = [];
    for (const entry of utf8(tree).split("\0").filter(Boolean)) {
        const tab = entry.indexOf("\t");
        const [mode, kind, oid] = entry.slice(0, tab).split(/\s+/);
        const path = entry.slice(tab + 1);
        if (path.split("/").some(part => FIXTURE_IGNORES.has(part))) continue;
        require(tab > 0 && kind === "blob" && (mode === "100644" || mode === "100755") && hex(oid, revision.length),
            "nonregular corpus fixture input");
        const scope = Object.entries(FIXTURE_SOURCES).find(([, source]) => path.startsWith(source + "/"));
        require(scope, "missing corpus fixture source tree");
        blobs.push({ oid, group: scope[0], relative: path.slice(scope[1].length + 1) });
    }
    const response = git(root, ["cat-file", "--batch"], blobs.map(blob => blob.oid + "\n").join(""));
    let offset = 0;
    for (const { group, relative, oid } of blobs) {
        const end = response.indexOf(10, offset);
        require(end >= 0, "truncated retained Git fixture blob");
        const [actual, kind, size] = response.toString("ascii", offset, end).split(/\s+/);
        require(actual === oid && kind === "blob" && fullMatch(/[0-9]+/, size), "invalid retained Git fixture blob");
        const count = Number(size);
        offset = end + 1;
        const content = response.subarray(offset, offset + count);
        require(content.length === count && response[offset + count] === 10, "truncated retained Git fixture blob");
        Object.defineProperty(files[group], relative, { value: { bytes: count, sha256: shaBytes(content) }, enumerable: true });
        offset += count + 1;
    }
    require(Object.values(files).every(file => Object.keys(file).length) && offset === response.length, "missing corpus fixture source tree");
    for (const [group, contents] of Object.entries(GENERATED_FIXTURE_CONTENTS)) {
        files[group] = Object.fromEntries(Object.entries(contents).map(([name, content]) =>
            [name, { bytes: Buffer.byteLength(content), sha256: shaBytes(content) }]));
    }
    if (fixtureCache.size >= 4) fixtureCache.delete(fixtureCache.keys().next().value!);
    fixtureCache.set(key, files);
    return files;
}

function isFileInventory(files: unknown, directories = false): files is FileInventory {
    return isObject(files) && Object.keys(files).length > 0 && Object.entries(files).every(([name, value]) =>
        (value === null && directories && name.endsWith("/")) || (isObject(value) && keysAre(value, ["bytes", "sha256"])
            && integer(value.bytes) && Number(value.bytes) >= 0 && hex(value.sha256)));
}

function fixedInputs(path: string) {
    const member = sourceTar(path);
    const data = member("distribution.json");
    const payload = parseJson(data).payload;
    const packages = new Map<string, FileInventory[string]>();
    const runtime = new Map<string, FileInventory[string]>([["packages/", null], ["source/", null],
        ["distribution.json", { bytes: data.length, sha256: shaBytes(data) }]]);
    const packageEntries = Object.entries(payload).filter(([name]) => name.startsWith("packages/"));
    for (const [name, digest] of [...packageEntries, ...installedSourceEntries(payload)]) {
        const [group, ...rest] = name.split("/");
        let relative = rest.join("/");
        let runtimeName = group === "packages" ? name : "source/" + name;
        let entry: FileInventory[string] = null;
        if (digest === "directory") {
            relative += "/";
            runtimeName += "/";
        } else {
            const contents = member(name);
            require(hex(digest) && shaBytes(contents) === digest, "invalid fixed point archive input inventory: " + name);
            entry = { bytes: contents.length, sha256: digest };
        }
        runtime.set(runtimeName, entry);
        if (group === "packages") packages.set(relative, entry);
    }
    const packageFiles = Object.fromEntries(packages);
    require(isFileInventory(packageFiles, true), "fixed point package inventory missing");
    return { packages: packageFiles, runtime: Object.fromEntries(runtime), manifest: payload["compiler/package.toml"] };
}

function validateEmissionInventory(path: string, files: unknown, digest: string) {
    authenticate(path, digest);
    require(isFileInventory(files) && subset(["zeo_entry.c", "zeo_program.h"], Object.keys(files))
        && Object.keys(files).some(name => name.startsWith("zeo_unit_"))
        && Object.entries(files).every(([name, info]) => fullMatch(GENERATED_C, name) && info!.bytes > 0),
        "missing or malformed generated C inventory");
    require(readText(path) === inventoryText(files), "reported generated files differ from raw C inventory");
}

function checkFixedControls(fixed: any, emitted: FileInventory) {
    const controls = fixed.corruption_controls;
    require(keysAre(controls, ["c-unit", "header", "metadata"]), "emission controls missing");
    const unit = controls["c-unit"].changed;
    require(unit.startsWith("generated-c/zeo_unit_") && own(emitted, unit.slice("generated-c/".length)),
        "deliberate C unit control did not change an emitted unit");
    for (const [label, changed] of [["c-unit", unit], ["header", "generated-c/zeo_program.h"], ["metadata", "emission.json"]]) {
        require(equal(controls[label], { changed, mismatches: [changed], rejected: true }), label + ": fixed-point mismatch control failed");
    }
    require(keysAre(fixed.proof_controls, PROOF_OBSERVATIONS), "proof controls missing");
    for (const [proof, checks] of Object.entries<any>(fixed.proof_controls)) {
        require(keysAre(checks, PROOF_CONTROLS), proof + ": provenance or byte controls missing");
        for (const [label, check] of Object.entries<any>(checks)) {
            const { rejected, ...detail } = check;
            require(rejected === true, proof + "/" + label + ": proof control failed");
            if (["manifest-producer", "report-producer", "manifest-digest"].includes(label)) {
                require(keysAre(detail, ["error"]) && typeof detail.error === "string" && detail.error.includes("provenance"),
                    proof + "/" + label + ": expected a provenance rejection");
            } else {
                require(equal(detail, { mismatches: { [proof]: ["files"] } }), proof + "/" + label + ": missing proof bytes mismatch");
            }
        }
    }
}

export function checkFixed(directory: string, approved: any, host: Host, revision: string, archiveSha: string,
    fixtureInventory = expectedFixtureInventory, policyRoot = ROOT) {
    const path = join(directory, "fixed-point.json");
    authenticate(path, approved.fixed_point_sha256);
    const fixed = readJson(path);
    require(numeric(fixed.format) && Number(fixed.format) === 1 && numeric(fixed.matrix) && Number(fixed.matrix) === MATRIX
        && fixed.passed === true && numeric(fixed.required_observations) && Number(fixed.required_observations) === OBSERVATIONS.length
        && !own(fixed, "error") && !own(fixed, "emission_error"), "fixed-point qualification failed");
    require(equal(fixed.declared, { host, revision, archive_sha256: archiveSha }), "fixed-point candidate mismatch");
    const offline = join(directory, "offline");
    const receiptPath = join(offline, "receipt.txt");
    authenticate(receiptPath, approved.installer_receipt_sha256);
    const receipt = readFields(receiptPath);
    requireCandidate(receipt, host, revision, archiveSha);
    require(equal(fixed.receipt, receipt), "fixed-point installer receipt mismatch");
    const environment = fixed.host_environment;
    const [system, machines] = HOSTS[host];
    require(environment.system === system && machines.includes(environment.machine.toLowerCase()), "fixed-point host environment mismatch");
    const native = environment.native;
    const required = system === "Windows" ? ["WindowsSDKVersion", "VCToolsVersion"] : system === "Darwin" ? ["SDKROOT"] : [];
    const runtimeVersion = /\d+\.\d+\.\d+(?:[a-z0-9]+)?/;
    require(isObject(native) && subset(required, Object.keys(native))
        && subset(Object.keys(native), ["CC", "SDKROOT", "WindowsSDKVersion", "VCToolsVersion"])
        && Object.values(native).every(value => typeof value === "string" && value.trim())
        && (own(environment, "node") ? fullMatch(runtimeVersion, environment.node) : fullMatch(runtimeVersion, environment.python)),
        "fixed-point native toolchain declaration missing or malformed");
    checkNativeEnvironment(offline, checkNativeTools(offline, approved, host), host, native as Record<string, string>);
    const stages = fixed.stages;
    require(keysAre(stages, ["stage1", "stage2"]), "fixed-point stage missing");
    for (const [name, stage] of Object.entries<any>(stages)) {
        require(stage.producer_sha256 === receipt[name + "_sha256"] && stage.inventory_sha256 === receipt.fixed_point_sha256,
            name + " fixed-point identity mismatch");
        require(!own(stage, "error") && numeric(stage.observations) && Number(stage.observations) === OBSERVATIONS.length
            && equal(stage.observation_names, OBSERVATIONS) && equal(stage.corpus_failures, []), name + " corpus incomplete or failed");
        const emitted = name === "stage1" ? "stage2-c" : "stage3-c";
        require(stage.emitted_tree === emitted && hex(stage.metadata_sha256), name + " emission metadata missing");
        validateEmissionInventory(join(offline, emitted + ".sha256"), stage.files, receipt.fixed_point_sha256);
        require(keysAre(stage.c_inventory_sha256, C_OBSERVATIONS) && Object.values(stage.c_inventory_sha256).every(value => hex(value)),
            name + " C corpus inventories incomplete or malformed");
    }
    for (const key of ["files", "metadata_sha256", "observation_names", "c_inventory_sha256"]) {
        require(stages.stage1[key] && equal(stages.stage1[key], stages.stage2[key]), "fixed-point stages disagree on " + key);
    }
    require(equal(fixed.proof_errors, {}) && equal(fixed.emission_mismatches, [])
        && equal(fixed.corpus, { mismatches: {}, c_layout_differences: [], artifact_kinds_match: true }), "fixed-point comparison failed");
    require(hex(fixed.runtime_payload_sha256), "fixed point runtime identity missing");
    require(equal(fixed.fixtures, fixtureInventory(policyRoot, revision)),
        "fixed point fixtures differ from the candidate revision's corpus inputs");
    const archive = join(directory, "source.tar");
    authenticate(archive, archiveSha);
    const { packages, runtime, manifest } = fixedInputs(archive);
    require(equal(fixed.packages, packages) && fixed.runtime_payload_sha256 === fileInventorySha256(runtime),
        "fixed point packages or runtime inventory differ from the archive");
    const emissionDigest = shaBytes(reportBytes(emissionMetadata(receipt, packages, manifest)));
    require(Object.values(stages).every((stage: any) => stage.metadata_sha256 === emissionDigest),
        "fixed point deterministic emission metadata differs");
    const raw = receipt.stage1_sha256 !== receipt.stage2_sha256 ? Object.fromEntries(PROOF_OBSERVATIONS.map(name => [name, ["files"]])) : {};
    require(equal(fixed.raw_corpus, { mismatches: raw, c_layout_differences: [] }), "raw corpus had unexplained differences");
    checkFixedControls(fixed, stages.stage2.files);
}

function publishedRust(directory: string, host: Host, suffix: string, rustDigests: RustDigests) {
    const path = join(directory, pinnedRustName(host));
    authenticate(path, rustDigests[host]);
    const names = ["bin/zeo" + suffix, "bin/zeo-lsp" + suffix];
    const inventory: Record<string, string> = { bin: "directory" };
    if (suffix) {
        const entries = new Map(readZip(path).map(member => [member.name, member]));
        for (const name of names) {
            const member = entries.get(name);
            require(member, "missing published Rust binary " + name);
            inventory[name] = shaBytes(member.read());
        }
    } else {
        const entries = new Map(readTar(path, "auto").map(member => [member.name, member]));
        for (const name of names) inventory[name] = shaBytes(tarRegular(entries.get(name), name).content);
    }
    return inventory;
}

export function checkTranscript(directory: string, digest: string, version: string) {
    const transcript = join(directory, "lsp.transcript.json");
    authenticate(transcript, digest);
    const events = parseJson(readFileSync(transcript));
    require(Array.isArray(events) && events.length === 7, "interactive LSP transcript incomplete");
    const shutdownId = events[3].sent.id;
    const output = readFileSync(join(directory, "lsp.stdout"));
    const initialize = readLspFrame(output, true);
    const shutdown = initialize && readLspFrame(output.subarray(initialize.size), true);
    require(initialize && shutdown, "missing retained LSP response");
    lspReply(initialize.message, LSP_INITIALIZE.id, version);
    lspReply(shutdown.message, shutdownId, version);
    const expected = [
        { sent: LSP_INITIALIZE }, { received: initialize.message }, { sent: LSP_INITIALIZED },
        { sent: lspShutdown(shutdownId) }, { received: shutdown.message }, { sent: LSP_EXIT },
        { exit: 0, stdin_open: true },
    ];
    require(equal(events, expected) && initialize.size + shutdown.size === output.length,
        "unexpected retained JSON-RPC event or output");
}

function checkRollbackCommands(directory: string, stage: any, cli: string, suffix: string, version: string, host: Host) {
    const step = stage.step;
    const paths = (value: string) => new EvidencePath(value, Boolean(suffix));
    const source = join(directory, "app.zeo");
    authenticate(source, stage.source_sha256);
    require(readFileSync(source).equals(SOURCE), step + ": rollback fixture differs");
    const image = "example" + suffix;
    const imageFile = join(directory, image);
    authenticate(imageFile, stage.image_sha256);
    checkNativeImage(imageFile, host);
    const commands: Record<string, string[]> = {};
    require(keysAre(stage.commands_sha256, ["version", "check", "build", "lsp", "image"]),
        step + ": rollback command coverage incomplete");
    for (const [label, digests] of Object.entries<any>(stage.commands_sha256)) {
        require(keysAre(digests, ["json", "stdout", "stderr"]), step + "/" + label + ": command record incomplete");
        for (const [ext, digest] of Object.entries(digests)) authenticate(join(directory, label + "." + ext), digest);
        const command = readJson(join(directory, label + ".json"));
        require(Number.isInteger(command.exit) && command.exit === (label === "image" ? 42 : 0), step + "/" + label + " failed");
        commands[label] = command.argv;
    }
    const compiler = paths(commands.version[0]);
    require(compiler.absolute && equal(compiler.parts.slice(-3), ["active", "bin", cli + suffix]),
        step + ": CLI must come from the disposable active prefix");
    const active = compiler.parent.parent;
    const originalImage = active.parent.join("evidence", step, image);
    const flag = step === "rust" ? "--version" : "--help";
    for (const [label, expected] of [
        ["version", [flag]], ["check", ["check", "app.zeo"]], ["build", ["build", "app.zeo", "-o", originalImage.toString()]],
    ] as const) {
        const argv = commands[label];
        require(paths(argv[0]).equals(compiler) && equal(argv.slice(1), expected), step + "/" + label + ": unexpected CLI argv");
    }
    require(commands.image.length === 1 && commands.lsp.length === 1
        && paths(commands.image[0]).equals(originalImage) && paths(commands.lsp[0]).equals(active.join("bin", "zeo-lsp" + suffix)),
        step + ": LSP or native image argv mismatch");
    const output = readFileSync(join(directory, "version.stdout"));
    require(step === "rust" ? output.toString("latin1").replace(/^[ \t\r\n\v\f]+|[ \t\r\n\v\f]+$/g, "") === "zeo " + version
        : output.includes("usage: zeo-dev source"), step + ": CLI version or help result mismatch");
    checkTranscript(directory, stage.transcript_sha256, version);
    return active;
}

export function checkRollback(directory: string, approved: any, host: Host, revision: string, archiveSha: string,
    rustDigests: RustDigests = RUST_ARCHIVES) {
    const evidence = join(directory, "rollback");
    require(own(approved, "rollback_sha256"), "published Rust rollback receipt missing");
    const result = join(evidence, "result.json");
    authenticate(result, approved.rollback_sha256);
    const review = readJson(result);
    require(numeric(review.format) && Number(review.format) === 3 && review.passed === true && review.host === host
        && review.revision === revision && review.source_archive_sha256 === archiveSha, "published rollback failed or used different candidate");
    require(review.rust_tag === RUST_TAG && review.rust_archive_sha256 === rustDigests[host], "published rollback archive mismatch");
    const receiptFile = join(directory, "offline/receipt.txt");
    authenticate(receiptFile, approved.installer_receipt_sha256);
    const receipt = readFields(receiptFile);
    requireCandidate(receipt, host, revision, archiveSha);
    require(review.installer_receipt_sha256 === approved.installer_receipt_sha256, "rollback installer receipt mismatch");
    const stages: unknown = review.stages;
    require(Array.isArray(stages) && stages.every(isObject) && equal(stages.map(stage => stage.step), STAGES),
        "incomplete rollback rehearsal");
    const suffix = host.startsWith("windows-") ? ".exe" : "";
    const rust = publishedRust(directory, host, suffix, rustDigests);
    const source = join(directory, "source.tar");
    authenticate(source, archiveSha);
    const candidateVersion = sourceLspVersion(sourceTar(source));
    const inventories: Record<string, unknown> = {};
    let active: EvidencePath | undefined;
    for (const stage of review.stages) {
        const step = stage.step;
        const subdirectory = join(evidence, step);
        const path = join(subdirectory, "inventory.json");
        authenticate(path, stage.inventory_sha256);
        const files = inventories[step] = readJson(path);
        const cli = step === "rust" ? "zeo" : "zeo-dev";
        require(hex(stage.cli_sha256) && stage.cli_sha256 === files["bin/" + cli + suffix]
            && hex(stage.lsp_sha256) && stage.lsp_sha256 === files["bin/zeo-lsp" + suffix], step + " compiler identity mismatch");
        if (step === "rust") require(equal(files, rust), "rollback binaries differ from the published archive");
        else require(stage.cli_sha256 === stage.lsp_sha256 && stage.cli_sha256 === receipt.stage2_sha256
            && files["share/zeo/receipt.txt"] === review.installer_receipt_sha256, "rollback did not execute audited candidate");
        const version = step === "rust" ? RUST_TAG.slice(1) : candidateVersion;
        require(stage.lsp_version === version, step + ": unexpected LSP version");
        const current = checkRollbackCommands(subdirectory, stage, cli, suffix, version, host);
        require(!active || active.equals(current), "rehearsal changed the active prefix path");
        active = current;
    }
    require(equal(inventories.candidate, inventories.reactivated), "candidate was not restored byte for byte");
}

const PARITY_CASES = {
    positive: ["compile"], negative: ["diagnostics"], runtime: ["execution"], interop: ["c", "cpp"],
    verification: ["export", "proof"], "source-tools": ["cli", "lsp"], editor: ["activation"], sdk: ["consumer"],
    "self-build-performance": ["clean", "warm"],
};

function parityCandidateHosts(root: string, approved: Partial<Record<Host, any>>, revision: string) {
    require(keysAre(approved, Object.keys(HOSTS)), "parity requires all authenticated host inputs");
    return Object.fromEntries(Object.entries(approved).map(([host, row]) => {
        const path = join(root, host, "offline/receipt.txt");
        authenticate(path, row.installer_receipt_sha256);
        const receipt = readFields(path);
        requireCandidate(receipt, host as Host, revision, row.archive_sha256);
        const rust = row.parity_rust_sha256;
        require(hex(rust) && rust !== receipt.stage2_sha256, host + ": independent Rust compiler missing");
        return [host, { archive_sha256: row.archive_sha256, installer_receipt_sha256: row.installer_receipt_sha256,
            candidate_sha256: receipt.stage2_sha256, rust_sha256: rust }];
    }));
}

export function historicalSeedLimit(observed: any, referenceRevision: string) {
    if (referenceRevision !== HISTORICAL_SEED || observed.exit !== 1 || observed.stdout !== ""
        || (own(observed, "image_sha256") && observed.image_sha256 !== null)) return false;
    let envelope: any;
    try {
        envelope = parseJson(observed.stderr);
    } catch {
        return false;
    }
    if (!isObject(envelope) || !keysAre(envelope, ["diagnostics"])) return false;
    const diagnostics = envelope.diagnostics;
    if (!Array.isArray(diagnostics) || diagnostics.length !== 1 || !isObject(diagnostics[0])) return false;
    const diagnostic = diagnostics[0];
    const primary = diagnostic.primary;
    return diagnostic.severity === "error" && diagnostic.code === "E0001"
        && diagnostic.message === "generic specialization limit exceeded (256)" && isObject(primary)
        && String(primary.path ?? "").endsWith(".zeo") && integer(primary.byte_start) && integer(primary.byte_end)
        && Number(primary.byte_start) >= 0 && (primary.byte_start as number) < (primary.byte_end as number);
}

export function checkParity(root: string, digest: string | undefined, revision: string, indexDigest: string,
    approved: Partial<Record<Host, any>>) {
    require(digest !== undefined, "independent parity review missing");
    const parity = join(root, "parity");
    const path = join(parity, "review.json");
    authenticate(path, digest);
    const review = readJson(path);
    require(numeric(review.format) && Number(review.format) === 2 && review.revision === revision
        && review.index_sha256 === indexDigest && review.verdict === "accepted",
        "independent parity review is open, rejected, or bound to different candidate evidence");
    require(equal(review.unresolved_differences, []), "unresolved parity differences");
    const identities = parityCandidateHosts(root, approved, revision);
    require(equal(review.hosts, identities), "independent parity review compiler identities differ");
    require(keysAre(review.checks, PARITY_CHECKS), "parity coverage incomplete");
    for (const check of PARITY_CHECKS) {
        const item = review.checks[check];
        require(item.passed === true, "parity " + check + " failed");
        const evidence = join(parity, check + ".json");
        authenticate(evidence, item.sha256);
        const record = readJson(evidence);
        require(numeric(record.format) && Number(record.format) === 1 && record.revision === revision
            && record.category === check && keysAre(record.hosts, Object.keys(HOSTS)), check + ": structured parity coverage incomplete");
        for (const [host, cases] of Object.entries<any>(record.hosts)) {
            require(subset(PARITY_CASES[check], Object.keys(cases)), check + "/" + host + ": required parity observations missing");
            for (const [name, pair] of Object.entries<any>(cases)) {
                const prefix = check + "/" + host + "/" + name;
                require(fullMatch(/[a-z0-9][a-z0-9-]*/, name), check + "/" + host + ": invalid case name");
                const expected = pair.expected_exit;
                require(hex(pair.input_sha256) && integer(expected) && (check !== "negative" || expected !== 0),
                    prefix + ": invalid parity workload");
                for (const lane of ["candidate", "rust"] as const) {
                    const command = join(parity, check, host, name, lane + ".json");
                    authenticate(command, pair[lane + "_record_sha256"]);
                    const observed = readJson(command);
                    const argv = observed.argv;
                    require(observed.compiler_sha256 === identities[host][lane === "candidate" ? "candidate_sha256" : "rust_sha256"]
                        && observed.input_sha256 === pair.input_sha256 && integer(observed.exit)
                        && Array.isArray(argv) && argv.length && argv.every(arg => typeof arg === "string" && arg)
                        && typeof observed.stdout === "string" && typeof observed.stderr === "string",
                        prefix + ": " + lane + " command outcome or identity differs");
                    if (check === "self-build-performance" && lane === "rust") {
                        require(!historicalSeedLimit(observed, approved[host as Host].parity_rust_revision),
                            host + "/" + name + ": historical Rust seed hit its known specialization limit. No successful comparable self-build");
                    }
                    const successful = check !== "negative" && (check !== "runtime" || PARITY_CASES.runtime.includes(name));
                    require(observed.exit === expected && (!successful || expected === 0), prefix + ": " + lane + " did not satisfy the required exit");
                    if (check === "negative") require(observed.stdout.trim() || observed.stderr.trim(), host + "/" + name + ": missing " + lane + " diagnostic output");
                    if (check === "self-build-performance") {
                        const seconds = observed.elapsed_seconds;
                        require(numeric(seconds) && Number.isFinite(Number(seconds)) && Number(seconds) > 0 && hex(observed.image_sha256),
                            host + "/" + name + ": missing measured " + lane + " self-build or executable digest");
                    }
                }
            }
        }
    }
}

type Verdict = { passed: true } | { passed: false; reason: string };

export function check(root: string, revision: string, indexDigest: string, parityDigest?: string,
    inputs: CutoverInputs = { policyRoot: ROOT, rustDigests: RUST_ARCHIVES, fixtureInventory: expectedFixtureInventory }) {
    function capture(action: () => void): Verdict {
        try {
            action();
            return { passed: true };
        } catch (error) {
            return { passed: false, reason: errorText(error) };
        }
    }
    const approved: Partial<Record<Host, any>> = {};
    const index = capture(() => {
        require(hex(revision, 40), "expected full lowercase Git revision");
        const path = join(root, "index.json");
        authenticate(path, indexDigest);
        const document = readJson(path);
        require(numeric(document.format) && Number(document.format) === 1 && document.revision === revision, "candidate index revision mismatch");
        require(isObject(document.hosts) && subset(Object.keys(document.hosts), Object.keys(HOSTS)), "candidate index contains an undeclared host");
        Object.assign(approved, document.hosts);
    });
    const hosts = Object.fromEntries((Object.keys(HOSTS) as Host[]).map(host => {
        const row = approved[host];
        const args = [join(root, host), row, host, revision] as const;
        const actions = {
            offline: () => checkOffline(...args, row.archive_sha256, inputs.policyRoot),
            fixed_point: () => checkFixed(...args, row.archive_sha256, inputs.fixtureInventory, inputs.policyRoot),
            rollback: () => checkRollback(...args, row.archive_sha256, inputs.rustDigests),
        };
        const checks = Object.fromEntries(Object.entries(actions).map(([name, action]) => [
            name, own(approved, host) ? capture(action)
                : { passed: false, reason: "host missing from authenticated index" } as Verdict,
        ]));
        return [host, checks];
    }));
    const parity = capture(() => checkParity(root, parityDigest, revision, indexDigest, approved));
    const passed = index.passed && parity.passed && Object.values(hosts).every(checks =>
        Object.values(checks).every(record => record.passed));
    return { revision, hosts, parity, index, status: passed ? "evidence-complete" : "hold" };
}

export function main(argv: string[]): number {
    let args: Record<string, string> | null;
    try {
        args = cliOptions(argv, "check-cutover", ["evidence", "revision", "index-sha256", "report"], ["parity-review-sha256"]);
        if (!args) return 0;
    } catch (error) {
        console.error("check-cutover: " + errorText(error));
        return 2;
    }
    try {
        const report = check(args.evidence, args.revision.toLowerCase(), args["index-sha256"].toLowerCase(),
            args["parity-review-sha256"]?.toLowerCase());
        writeJson(args.report, report);
        console.log(report.status);
        return report.status === "evidence-complete" ? 0 : 1;
    } catch (error) {
        console.error("check-cutover: " + errorText(error));
        return 1;
    }
}
