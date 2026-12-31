import { readFileSync } from "node:fs";
import { join, posix, win32 } from "node:path";
import { check, checkFixed, checkOffline } from "./check-cutover.ts";
import { corpus, fileInventorySha256, reportBytes, type FileInventory } from "./corpus.ts";
import { EvidencePath, expectedWitnesses, LINUX_AUDIT_EVENTS } from "./cutover-offline.ts";
import { HOSTS, RUST_TAG, SOURCE, STAGES, WINDOWS_HOSTED, pinnedRustName, readJson, sha, shaBytes, type Host } from "./evidence.ts";
import { emissionMetadata } from "./qualify-fixed-point.ts";
import { document, executableFixture, fields, initializeReply, lspFixture, packTar, packZip, PROOF_CONTROLS,
    PROOF_NAMES, PROVENANCE, VERSION, write } from "./test-fixtures.ts";

export const REVISION = "a".repeat(40);
export const IDENTITY = "b".repeat(64);
const REFERENCE = "c".repeat(64);
const HOST_NAMES = Object.keys(HOSTS) as Host[];
export const LEANS = Object.fromEntries(HOST_NAMES.map(host => [host, { sha256: shaBytes(host), directory: host }]));
const SNAPSHOT = Buffer.from("frozen snapshot");
const FROZEN = shaBytes(SNAPSHOT);
const EMITTED = ["zeo_entry.c", "zeo_program.h", "zeo_unit_0.c"];
const ARTIFACTS = [...corpus()];
const C_OBSERVATIONS = ARTIFACTS.filter(step => step.artifact === "c").map(step => step.name);
export const OBSERVATIONS = [...ARTIFACTS.map(step => step.name),
    "probe-build-fold", "probe-build-missing-assembler", "probe-build-missing-source", "probe-build-unknown-symbol",
    "trap-debug-run", "trap-iteration-run", "trap-shipping-run",
    "valid-debug-run", "valid-iteration-run", "valid-shipping-run", "valid-unchecked-run"].sort();
const FIXTURE_INPUTS = Object.fromEntries(["invalid", "probe", "runtime", "valid", "verification"]
    .map(name => [name, { "sample.zeo": { bytes: 42, sha256: IDENTITY } }]));
const OFFLINE_COMMANDS = ("install check resolve analyze graph build executable run test lint fmt fmt-check lsp lsp-build "
    + "export lean-version suggest proof rollback-stage0 reactivate replay run-image test-image").split(" ");
const POSIX_COMMANDS = "archive-compile-a archive-compile-b archive-link-a archive-link-b archive-dependencies archive-reuse".split(" ");
const POSIX_FAILURES = "output-directory link-failure compile-failure missing-host-asset".split(" ");
const AUDIT_DENIALS = "direct indirect sibling-image long-nonce nested-image".split(" ");
const ENDPOINTS = ["external-ipv4", "loopback-InterNetwork", "loopback-InterNetworkV6"];
const PARITY_CASES = {
    positive: ["compile"], negative: ["diagnostics"], runtime: ["execution"], interop: ["c", "cpp"],
    verification: ["export", "proof"], "source-tools": ["cli", "lsp"], editor: ["activation"], sdk: ["consumer"],
    "self-build-performance": ["clean", "warm"],
};

export class CutoverFixture {
    readonly root: string;
    private leanFile: string;
    private snapshotFile: string;
    readonly rustDigests = {} as Record<Host, string>;
    readonly hosts: Partial<Record<Host, Record<string, string>>>;

    constructor(root: string) {
        this.root = root;
        this.leanFile = join(root, "scripts/self-hosted-release/lean.json");
        this.snapshotFile = join(root, "docs/bootstrap-snapshot-v1.json");
        document(this.leanFile, LEANS);
        document(this.snapshotFile, { hosts: Object.fromEntries(HOST_NAMES.map(host => [host, { archive_sha256: FROZEN }])) });
        this.hosts = Object.fromEntries(HOST_NAMES.map(host => [host, this.hostFixture(host)]));
    }

    private hostFixture(host: Host) {
        const directory = join(this.root, host);
        const offline = join(directory, "offline");
        const [system, machines, network] = HOSTS[host];
        const inv = EMITTED.map(name => `${IDENTITY}  ${name}\n`).join("");
        const lock = Buffer.from("compiler lock\n");
        const files: Record<string, Buffer> = {
            "compiler/package.lock": lock, "compiler/package.toml": Buffer.from("compiler manifest"),
            "packages/zeo/package.toml": Buffer.from("package manifest"), "index.json": readFileSync(this.snapshotFile),
            "release/lean.json": readFileSync(this.leanFile), "snapshot.tar": SNAPSHOT,
            "compiler/src/lsp/server.zeo": Buffer.from(`const VERSION: Text = "${VERSION}";\n`),
            "runtime/integer.c": Buffer.from("runtime"),
            "verification/lean/lean-toolchain": Buffer.from("lean"),
            "assets/wasi-wit-0.3.0.tar.gz": Buffer.from("wit 0.3.0"),
            "assets/wasi-wit-0.3.1.tar.gz": Buffer.from("wit 0.3.1"),
            "assets/source-only.txt": Buffer.from("bundled only"),
        };
        if (system === "Windows") {
            const profile = host === "windows-x64" ? "ordinary allow console forbid" : "ordinary allow forbid";
            files["release/test-windows-audit.cmake"] = Buffer.from(`foreach(policy ${profile})\nendforeach()\n`);
        }
        const metadata = {
            format: 1, revision: REVISION, host, lock_sha256: shaBytes(lock), stage0_sha256: FROZEN,
            payload: { compiler: "directory", "compiler/src": "directory", "compiler/src/lsp": "directory",
                runtime: "directory", verification: "directory", "verification/lean": "directory", assets: "directory",
                packages: "directory", "packages/zeo": "directory",
                ...Object.fromEntries(Object.entries(files).map(([name, content]) => [name, shaBytes(content)])) },
        };
        const distribution = Buffer.from(JSON.stringify(metadata));
        const archive = join(directory, "source.tar");
        const archiveDigest = packTar(archive, { ...files, "distribution.json": distribution });
        const declared = { revision: REVISION, host, archive_sha256: archiveDigest };
        const installer = {
            host, revision: REVISION, source_archive_sha256: archiveDigest, compiler_lock_sha256: shaBytes(lock),
            fixed_point_sha256: shaBytes(inv), stage0_archive_sha256: FROZEN,
            stage0_sha256: REFERENCE, bridge_sha256: shaBytes("bridge"), stage1_sha256: IDENTITY, stage2_sha256: IDENTITY,
        };
        const installerDigest = fields(join(offline, "receipt.txt"), installer);
        const hosted = host === "windows-arm64";
        const result = { ...declared, result: hosted ? "audited" : "qualified",
            network: hosted ? "pending-hosted-windows-controls" : network, lean_sha256: LEANS[host].sha256,
            interpreter_controls: "direct,indirect,bundled" };
        const row: Record<string, string> = {
            archive_sha256: archiveDigest, installer_receipt_sha256: installerDigest,
            offline_result_sha256: fields(join(offline, "result.txt"), result), parity_rust_sha256: REFERENCE,
        };
        if (hosted) this.hostedFixture(directory, result, row);
        this.offlineFixture(offline, host, system, result);
        row.native_tools_sha256 = sha(join(offline, "native-tools.sha256"));
        for (const stage of ["stage2", "stage3"]) write(join(offline, stage + "-c.sha256"), inv);
        write(join(offline, "rollback.sha256"), `${REFERENCE}  frozen-v1-stage0\n${IDENTITY}  candidate\n${REFERENCE}  rollback\n${IDENTITY}  reactivation\n`);

        const describe = (data: Buffer) => ({ bytes: data.length, sha256: shaBytes(data) });
        const packages: FileInventory = { "zeo/": null, "zeo/package.toml": describe(files["packages/zeo/package.toml"]) };
        const runtime: FileInventory = { "packages/": null, "source/": null, "source/compiler/": null, "packages/zeo/": null,
            "source/compiler/src/": null, "source/compiler/src/lsp/": null, "source/runtime/": null,
            "source/verification/": null, "source/verification/lean/": null, "source/assets/": null,
            "packages/zeo/package.toml": packages["zeo/package.toml"], "distribution.json": describe(distribution) };
        for (const [name, content] of Object.entries(files)) {
            if (["compiler/", "runtime/", "verification/", "assets/wasi-wit-"].some(prefix => name.startsWith(prefix))) {
                runtime["source/" + name] = describe(content);
            }
        }
        const emission = emissionMetadata(installer, packages, shaBytes(files["compiler/package.toml"]));
        const generation = {
            producer_sha256: IDENTITY, inventory_sha256: installer.fixed_point_sha256,
            files: Object.fromEntries(EMITTED.map(name => [name, { bytes: 42, sha256: IDENTITY }])),
            metadata_sha256: shaBytes(reportBytes(emission)),
            c_inventory_sha256: Object.fromEntries(C_OBSERVATIONS.map(name => [name, IDENTITY])),
            observations: OBSERVATIONS.length, observation_names: OBSERVATIONS, corpus_failures: [],
        };
        const corruption = Object.fromEntries([["c-unit", "generated-c/zeo_unit_0.c"],
            ["header", "generated-c/zeo_program.h"], ["metadata", "emission.json"]].map(([label, changed]) =>
            [label, { changed, mismatches: [changed], rejected: true }]));
        const proof = Object.fromEntries(PROOF_NAMES.map(name => [name, Object.fromEntries(PROOF_CONTROLS.map(label => [
            label, { rejected: true, ...(PROVENANCE.includes(label) ? { error: "provenance mismatch" } :
                { mismatches: { [name]: ["files"] } }) },
        ]))]));
        const native = system === "Windows" ? { WindowsSDKVersion: "10.0.0.0", VCToolsVersion: "14.52.1" }
            : system === "Darwin" ? { SDKROOT: "/Developer/SDKs/Test.sdk" } : {};
        row.fixed_point_sha256 = document(join(directory, "fixed-point.json"), {
            format: 1, matrix: 1, required_observations: OBSERVATIONS.length, passed: true, declared,
            host_environment: { system, machine: [...machines].sort()[0], native, python: "3.12.3" },
            receipt: installer,
            stages: { stage1: { ...generation, emitted_tree: "stage2-c" }, stage2: { ...generation, emitted_tree: "stage3-c" } },
            proof_errors: {}, emission_mismatches: [], raw_corpus: { mismatches: {}, c_layout_differences: [] },
            corpus: { mismatches: {}, c_layout_differences: [], artifact_kinds_match: true },
            corruption_controls: corruption, proof_controls: proof, runtime_payload_sha256: fileInventorySha256(runtime),
            fixtures: FIXTURE_INPUTS, packages,
        });
        const stages = this.rollbackFixture(directory, host);
        row.rollback_sha256 = document(join(directory, "rollback/result.json"), {
            format: 3, passed: true, revision: REVISION, host, source_archive_sha256: archiveDigest,
            installer_receipt_sha256: installerDigest, rust_tag: RUST_TAG, rust_archive_sha256: this.rustDigests[host], stages,
        });
        return row;
    }

    private offlineFixture(offline: string, host: Host, system: string, result: Record<string, string>) {
        const windows = system === "Windows";
        const suffix = windows ? ".exe" : "";
        const paths = windows ? win32 : posix;
        const root = windows ? "C:\\scratch\\replay" : "/scratch/replay";
        const at = (...parts: string[]) => paths.join(root, ...parts);
        const toolsRoot = windows ? "C:\\native" : "/usr/bin";
        const cmake = paths.join(toolsRoot, "cmake" + suffix);
        const compiler = paths.join(toolsRoot, windows ? "cl.exe" : system === "Darwin" ? "cc" : "gcc");
        const compilerId = windows ? "MSVC 19.44.1.0" : system === "Darwin" ? "AppleClang 21.0.0" : "GNU 11.4.0";
        const ninja = paths.join(toolsRoot, "ninja" + suffix);
        const log = (name: string, args: string[], cwd = root) =>
            write(join(offline, name + ".command.txt"), ["cwd=" + cwd, ...args, ""].join("\n"));
        const mode = result.network === "pending-hosted-windows-controls" ? "smoke" : "offline";
        const audit = (name: string, args: string[]) => {
            const prefix = windows ? [at("control/windows-audit.exe"), mode, root, at("allow.txt")]
                : system === "Darwin" ? ["/usr/bin/sandbox-exec", "-f", at("evidence/offline.sb")]
                : ["/usr/bin/unshare", "--net", "--", "/usr/bin/strace", "--seccomp-bpf", "-f", "-q", "-s", "4096", "-e",
                    "trace=" + [...LINUX_AUDIT_EVENTS].sort().join(","), "-o", at("evidence", name + ".trace"), "--"];
            log(name, [...prefix, ...args]);
        };
        audit("replay", [cmake, "-DZEO_ARCHIVE=" + at("source.tar"), "-DZEO_SHA256=" + result.archive_sha256,
            "-DZEO_HOST=" + host, "-DZEO_REVISION=" + REVISION, "-DZEO_WORK=" + root, "-DZEO_LEAN_ARCHIVE=" + at("lean.tar"),
            "-DZEO_LEAN_DIRECTORY=" + host, "-DZEO_JOBS=2", "-P", at("support/release/matrix.cmake")]);
        log("install", [cmake, "-P", at("support/release/install.cmake")], at("workspace"));
        log("executable", [at("workspace", "offline-probe" + suffix)], at("workspace"));
        log("lean-version", [at("proof-tool", host, "bin", "lean" + suffix), "--version"], at("workspace"));
        write(join(offline, "install.stdout"), ["stage0", "stage1", "stage2"].map(stage =>
            `-- ${cmake};-S;source;-B;${stage};-DCMAKE_C_COMPILER:FILEPATH=${compiler};-DCMAKE_MAKE_PROGRAM:FILEPATH=${ninja}\n`
            + `-- The C compiler identification is ${compilerId}\n-- Check for working C compiler: ${compiler} - skipped\n`).join(""));
        for (const [name, witnessPath] of Object.entries(expectedWitnesses(new EvidencePath(root, windows), suffix))) {
            const witness = String(witnessPath);
            const indirect = name === "indirect";
            const wrappers = indirect ? [cmake, "-E", "env", cmake, "-E", "env"] : [];
            audit(name, [...wrappers, witness, "-E", "true"]);
            const denied = AUDIT_DENIALS.includes(name);
            if (system === "Linux") {
                write(join(offline, name + ".exec.txt"),
                    [...(indirect ? [cmake, cmake] : []), (denied ? "forbidden " : "") + witness, ""].join("\n"));
            } else if (windows) {
                const events = indirect ? ["audit exec 1 " + cmake, "audit exec 2 " + cmake] : [];
                events.push("audit exec 3 " + witness);
                if (denied) events.push("audit forbidden exec " + witness);
                write(join(offline, name + ".stderr"), events.join("\n"));
            } else {
                const stderr = indirect ? "operation not permitted"
                    : denied ? `sandbox-exec: execvp() of '${witness}' failed: Operation not permitted` : "";
                write(join(offline, name + ".stderr"), stderr);
            }
        }
        const observed = [cmake, compiler, ninja];
        write(join(offline, "replay.exec.txt"), observed.join("\n") + "\n");
        write(join(offline, "replay.stderr"), windows ? observed.map((tool, i) => `audit exec ${i + 1} ${tool}\n`).join("") : "");
        write(join(offline, "offline.sb"), "(deny process-exec)\n(deny network*)\n");
        this.languageWitnesses(offline, at, suffix, log);
        for (const name of OFFLINE_COMMANDS) write(join(offline, name + ".exit"), "0\n");
        for (const name of AUDIT_DENIALS) write(join(offline, name + ".exit"), windows ? "126" : system === "Darwin" ? "71" : "0");
        write(join(offline, "publish-existing.exit"), "1\n");
        for (const [name, output] of [["lean-version", "Lean version 4.24.0"], ["executable", "offline package"],
            ["test", "arrival fills the last slot"]]) write(join(offline, name + ".stdout"), output);
        for (const [name, state] of [["export", "exported"], ["suggest", "candidates"], ["proof", "verified"]]) {
            document(join(offline, name, "report.json"), { state });
        }
        let tools: string[];
        if (windows) {
            const arch = host.split("-")[1];
            tools = ["cl", "link", "lib", "cmake", "ninja"].map(name => `C:/native/${name}.exe`);
            tools.push(...["rc", "mt"].map(name => `C:/Windows Kits/10/bin/10.0.0.0/${arch}/${name}.exe`));
            const modern = host === "windows-x64";
            for (const number of [1, 2, 3]) {
                for (const label of modern ? ["ordinary", "allow", "console", "forbid"] : ["ordinary", "allow", "forbid"]) {
                    const name = `mixed-${label}-${number}`;
                    const work = at("mixed-process-controls", `${label}-${number}`);
                    const workload = label === "ordinary" || label === "console" ? label : "mixed";
                    const args = [at("control/windows-audit.exe"), mode, work, paths.join(work, "allow.txt"),
                        paths.join(work, "probe.exe"), workload];
                    write(join(offline, name + ".command.txt"), args.join("\n"));
                    write(join(offline, name + ".exit"), label === "forbid" ? "126" : "37");
                    let stderr = "audit exec program\n";
                    if (label === "forbid") stderr += `audit forbidden exec ${paths.join(work, "marker.exe")}\n`;
                    else if (label !== "ordinary") stderr += modern
                        ? "audit exec program/marker.exe\naudit stopping idle MSVC PDB server 1\naudit reaped idle MSVC PDB server 1\n"
                        : "audit detached idle MSVC PDB server 1\n";
                    write(join(offline, name + ".stderr"), stderr);
                }
            }
        } else {
            for (const name of POSIX_COMMANDS) write(join(offline, name + ".exit"), "0");
            for (const name of POSIX_FAILURES) write(join(offline, name + ".exit"), "1");
            tools = ["cc", "gcc", "clang", "ar", "ld", "cmake", "ninja", "xcrun"].map(name => "/usr/bin/" + name);
            if (system === "Darwin") tools.push("/Developer/usr/bin/clang");
        }
        write(join(offline, "native-tools.sha256"), tools.map(tool => `${IDENTITY}  ${tool}\n`).join(""));
    }

    private languageWitnesses(offline: string, at: (...parts: string[]) => string, suffix: string,
        log: (name: string, args: string[], cwd: string) => string) {
        const work = at("workspace");
        log("graph", [at("active/bin", "zeo-dev" + suffix), "graph", "locked-probe/package.toml", "--target", "probe",
            "--locked", "--package-cache", at("active/share/zeo/packages")], work);
        const probe = "compiler-prerequisites@editable:" + IDENTITY;
        const core = "zeo-core@0.2.7:" + IDENTITY;
        const std = "zeo-std@0.2.11:" + IDENTITY;
        const graph = [["package", probe, "compiler-prerequisites"], ["package", core, "zeo-core"], ["package", std, "zeo-std"],
            ["dependency", probe, "core", core], ["dependency", probe, "std", std], ["dependency", std, "core", core],
            ["module", probe, "driver"], ["module", std, "console"]];
        write(join(offline, "graph.stdout"), graph.map(fields => fields.join("\t")).join("\n"));
        const textDocument = { uri: "file://" + (suffix ? "/" : "") + at("workspace", "format.zeo").replace(/\\/g, "/") };
        log("lsp", [at("workspace", "lsp-probe" + suffix), at("active/bin", "zeo-lsp" + suffix),
            JSON.stringify({ method: "textDocument/didOpen", params: {
                textDocument: { ...textDocument, text: "fn overlay() -> i32 { return 0; }\n" },
            } }),
            JSON.stringify({ method: "textDocument/documentSymbol", id: 2, params: { textDocument } })], work);
        const replies = [initializeReply, { jsonrpc: "2.0", id: 2, result: [
            { name: "overlay", kind: 12, selectionRange: { start: { line: 0, character: 3 }, end: { line: 0, character: 10 } } },
        ] }, { jsonrpc: "2.0", id: 3, result: null }];
        write(join(offline, "lsp.stdout"), replies.map(value => JSON.stringify(value)).join("\n"));
    }

    private hostedFixture(directory: string, worker: Record<string, string>, row: Record<string, string>) {
        const phases = [["before-policy", "agent"], ["before-policy", "worker-child"],
            ["before-replay", "agent"], ["before-replay", "worker-child"],
            ["after-replay", "agent"], ["after-replay", "worker-child"], ["after-policy", "worker-child"]];
        const addresses = ["1.1.1.1", "127.0.0.1", "::1"];
        const rows = phases.map(([phase, identity], index) => JSON.stringify({ phase, identity,
            endpoints: ENDPOINTS.map((name, i) => ({ name, port: 443, address: addresses[i],
                status: index === 3 || index === 5 ? "AccessDenied" : "connected" })) }));
        const digest = write(join(directory, "host-evidence/network-controls.jsonl"), rows.join("\n"));
        row.host_result_sha256 = fields(join(directory, "host-evidence/result.txt"), { ...worker, result: "qualified",
            network: WINDOWS_HOSTED, worker_receipt_sha256: row.offline_result_sha256, network_controls_sha256: digest });
    }

    private rollbackFixture(directory: string, host: Host) {
        const windows = host.startsWith("windows-");
        const suffix = windows ? ".exe" : "";
        const paths = windows ? win32 : posix;
        const root = windows ? "C:\\scratch\\rollback" : "/tmp/rollback";
        const binary = Buffer.from("published binary");
        const rustDigest = shaBytes(binary);
        const rustBins = Object.fromEntries(["zeo", "zeo-lsp"].map(name => ["bin/" + name + suffix, binary]));
        const archive = join(directory, pinnedRustName(host));
        this.rustDigests[host] = (windows ? packZip : packTar)(archive, rustBins);
        return STAGES.map(step => {
            const location = join(directory, "rollback", step);
            const rust = step === "rust";
            const cli = rust ? "zeo" : "zeo-dev";
            const identity = rust ? rustDigest : IDENTITY;
            const hashes = Object.fromEntries([cli, "zeo-lsp"].map(name => ["bin/" + name + suffix, identity]));
            if (rust) hashes.bin = "directory";
            else hashes["share/zeo/receipt.txt"] = sha(join(directory, "offline/receipt.txt"));
            const compiler = paths.join(root, "active/bin", cli + suffix);
            const lsp = paths.join(root, "active/bin", "zeo-lsp" + suffix);
            const image = paths.join(root, "evidence", step, "example" + suffix);
            const { events, stdout } = lspFixture();
            const commands = Object.fromEntries([
                ["version", [compiler, rust ? "--version" : "--help"], rust ? "zeo " + VERSION : "usage: zeo-dev source"],
                ["check", [compiler, "check", "app.zeo"], ""], ["build", [compiler, "build", "app.zeo", "-o", image], ""],
                ["lsp", [lsp], stdout], ["image", [image], ""],
            ].map(([label, argv, output]) => [
                label, { json: document(join(location, label + ".json"), { argv, exit: label === "image" ? 42 : 0 }),
                    stderr: write(join(location, label + ".stderr"), ""), stdout: write(join(location, label + ".stdout"), output as Buffer | string) },
            ]));
            return { step, cli_sha256: identity, lsp_sha256: identity, lsp_version: VERSION,
                inventory_sha256: document(join(location, "inventory.json"), hashes), commands_sha256: commands,
                source_sha256: write(join(location, "app.zeo"), SOURCE),
                image_sha256: write(join(location, "example" + suffix), executableFixture(host)),
                transcript_sha256: document(join(location, "lsp.transcript.json"), events) };
        });
    }

    index() { return document(join(this.root, "index.json"), { format: 1, revision: REVISION, hosts: this.hosts }); }

    parity(index = this.index()) {
        const root = join(this.root, "parity");
        const identities = Object.fromEntries(HOST_NAMES.map(host => {
            const row = this.hosts[host]!;
            return [host, { archive_sha256: row.archive_sha256, installer_receipt_sha256: row.installer_receipt_sha256,
                candidate_sha256: IDENTITY, rust_sha256: REFERENCE }];
        }));
        const checks = Object.fromEntries(Object.entries(PARITY_CASES).map(([category, names]) => {
            const coverage = Object.fromEntries(HOST_NAMES.map(host => [host, Object.fromEntries(names.map(name => {
                const exit = Number(category === "negative");
                const pair: Record<string, number | string> = { expected_exit: exit, input_sha256: IDENTITY };
                for (const lane of ["candidate", "rust"] as const) {
                    pair[lane + "_record_sha256"] = document(join(root, category, host, name, lane + ".json"),
                        { argv: ["compiler", name], exit, elapsed_seconds: 1, image_sha256: IDENTITY,
                            compiler_sha256: identities[host][lane === "candidate" ? "candidate_sha256" : "rust_sha256"],
                            input_sha256: IDENTITY,
                            stdout: "witness", stderr: "" });
                }
                return [name, pair];
            }))]));
            return [category, { passed: true, sha256: document(join(root, category + ".json"),
                { format: 1, revision: REVISION, category, hosts: coverage }) }];
        }));
        return document(join(root, "review.json"), { format: 2, revision: REVISION, index_sha256: index,
            verdict: "accepted", unresolved_differences: [], checks, hosts: identities });
    }

    report(parity?: string) {
        return check(this.root, REVISION, this.index(), parity, {
            policyRoot: this.root, fixtureInventory: () => FIXTURE_INPUTS, rustDigests: this.rustDigests,
        });
    }

    offline(host: Host) {
        const row = this.hosts[host]!;
        return checkOffline(join(this.root, host), row, host, REVISION, row.archive_sha256, this.root);
    }

    fixed(host: Host) {
        const row = this.hosts[host]!;
        return checkFixed(join(this.root, host), row, host, REVISION, row.archive_sha256, () => FIXTURE_INPUTS, this.root);
    }

    changeJson(host: Host, relative: string, indexKey: string, mutate: (record: any) => unknown) {
        const path = join(this.root, host, relative);
        const review = readJson(path);
        mutate(review);
        this.hosts[host]![indexKey] = document(path, review);
    }
}
