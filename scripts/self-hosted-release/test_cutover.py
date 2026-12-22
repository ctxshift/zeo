import hashlib
import importlib.util
import io
import json
import os
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path, PurePosixPath, PureWindowsPath
from unittest.mock import patch

from cutover_evidence import (HOSTS, LSP_EXIT, LSP_INITIALIZE, LSP_INITIALIZED, RUST_TAG, SOURCE, STAGES,
                              lsp_shutdown, pinned_rust_name, sha)
from cutover_image import check_native_image
from cutover_offline import LINUX_AUDIT_EVENTS, expected_witnesses


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(f"{name}.py"))
    script = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(script)
    return script


gate = load_script("check-cutover")
rehearsal = load_script("rehearse-rollback")
REVISION = "a" * 40
IDENTITY = "b" * 64
REFERENCE = "c" * 64
LEANS = {
    host: {"sha256": hashlib.sha256(host.encode()).hexdigest(), "directory": host}
    for host in HOSTS
}
SNAPSHOT = b"frozen snapshot"
FROZEN = hashlib.sha256(SNAPSHOT).hexdigest()
EMITTED = {"zeo_entry.c", "zeo_program.h", "zeo_unit_0.c"}
VERSION = "0.3.5"
SHUTDOWN_ID = 3819473
FIXTURE_INPUTS = {name: {"sample.zeo": {"bytes": 42, "sha256": IDENTITY}} for name in gate.FIXTURES}


def executable_fixture(host):
    data = bytearray(1024)
    if host.startswith("linux-"):
        data[:7] = b"\x7fELF\x02\x01\x01"
        machine = 183 if host == "linux-arm64" else 62
        struct.pack_into("<HHIQQQIHHHHHH", data, 16, 3, machine, 1, 256, 64, 0, 0, 64, 56, 1, 0, 0, 0)
        struct.pack_into("<IIQQQQQQ", data, 64, 1, 5, 0, 0, 0, 512, 512, 4096)
    elif host.startswith("windows-"):
        data[:2] = b"MZ"
        struct.pack_into("<I", data, 60, 64)
        data[64:68] = b"PE\0\0"
        machine = 0xaa64 if host == "windows-arm64" else 0x8664
        struct.pack_into("<HHIIIHH", data, 68, machine, 1, 0, 0, 0, 112, 2)
        struct.pack_into("<H", data, 88, 0x20b)
        struct.pack_into("<I", data, 104, 4096)
        struct.pack_into("<II", data, 144, 8192, 512)
        struct.pack_into("<IIII", data, 208, 512, 4096, 512, 512)
        struct.pack_into("<I", data, 236, 0x20000000)
    else:
        struct.pack_into("<8I", data, 0, 0xfeedfacf, 0x100000c, 0, 2, 2, 96, 0, 0)
        struct.pack_into("<II16s4Q4I", data, 32, 0x19, 72, b"__TEXT", 0, 1024, 0, 1024, 7, 5, 0, 0)
        struct.pack_into("<IIQQ", data, 104, 0x80000028, 24, 256, 0)
    return bytes(data)


def write(path, raw):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(raw)
    return sha(path)


def document(path, value):
    return write(path, json.dumps(value, sort_keys=True).encode())


def fields(path, value):
    return write(path, "".join(f"{key}={item}\n" for key, item in value.items()).encode())


def pack(path, files):
    with tarfile.open(path, "w") as archive:
        for name, data in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            archive.addfile(entry, io.BytesIO(data))


def lsp_fixture():
    replies = iter((
        {"jsonrpc": "2.0", "id": 1, "result": {
            "serverInfo": {"name": "zeo-lsp", "version": VERSION}, "capabilities": {},
        }},
        {"jsonrpc": "2.0", "id": SHUTDOWN_ID, "result": None},
    ))
    output = io.BytesIO()
    transcript = []
    for request in (LSP_INITIALIZE, LSP_INITIALIZED, lsp_shutdown(SHUTDOWN_ID), LSP_EXIT):
        transcript.append({"sent": request})
        if "id" in request:
            reply = next(replies)
            rehearsal.send_lsp_message(output, reply)
            transcript.append({"received": reply})
    transcript.append({"exit": 0, "stdin_open": True})
    return transcript, output.getvalue()


class CutoverTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.rust_pins = {}
        for key, value in (("ROOT", self.root), ("RUST_ARCHIVES", self.rust_pins)):
            change = patch.object(gate, key, value)
            change.start()
            self.addCleanup(change.stop)
        fixture_inputs = patch.object(gate, "expected_fixture_inventory", return_value=FIXTURE_INPUTS)
        fixture_inputs.start()
        self.addCleanup(fixture_inputs.stop)
        self.lean_file = self.root / "scripts/self-hosted-release/lean.json"
        self.snapshot_file = self.root / "docs/bootstrap-snapshot-v1.json"
        document(self.lean_file, LEANS)
        document(self.snapshot_file, {"hosts": {host: {"archive_sha256": FROZEN} for host in HOSTS}})
        self.hosts = {host: self.host_fixture(host) for host in HOSTS}

    def host_fixture(self, host):
        directory = self.root / host
        offline = directory / "offline"
        system, machines, network = HOSTS[host]
        inv = "".join(f"{IDENTITY}  {name}\n" for name in sorted(EMITTED)).encode()
        lock = b"compiler lock\n"
        files = {
            "compiler/package.lock": lock, "compiler/package.toml": b"compiler manifest",
            "packages/zeo/package.toml": b"package manifest", "index.json": self.snapshot_file.read_bytes(),
            "release/lean.json": self.lean_file.read_bytes(), "snapshot.tar": SNAPSHOT,
            "compiler/src/lsp/server.zeo": f'const VERSION: Text = "{VERSION}";\n'.encode(),
        }
        if host.startswith("windows-"):
            profile = "ordinary allow console forbid" if host == "windows-x64" else "ordinary allow forbid"
            files["release/test-windows-audit.cmake"] = f"foreach(policy {profile})\nendforeach()\n".encode()
        metadata = {
            "format": 1, "revision": REVISION, "host": host,
            "lock_sha256": hashlib.sha256(lock).hexdigest(), "stage0_sha256": FROZEN,
            "payload": {"compiler": "directory", "packages": "directory", "packages/zeo": "directory",
                        **{name: hashlib.sha256(data).hexdigest() for name, data in files.items()}},
        }
        archive = directory / "source.tar"
        directory.mkdir()
        pack(archive, dict(files, **{"distribution.json": json.dumps(metadata).encode()}))
        archive_digest = sha(archive)
        result = {"revision": REVISION, "host": host, "archive_sha256": archive_digest}
        installer = {
            "host": host, "revision": REVISION, "source_archive_sha256": archive_digest,
            "compiler_lock_sha256": hashlib.sha256(lock).hexdigest(),
            "fixed_point_sha256": hashlib.sha256(inv).hexdigest(),
            "stage0_archive_sha256": FROZEN, "stage0_sha256": REFERENCE,
            "stage1_sha256": IDENTITY, "stage2_sha256": IDENTITY,
        }
        installer_digest = fields(offline / "receipt.txt", installer)
        result.update(result="qualified", network=network, lean_sha256=LEANS[host]["sha256"],
                      interpreter_controls="direct,indirect,bundled")
        if host == "windows-arm64":
            result.update(result="audited", network="pending-hosted-windows-controls")
        row = {
            "archive_sha256": archive_digest, "installer_receipt_sha256": installer_digest,
            "offline_result_sha256": fields(offline / "result.txt", result), "parity_rust_sha256": REFERENCE,
        }
        if host == "windows-arm64":
            self.hosted_fixture(directory, result, row)
        self.offline_fixture(offline, host, system, result)
        row["native_tools_sha256"] = sha(offline / "native-tools.sha256")
        for stage in ("stage2", "stage3"):
            write(offline / f"{stage}-c.sha256", inv)
        write(offline / "rollback.sha256", (
            f"{REFERENCE}  frozen-v1-stage0\n{IDENTITY}  candidate\n"
            f"{REFERENCE}  rollback\n{IDENTITY}  reactivation\n"
        ).encode())
        packages, runtime, manifest = gate.fixed_inputs(archive)
        emission = gate.emission_metadata(installer, packages, manifest)
        generation = {
            "producer_sha256": IDENTITY, "inventory_sha256": installer["fixed_point_sha256"],
            "files": {name: {"bytes": 42, "sha256": IDENTITY} for name in EMITTED},
            "metadata_sha256": hashlib.sha256(gate.report_bytes(emission)).hexdigest(),
            "c_inventory_sha256": dict.fromkeys(gate.C_OBSERVATIONS, IDENTITY),
            "observations": len(gate.OBSERVATIONS), "observation_names": gate.OBSERVATIONS, "corpus_failures": [],
        }
        corruption = {}
        for label, changed in (("c-unit", "generated-c/zeo_unit_0.c"),
                               ("header", "generated-c/zeo_program.h"), ("metadata", "emission.json")):
            corruption[label] = {"changed": changed, "mismatches": [changed], "rejected": True}
        proof = {
            name: {label: dict(rejected=True, **({"error": "provenance mismatch"} if label in {
                "manifest-producer", "report-producer", "manifest-digest",
            } else {"mismatches": {name: ["files"]}})) for label in gate.PROOF_CONTROLS}
            for name in gate.PROOF_OBSERVATIONS
        }
        native = {"WindowsSDKVersion": "10.0.0.0", "VCToolsVersion": "14.52.1"} if system == "Windows" else (
            {"SDKROOT": "/Developer/SDKs/Test.sdk"} if system == "Darwin" else {}
        )
        row["fixed_point_sha256"] = document(directory / "fixed-point.json", {
            "format": 1, "matrix": gate.MATRIX, "required_observations": len(gate.OBSERVATIONS), "passed": True,
            "declared": {key: result[key] for key in ("host", "revision", "archive_sha256")},
            "host_environment": {"system": system, "machine": sorted(machines)[0],
                                 "native": native, "python": "3.12.3"},
            "receipt": installer, "stages": {"stage1": dict(generation, emitted_tree="stage2-c"),
                                             "stage2": dict(generation, emitted_tree="stage3-c")},
            "proof_errors": {}, "emission_mismatches": [],
            "raw_corpus": {"mismatches": {}, "c_layout_differences": []},
            "corpus": {"mismatches": {}, "c_layout_differences": [], "artifact_kinds_match": True},
            "corruption_controls": corruption, "proof_controls": proof,
            "runtime_payload_sha256": gate.file_inventory_sha256(runtime),
            "fixtures": FIXTURE_INPUTS,
            "packages": packages,
        })
        rollback = self.rollback_fixture(directory, host)
        row["rollback_sha256"] = document(directory / "rollback/result.json", {
            "format": 3, "passed": True, "revision": REVISION, "host": host,
            "source_archive_sha256": archive_digest, "installer_receipt_sha256": installer_digest,
            "rust_tag": RUST_TAG, "rust_archive_sha256": self.rust_pins[host], "stages": rollback,
        })
        return row

    def offline_fixture(self, offline, host, system, result):
        path_type = PureWindowsPath if system == "Windows" else PurePosixPath
        suffix = ".exe" if system == "Windows" else ""
        root = path_type("C:/scratch/replay" if suffix else "/scratch/replay")
        tools_root = path_type("C:/native" if suffix else "/usr/bin")
        cmake = tools_root / f"cmake{suffix}"
        compiler = tools_root / {"Windows": "cl.exe", "Darwin": "cc", "Linux": "gcc"}[system]
        compiler_id = {"Windows": "MSVC 19.44.1.0", "Darwin": "AppleClang 21.0.0", "Linux": "GNU 11.4.0"}[system]
        ninja = tools_root / f"ninja{suffix}"

        def log(name, argv, cwd=root):
            write(offline / f"{name}.command.txt", ("\n".join([f"cwd={cwd}", *map(str, argv)]) + "\n").encode())

        def audit(name, argv):
            if system == "Windows":
                mode = "smoke" if result["network"] == "pending-hosted-windows-controls" else "offline"
                prefix = [root / "control/windows-audit.exe", mode, root, root / "allow.txt"]
            elif system == "Darwin":
                prefix = ["/usr/bin/sandbox-exec", "-f", root / "evidence/offline.sb"]
            else:
                prefix = ["/usr/bin/unshare", "--net", "--", "/usr/bin/strace", "--seccomp-bpf",
                          "-f", "-q", "-s", "4096", "-e", "trace=" + ",".join(sorted(LINUX_AUDIT_EVENTS)),
                          "-o", root / f"evidence/{name}.trace", "--"]
            log(name, [*prefix, *argv])

        audit("replay", [cmake, f"-DZEO_ARCHIVE={root / 'source.tar'}", f"-DZEO_SHA256={result['archive_sha256']}",
                         f"-DZEO_HOST={host}", f"-DZEO_REVISION={REVISION}", f"-DZEO_WORK={root}",
                         f"-DZEO_LEAN_ARCHIVE={root / 'lean.tar'}", f"-DZEO_LEAN_DIRECTORY={host}", "-DZEO_JOBS=2",
                         "-P", root / "support/release/matrix.cmake"])
        log("install", [cmake, "-P", root / "support/release/install.cmake"], root / "workspace")
        log("executable", [root / "workspace" / f"offline-probe{suffix}"], root / "workspace")
        log("lean-version", [root / "proof-tool" / host / "bin" / f"lean{suffix}", "--version"], root / "workspace")
        write(offline / "install.stdout", "".join(
            f"-- {cmake};-S;source;-B;{stage};-DCMAKE_C_COMPILER:FILEPATH={compiler};-DCMAKE_MAKE_PROGRAM:FILEPATH={ninja}\n"
            f"-- The C compiler identification is {compiler_id}\n"
            f"-- Check for working C compiler: {compiler} - skipped\n"
            for stage in ("stage0", "stage1", "stage2")
        ).encode())
        for name, witness in expected_witnesses(root, suffix).items():
            wrappers = [cmake, "-E", "env"] * 2 if name == "indirect" else []
            audit(name, [*wrappers, witness, "-E", "true"])
            denied = name in gate.AUDIT_DENIALS
            if system == "Linux":
                write(offline / f"{name}.exec.txt", ("\n".join(
                    ([str(cmake)] * 2 if wrappers else []) + [("forbidden " if denied else "") + str(witness)]
                ) + "\n").encode())
            elif system == "Windows":
                events = ([f"audit exec 1 {cmake}", f"audit exec 2 {cmake}"] if wrappers else [])
                events.append(f"audit exec 3 {witness}")
                if denied:
                    events.append(f"audit forbidden exec {witness}")
                write(offline / f"{name}.stderr", "\n".join(events).encode())
            else:
                stderr = "operation not permitted" if wrappers else (
                    f"sandbox-exec: execvp() of '{witness}' failed: Operation not permitted" if denied else ""
                )
                write(offline / f"{name}.stderr", stderr.encode())
        observed = [cmake, compiler, ninja]
        write(offline / "replay.exec.txt", "".join(f"{tool}\n" for tool in observed).encode())
        write(offline / "replay.stderr", "".join(
            f"audit exec {pid} {tool}\n" for pid, tool in enumerate(observed, 1)
        ).encode() if suffix else b"")
        write(offline / "offline.sb", b"(deny process-exec)\n(deny network*)\n")
        self.offline_language_witnesses(offline, root, suffix, log)
        for name in gate.OFFLINE_COMMANDS:
            write(offline / f"{name}.exit", b"0\n")
        for name in gate.AUDIT_DENIALS:
            write(offline / f"{name}.exit", {"Windows": b"126", "Darwin": b"71", "Linux": b"0"}[system])

        write(offline / "publish-existing.exit", b"1\n")
        for name, output in (("lean-version", b"Lean version 4.24.0"), ("executable", b"offline package"),
                             ("test", b"arrival fills the last slot")):
            write(offline / f"{name}.stdout", output)
        for name, status in (("export", "exported"), ("suggest", "suggested"), ("proof", "verified")):
            document(offline / name / "report.json", {"state": status})
        if system == "Windows":
            arch = host.rsplit("-", 1)[1]
            tools = [f"C:/native/{name}.exe" for name in ("cl", "link", "lib", "cmake", "ninja")]
            tools.extend(f"C:/Windows Kits/10/bin/10.0.0.0/{arch}/{name}.exe" for name in ("rc", "mt"))
            modern = host == "windows-x64"
            policies = ("ordinary", "allow", "console", "forbid") if modern else ("ordinary", "allow", "forbid")
            for number in range(1, 4):
                for label in policies:
                    name = f"mixed-{label}-{number}"
                    work = root / "mixed-process-controls" / f"{label}-{number}"
                    mode = "smoke" if result["network"] == "pending-hosted-windows-controls" else "offline"
                    workload = label if label in {"ordinary", "console"} else "mixed"
                    command = [root / "control/windows-audit.exe", mode, work, work / "allow.txt", work / "probe.exe", workload]
                    write(offline / f"{name}.command.txt", "\n".join(map(str, command)).encode())
                    write(offline / f"{name}.exit", b"126" if label == "forbid" else b"37")
                    stderr = b"audit exec program\n"
                    if label == "forbid":
                        stderr += f"audit forbidden exec {root / 'mixed-process-controls' / (label + '-' + str(number)) / 'marker.exe'}\n".encode()
                    elif label != "ordinary":
                        stderr += (b"audit exec program/marker.exe\naudit stopping idle MSVC PDB server 1\n"
                                   b"audit reaped idle MSVC PDB server 1\n" if modern else
                                   b"audit detached idle MSVC PDB server 1\n")
                    write(offline / f"{name}.stderr", stderr)
        else:
            for label, code in ((gate.POSIX_COMMANDS, b"0"), (gate.POSIX_FAILURES, b"1")):
                for name in label:
                    write(offline / f"{name}.exit", code)
            tools = [f"/usr/bin/{name}" for name in ("cc", "gcc", "clang", "ar", "ld", "cmake", "ninja", "xcrun")]
            if system == "Darwin":
                tools.append("/Developer/usr/bin/clang")
        write(offline / "native-tools.sha256", "".join(f"{IDENTITY}  {tool}\n" for tool in tools).encode())

    def offline_language_witnesses(self, offline, root, suffix, log):
        work = root / "workspace"
        log("graph", [root / "active/bin" / f"zeo-dev{suffix}", "graph", "locked-probe/package.toml",
                      "--target", "probe", "--locked", "--package-cache", root / "active/share/zeo/packages"], work)
        probe = f"compiler-prerequisites@editable:{IDENTITY}"
        core = f"zeo-core@0.2.7:{IDENTITY}"
        std = f"zeo-std@0.2.11:{IDENTITY}"
        graph = [
            f"package\t{probe}\tcompiler-prerequisites", f"package\t{core}\tzeo-core", f"package\t{std}\tzeo-std",
            f"dependency\t{probe}\tcore\t{core}", f"dependency\t{probe}\tstd\t{std}",
            f"dependency\t{std}\tcore\t{core}", f"module\t{probe}\tdriver", f"module\t{std}\tconsole",
        ]
        write(offline / "graph.stdout", "\n".join(graph).encode())
        uri_path = (work / "format.zeo").as_posix()
        text_document = {"uri": "file://" + ("/" if suffix else "") + uri_path}
        log("lsp", [work / f"lsp-probe{suffix}", root / "active/bin" / f"zeo-lsp{suffix}",
                    json.dumps({"method": "textDocument/didOpen", "params": {
                        "textDocument": dict(text_document, text="fn overlay() -> i32 { return 0; }\n"),
                    }}),
                    json.dumps({"method": "textDocument/documentSymbol", "id": 2,
                                "params": {"textDocument": text_document}})], work)
        replies = [
            lsp_fixture()[0][1]["received"],
            {"jsonrpc": "2.0", "id": 2, "result": [{"name": "overlay", "kind": 12, "selectionRange": {
                "start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 10},
            }}]},
            {"jsonrpc": "2.0", "id": 3, "result": None},
        ]
        write(offline / "lsp.stdout", "\n".join(map(json.dumps, replies)).encode())

    def hosted_fixture(self, directory, worker, row):
        phases = (
            ("before-policy", "agent"), ("before-policy", "worker-child"),
            ("before-replay", "agent"), ("before-replay", "worker-child"),
            ("after-replay", "agent"), ("after-replay", "worker-child"),
            ("after-policy", "worker-child"),
        )
        rows = []
        for index, (phase, identity) in enumerate(phases):
            endpoints = [
                {"name": name, "port": 443, "address": address,
                 "status": "AccessDenied" if index in (3, 5) else "connected"}
                for name, address in zip(gate.ENDPOINTS, ("1.1.1.1", "127.0.0.1", "::1"))
            ]
            rows.append(json.dumps({"phase": phase, "identity": identity, "endpoints": endpoints}))
        digest = write(directory / "host-evidence/network-controls.jsonl", "\n".join(rows).encode())
        hosted = dict(worker, result="qualified", network=gate.WINDOWS_HOSTED,
                      worker_receipt_sha256=row["offline_result_sha256"], network_controls_sha256=digest)
        row["host_result_sha256"] = fields(directory / "host-evidence/result.txt", hosted)

    def rollback_fixture(self, directory, host):
        windows = host.startswith("windows-")
        suffix = ".exe" if windows else ""
        root = "C:/scratch/rollback" if windows else "/tmp/rollback"
        if windows:
            root = root.replace("/", "\\")
        binary = b"published binary"
        rust_sha = hashlib.sha256(binary).hexdigest()
        rust_bins = {f"bin/{name}{suffix}": binary for name in ("zeo", "zeo-lsp")}
        archive = directory / pinned_rust_name(host)
        if windows:
            with zipfile.ZipFile(archive, "w") as bundle:
                for name, data in rust_bins.items():
                    bundle.writestr(name, data)
        else:
            pack(archive, rust_bins)
        self.rust_pins[host] = sha(archive)
        stages = []
        for step in STAGES:
            location = directory / "rollback" / step
            rust = step == "rust"
            cli_name = "zeo" if rust else "zeo-dev"
            identity = rust_sha if rust else IDENTITY
            hashes = {f"bin/{name}{suffix}": identity for name in (cli_name, "zeo-lsp")}
            if rust:
                hashes["bin"] = "directory"
            else:
                hashes["share/zeo/receipt.txt"] = sha(directory / "offline/receipt.txt")
            compiler = f"{root}/active/bin/{cli_name}{suffix}"
            lsp = f"{root}/active/bin/zeo-lsp{suffix}"
            image = f"{root}/evidence/{step}/example{suffix}"
            if windows:
                compiler, lsp, image = (p.replace("/", "\\") for p in (compiler, lsp, image))
            transcript, lsp_stdout = lsp_fixture()
            commands = {}
            for label, argv, stdout in (
                ("version", [compiler, "--version" if rust else "--help"],
                 b"zeo 0.3.5" if rust else b"usage: zeo-dev source"),
                ("check", [compiler, "check", "app.zeo"], b""),
                ("build", [compiler, "build", "app.zeo", "-o", image], b""),
                ("lsp", [lsp], lsp_stdout), ("image", [image], b""),
            ):
                commands[label] = {
                    "json": document(location / f"{label}.json", {"argv": argv, "exit": 42 if label == "image" else 0}),
                    "stderr": write(location / f"{label}.stderr", b""),
                    "stdout": write(location / f"{label}.stdout", stdout),
                }
            stages.append({
                "step": step, "cli_sha256": identity, "lsp_sha256": identity,
                "lsp_version": VERSION, "inventory_sha256": document(location / "inventory.json", hashes),
                "commands_sha256": commands, "source_sha256": write(location / "app.zeo", SOURCE),
                "image_sha256": write(location / f"example{suffix}", executable_fixture(host)),
                "transcript_sha256": document(location / "lsp.transcript.json", transcript),
            })
        return stages

    def index(self):
        return document(self.root / "index.json", {"format": 1, "revision": REVISION, "hosts": self.hosts})

    def parity_fixture(self, index):
        parity = self.root / "parity"
        checks = {}
        identities = gate.parity_candidate_hosts(self.root, self.hosts, REVISION)
        for check, names in gate.PARITY_CASES.items():
            coverage = {}
            for host in HOSTS:
                coverage[host] = {}
                for name in names:
                    exit_code = int(check == "negative")
                    pair = coverage[host][name] = {"expected_exit": exit_code, "input_sha256": IDENTITY}
                    for lane in ("candidate", "rust"):
                        command = parity / check / host / name / f"{lane}.json"
                        pair[f"{lane}_record_sha256"] = document(command, {
                            "argv": ["compiler", name], "exit": exit_code, "elapsed_seconds": 1, "image_sha256": IDENTITY,
                            "compiler_sha256": identities[host][f"{lane}_sha256"],
                            "input_sha256": IDENTITY, "stdout": "witness", "stderr": "",
                        })
            checks[check] = {"passed": True, "sha256": document(parity / f"{check}.json", {
                "format": 1, "revision": REVISION, "category": check, "hosts": coverage,
            })}
        return document(parity / "review.json", {
            "format": 2, "revision": REVISION, "index_sha256": index, "verdict": "accepted",
            "unresolved_differences": [], "checks": checks, "hosts": identities,
        })

    def report(self, parity=None):
        return gate.check(self.root, REVISION, self.index(), parity)

    def assert_hold(self, host, check):
        result = self.report()
        self.assertEqual(result["status"], "hold")
        self.assertFalse(result["hosts"][host][check]["passed"])

    def change_json(self, host, relative, index_key, mutate):
        path = self.root / host / relative
        review = gate.read_json(path)
        mutate(review)
        self.hosts[host][index_key] = document(path, review)

    def test_complete(self):
        self.assertEqual(self.report(self.parity_fixture(self.index()))["status"], "evidence-complete")

    def test_missing_independent_parity(self):
        self.assertFalse(self.report()["parity"]["passed"])

    def test_parity_bound_to_index_and_compiler(self):
        parity = self.parity_fixture(self.index())
        host = "linux-x64"
        receipt = self.root / host / "offline/receipt.txt"
        self.hosts[host]["installer_receipt_sha256"] = fields(
            receipt, dict(gate.read_fields(receipt), stage2_sha256="d" * 64),
        )
        review_file = self.root / "parity/review.json"
        document(review_file, dict(gate.read_json(review_file), index_sha256=self.index()))
        self.assertFalse(self.report(parity)["parity"]["passed"])
        self.assertFalse(self.report(sha(review_file))["parity"]["passed"])

    def test_empty_and_unresolved_parity(self):
        self.parity_fixture(self.index())
        review_file = self.root / "parity/review.json"
        review = gate.read_json(review_file)
        review["checks"]["positive"]["sha256"] = write(self.root / "parity/positive.json", b"{}")
        self.assertFalse(self.report(document(review_file, review))["parity"]["passed"])
        review["unresolved_differences"] = ["diagnostic mismatch"]
        self.assertFalse(self.report(document(review_file, review))["parity"]["passed"])

    def parity_command_failure(self, category, name, historical=False):
        host = "linux-x64"
        if historical:
            self.hosts[host]["parity_rust_revision"] = gate.HISTORICAL_SEED
        self.parity_fixture(self.index())
        parity = self.root / "parity"
        review_file = parity / "review.json"
        review = gate.read_json(review_file)
        path = parity / f"{category}.json"
        data = gate.read_json(path)
        pair = data["hosts"][host][name]
        if not historical:
            pair["expected_exit"] = 1
        for lane in (("rust",) if historical else ("candidate", "rust")):
            record = parity / category / host / name / f"{lane}.json"
            stderr = "compilation failed"
            if historical:
                stderr = json.dumps({"diagnostics": [{"code": "E0001", "severity": "error",
                                                     "message": "generic specialization limit exceeded (256)",
                                                     "primary": {"path": "compiler/example.zeo",
                                                                 "byte_start": 1, "byte_end": 5}}]})
            pair[f"{lane}_record_sha256"] = document(record, dict(
                gate.read_json(record), exit=1, stdout="", stderr=stderr, image_sha256=None,
            ))
        review["checks"][category]["sha256"] = document(path, data)
        return self.report(document(review_file, review))["parity"]

    def test_matching_build_failures_cannot_satisfy_parity(self):
        for category, name in (("positive", "compile"), ("self-build-performance", "clean")):
            with self.subTest(category=category):
                result = self.parity_command_failure(category, name)
                self.assertFalse(result["passed"])
                self.assertIn("required exit", result["reason"])

    def test_historical_seed_limit_records_a_hold(self):
        result = self.parity_command_failure("self-build-performance", "warm", historical=True)
        self.assertFalse(result["passed"])
        self.assertIn("historical Rust seed hit its known specialization limit", result["reason"])

    def test_missing_host(self):
        del self.hosts["linux-x64"]
        self.assert_hold("linux-x64", "offline")

    def test_missing_or_corrupt_receipts_and_archive(self):
        for name, data in (("offline/stage3-c.sha256", b"bad"), ("offline/receipt.txt", b"bad"),
                           ("source.tar", b"bad")):
            path = self.root / "linux-arm64" / name
            original = path.read_bytes()
            write(path, data)
            self.assert_hold("linux-arm64", "offline")
            write(path, original)

    def test_platform_controls_and_lean_pin(self):
        for host, name, code in (
            ("linux-x64", "lean-version", b"1"), ("linux-x64", "executable", b"1"),
            ("linux-x64", "missing-host-asset", b"0"), ("linux-x64", "test-image", b"1"),
            ("linux-x64", "compile-failure", b"0"), ("windows-arm64", "nested-image", b"0"),
            ("windows-arm64", "mixed-forbid-1", b"0"), ("windows-arm64", "run-image", b"126"),
            ("windows-x64", "mixed-console-2", b"126"),
        ):
            with self.subTest(host=host, name=name):
                path = self.root / host / "offline" / f"{name}.exit"
                original = path.read_bytes()
                write(path, code)
                row = self.hosts[host]
                with self.assertRaisesRegex(ValueError, name):
                    gate.check_offline(self.root / host, row, host, REVISION, row["archive_sha256"])
                write(path, original)
        host = "linux-x64"
        path = self.root / host / "offline/result.txt"
        self.hosts[host]["offline_result_sha256"] = fields(
            path, dict(gate.read_fields(path), lean_sha256=LEANS["linux-arm64"]["sha256"]),
        )
        self.assert_hold(host, "offline")

    def test_frozen_snapshot_pin_even_with_refreshed_archive_digest(self):
        host = "linux-x64"
        path = self.root / host / "source.tar"
        with tarfile.open(path) as bundle:
            files = {entry.name: bundle.extractfile(entry).read() for entry in bundle if entry.isfile()}
        files["snapshot.tar"] = b"unexpected snapshot"
        forged = hashlib.sha256(files["snapshot.tar"]).hexdigest()
        metadata = gate.parse_json(files["distribution.json"])
        metadata["stage0_sha256"] = metadata["payload"]["snapshot.tar"] = forged
        files["distribution.json"] = json.dumps(metadata).encode()
        pack(path, files)
        receipt = gate.read_fields(self.root / host / "offline/receipt.txt")
        receipt["stage0_archive_sha256"] = forged
        with self.assertRaisesRegex(ValueError, "frozen Stage 0 archive"):
            gate.check_archive(path.parent, sha(path), receipt, LEANS[host]["sha256"])

    def test_native_tools_and_windows_endpoint_roles(self):
        host = "linux-x64"
        self.hosts[host]["native_tools_sha256"] = write(self.root / host / "offline/native-tools.sha256", b"")
        self.assert_hold(host, "offline")
        host = "windows-arm64"
        directory = self.root / host / "host-evidence"
        controls = directory / "network-controls.jsonl"
        rows = [gate.parse_json(line) for line in controls.read_bytes().splitlines()]
        for row in rows:
            for endpoint in row["endpoints"]:
                endpoint["address"] = "127.0.0.1"
        digest = write(controls, "\n".join(map(json.dumps, rows)).encode())
        result = directory / "result.txt"
        self.hosts[host]["host_result_sha256"] = fields(
            result, dict(gate.read_fields(result), network_controls_sha256=digest),
        )
        self.assert_hold(host, "offline")

    def test_compiler_bindings_reject_tool_and_family_substitution(self):
        host = "linux-x64"
        root = self.root / host
        row = self.hosts[host]
        log = root / "offline/install.stdout"
        baseline = log.read_bytes()
        setting = b"-DCMAKE_C_COMPILER:FILEPATH=/usr/bin/gcc"
        write(log, baseline.replace(setting, b"-DCMAKE_C_COMPILER:FILEPATH=/usr/bin/cc", 1))
        gate.check_offline(root, row, host, REVISION, row["archive_sha256"])
        for impostor in (b"/usr/bin/ninja", b"/usr/bin/clang", b"/usr/bin/gcc-11", b"/elsewhere/gcc"):
            with self.subTest(impostor=impostor):
                write(log, baseline.replace(setting, b"-DCMAKE_C_COMPILER:FILEPATH=" + impostor))
                with self.assertRaisesRegex(ValueError, "configured C compiler does not match"):
                    gate.check_offline(root, row, host, REVISION, row["archive_sha256"])
        write(log, baseline.replace(b"-- The C compiler identification is GNU 11.4.0\n",
                                    b"-- The C compiler identification is GNU 12.0.0\n", 1))
        with self.assertRaisesRegex(ValueError, "resolved native toolchain must agree"):
            gate.check_offline(root, row, host, REVISION, row["archive_sha256"])

    def test_fixed_cc_requires_the_detected_compiler_family(self):
        host = "linux-x64"
        root = self.root / host
        row = self.hosts[host]
        report = root / "fixed-point.json"
        fixed = gate.read_json(report)
        for name in ("cc", "gcc", "/usr/bin/gcc", "/usr/bin/cc", "clang", "/usr/bin/clang", "ninja", "/elsewhere/gcc"):
            with self.subTest(cc=name):
                fixed["host_environment"]["native"]["CC"] = name
                row["fixed_point_sha256"] = document(report, fixed)
                if name in {"cc", "gcc", "/usr/bin/gcc", "/usr/bin/cc"}:
                    gate.check_fixed(root, row, host, REVISION, row["archive_sha256"])
                else:
                    with self.assertRaisesRegex(ValueError, "fixed-point CC differs"):
                        gate.check_fixed(root, row, host, REVISION, row["archive_sha256"])

    def test_only_bare_cc_can_select_a_family_without_an_inventoried_alias(self):
        host = "linux-x64"
        root = self.root / host
        row = self.hosts[host]
        tools = root / "offline/native-tools.sha256"
        entries = [line for line in tools.read_bytes().splitlines() if not line.endswith(b"  /usr/bin/cc")]
        row["native_tools_sha256"] = write(tools, b"\n".join(entries) + b"\n")
        report = root / "fixed-point.json"
        fixed = gate.read_json(report)
        fixed["host_environment"]["native"]["CC"] = "cc"
        row["fixed_point_sha256"] = document(report, fixed)
        gate.check_fixed(root, row, host, REVISION, row["archive_sha256"])
        fixed["host_environment"]["native"]["CC"] = "/usr/bin/cc"
        row["fixed_point_sha256"] = document(report, fixed)
        with self.assertRaisesRegex(ValueError, "fixed-point CC differs"):
            gate.check_fixed(root, row, host, REVISION, row["archive_sha256"])

    def test_replay_rejects_uninventoried_compiler_executions(self):
        host = "linux-x64"
        root = self.root / host
        row = self.hosts[host]
        trace = root / "offline/replay.exec.txt"
        original = trace.read_bytes()
        for executable in (b"/usr/bin/gcc-11", b"/scratch/replay/native-bin/cc"):
            with self.subTest(executable=executable):
                write(trace, original + executable + b"\n")
                with self.assertRaisesRegex(ValueError, "outside recorded tools"):
                    gate.check_offline(root, row, host, REVISION, row["archive_sha256"])

    def test_replay_requires_compiler_and_ninja_witnesses(self):
        for host, name in (("linux-x64", "replay.exec.txt"), ("windows-arm64", "replay.stderr")):
            root = self.root / host
            row = self.hosts[host]
            witness = root / "offline" / name
            cmake, compiler, ninja = witness.read_bytes().splitlines(keepends=True)
            for truncated, missing in (
                (cmake, "C compiler"), (cmake + ninja, "C compiler"), (cmake + compiler, "Ninja"),
            ):
                with self.subTest(host=host, missing=missing):
                    write(witness, truncated)
                    with self.assertRaisesRegex(ValueError, f"replay did not execute .*{missing}"):
                        gate.check_offline(root, row, host, REVISION, row["archive_sha256"])

    def test_linux_trace_requires_exec_events(self):
        host = "linux-x64"
        root = self.root / host
        row = self.hosts[host]
        receipt = root / "offline/replay.command.txt"
        original = receipt.read_text(encoding="utf-8")
        positive = ",".join(sorted(LINUX_AUDIT_EVENTS))
        for selection in (",".join(sorted(LINUX_AUDIT_EVENTS - {"execve"})),
                          ",".join(sorted(LINUX_AUDIT_EVENTS - {"execveat"})), "!read," + positive):
            with self.subTest(selection=selection):
                changed = original.replace("trace=" + positive, "trace=" + selection)
                write(receipt, changed.encode())
                with self.assertRaisesRegex(ValueError, "Linux audit trace must positively select"):
                    gate.check_offline(root, row, host, REVISION, row["archive_sha256"])

    def test_audit_witnesses_cannot_be_swapped(self):
        for host, dest, source in (
            ("linux-x64", "indirect.exec.txt", "direct.exec.txt"),
            ("linux-x64", "run-image.exec.txt", "test-image.exec.txt"),
            ("windows-arm64", "nested-image.stderr", "direct.stderr"),
            ("windows-arm64", "replay.stderr", "run-image.stderr"),
        ):
            with self.subTest(host=host, dest=dest):
                directory = self.root / host
                offline = directory / "offline"
                receipt = offline / dest
                initial = receipt.read_bytes()
                write(receipt, (offline / source).read_bytes())
                with self.assertRaises(ValueError):
                    row = self.hosts[host]
                    gate.check_offline(directory, row, host, REVISION, row["archive_sha256"])
                write(receipt, initial)

    def test_missing_logged_commands_and_language_witnesses(self):
        host = "linux-x64"
        directory = self.root / host
        for name, payload in (("replay.command.txt", b""), ("graph.stdout", b""),
                              ("lsp.stdout", b'{"name":"overlay"}'),
                              ("install.stdout", b"-- /other/cmake;-B;stage0;-DCMAKE_C_COMPILER:FILEPATH=/other/gcc")):
            with self.subTest(name=name):
                path = directory / "offline" / name
                initial = path.read_bytes()
                write(path, payload)
                self.assert_hold(host, "offline")
                write(path, initial)

    def test_rejects_other_windows_host_tool_inventory(self):
        host = "windows-arm64"
        copied = (self.root / "windows-x64/offline/native-tools.sha256").read_bytes()
        self.hosts[host]["native_tools_sha256"] = write(self.root / host / "offline/native-tools.sha256", copied)
        self.assert_hold(host, "offline")
        self.assert_hold(host, "fixed_point")

    def test_fixed_point_semantic_corruptions(self):
        cases = (
            lambda d: d["declared"].update(revision="1" * 40),
            lambda d: d["host_environment"].pop("native"),
            lambda d: d["fixtures"]["valid"].update(fake={"bytes": 0, "sha256": "a" * 64}),
            lambda d: d["stages"]["stage1"].update(error="failed command"),
            lambda d: d["stages"]["stage1"].update(observation_names=["fake"] * len(gate.OBSERVATIONS)),
            lambda d: d["stages"]["stage1"].update(files={"fake.c": {"bytes": 42, "sha256": IDENTITY}}),
            lambda d: d["stages"]["stage1"]["c_inventory_sha256"].update(fake=IDENTITY),
            lambda d: d["stages"]["stage1"].update(metadata_sha256=IDENTITY),
            lambda d: d["packages"].update(fake={"bytes": 42, "sha256": IDENTITY}),
            lambda d: d["raw_corpus"]["mismatches"].update({"valid-check": ["stderr"]}),
            lambda d: d["corruption_controls"]["c-unit"].update(mismatches=[]),
            lambda d: d["proof_controls"]["verify-laws"]["manifest-producer"].update(error="generic failure"),
        )
        host = "linux-x64"
        root = self.root / host
        path = root / "fixed-point.json"
        original = path.read_bytes()
        row = self.hosts[host]
        for mutate in cases:
            self.change_json(host, "fixed-point.json", "fixed_point_sha256", mutate)
            with self.assertRaises(ValueError):
                gate.check_fixed(root, row, host, REVISION, row["archive_sha256"])
            row["fixed_point_sha256"] = write(path, original)

    def test_failed_rollback_and_fabricated_command_evidence(self):
        host = "macos-arm64"
        root = self.root / host
        path = root / "rollback/result.json"
        original = path.read_bytes()
        self.change_json(host, "rollback/result.json", "rollback_sha256", lambda d: d.update(passed=False))
        self.assert_hold(host, "rollback")
        for label, extension, data in (
            ("check", "json", b'{"argv":["unrelated"],"exit":0}'),
            ("version", "stdout", b"wrong version"),
            ("lsp", "stdout", b""),
            ("image", "json", b'{"argv":["unrelated"],"exit":0}'),
        ):
            evidence = root / "rollback/rust" / f"{label}.{extension}"
            old = evidence.read_bytes()
            result = gate.parse_json(original)
            result["stages"][1]["commands_sha256"][label][extension] = write(evidence, data)
            self.hosts[host]["rollback_sha256"] = document(path, result)
            self.assert_hold(host, "rollback")
            write(evidence, old)

    def test_rollback_retained_source_and_image_are_required(self):
        host = "macos-arm64"
        path = self.root / host / "rollback/candidate"
        for name in ("app.zeo", "example"):
            source = path / name
            old = source.read_bytes()
            write(source, b"tampered")
            self.assert_hold(host, "rollback")
            write(source, old)


class NativeImageTest(unittest.TestCase):
    def test_requires_elf_entry_and_aligned_arm64_instructions(self):
        with tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR")) as temporary:
            path = Path(temporary) / "image"
            for host, offset, entry in (
                ("linux-x64", 24, 0), ("linux-arm64", 24, 257),
                ("windows-arm64", 104, 4097), ("macos-arm64", 112, 257),
            ):
                with self.subTest(host=host):
                    raw = bytearray(executable_fixture(host))
                    struct.pack_into("<I", raw, offset, entry)
                    write(path, raw)
                    with self.assertRaisesRegex(ValueError, "complete native executable"):
                        check_native_image(path, host)

    def test_rejects_magic_only_wrong_architecture_and_truncated_executables(self):
        with tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR")) as temporary:
            path = Path(temporary) / "image"
            pairs = (
                ("linux-x64", "linux-arm64"), ("windows-x64", "windows-arm64"),
                ("macos-arm64", "macos-arm64"),
            )
            for host, other in pairs:
                with self.subTest(host=host):
                    raw = bytearray(executable_fixture(other))
                    if host == "macos-arm64":
                        struct.pack_into("<I", raw, 4, 0x1000007)
                    for invalid in (raw, executable_fixture(host)[:4], executable_fixture(host)[:250]):
                        write(path, invalid)
                        with self.assertRaisesRegex(ValueError, "complete native executable"):
                            check_native_image(path, host)


class InteractiveLspTest(unittest.TestCase):
    def test_response_encoding_and_transcript_types(self):
        events, output = lsp_fixture()
        body = json.dumps(events[1]["received"]).encode("utf-16")
        frame = b"Content-Length: %d\r\n\r\n" % len(body) + body
        with self.assertRaises(UnicodeDecodeError):
            gate.read_lsp_frame(io.BytesIO(frame))
        with tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR")) as temporary:
            directory = Path(temporary)
            write(directory / "lsp.stdout", output)
            transcript = directory / "lsp.transcript.json"
            for invalid in (True, 1.0):
                events[1]["received"]["id"] = invalid
                write(transcript, json.dumps(events).encode())
                with self.assertRaisesRegex(ValueError, "unexpected retained"):
                    gate.check_transcript(directory, sha(transcript), VERSION)

    def test_preserves_original_frames_and_requires_shutdown_and_exit_in_order(self):
        server = r"""
import json
from pathlib import Path
import sys

def recv():
    length = int(sys.stdin.buffer.readline().split(b":")[1])
    assert sys.stdin.buffer.readline() == b"\r\n"
    return json.loads(sys.stdin.buffer.read(length))

def send(request_id, result):
    payload = json.dumps(dict(jsonrpc="2.0", id=request_id, result=result), separators=(",", ":")).encode()
    frame = b"content-length: %d\r\nContent-Type: test/fixture\r\n\r\n" % len(payload) + payload
    with Path("actual.bin").open("ab") as capture:
        capture.write(frame)
    sys.stdout.buffer.write(frame)
    sys.stdout.buffer.flush()

assert recv()["method"] == "initialize"
send(1, dict(serverInfo=dict(name="zeo-lsp", version="0.3.5"), capabilities={}))
mode = sys.argv[1]
if mode == "unsolicited":
    send(2, None)
else:
    assert recv()["method"] == "initialized"
    shutdown = recv()
    assert shutdown["method"] == "shutdown"
    send(shutdown["id"], None)
    assert recv()["method"] == "exit"
    if mode == "needs-eof":
        sys.stdin.buffer.read()
"""
        with tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR")) as temporary:
            for mode, error in (("normal", None), ("unsolicited", "unexpected LSP reply"),
                                ("needs-eof", "stdin still open")):
                with self.subTest(mode=mode):
                    directory = Path(temporary) / mode
                    directory.mkdir()
                    argv = [sys.executable, "-c", server, mode]
                    if error is None:
                        rehearsal.probe_lsp(directory, argv, VERSION, timeout=2)
                        self.assertEqual((directory / "lsp.stdout").read_bytes(), (directory / "actual.bin").read_bytes())
                        transcript = directory / "lsp.transcript.json"
                        gate.check_transcript(directory, sha(transcript), VERSION)
                        events = gate.parse_json(transcript.read_bytes())
                        events[-1]["stdin_open"] = False
                        with self.assertRaises(ValueError):
                            gate.check_transcript(directory, document(transcript, events), VERSION)
                    else:
                        with self.assertRaisesRegex(ValueError, error):
                            rehearsal.probe_lsp(directory, argv, VERSION, timeout=1)

    def test_rejects_server_that_waits_for_eof(self):
        with tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR")) as temporary:
            directory = Path(temporary)
            _, output = lsp_fixture()
            server = f"import sys; sys.stdin.buffer.read(); sys.stdout.buffer.write({output!r})"
            result = subprocess.run([sys.executable, "-c", server], input=b"", capture_output=True, timeout=5)
            self.assertEqual(result.stdout, output)
            with self.assertRaisesRegex(ValueError, "stdin still open"):
                rehearsal.probe_lsp(directory, [sys.executable, "-c", server], VERSION, timeout=0.5)
            trace = gate.parse_json((directory / "lsp.transcript.json").read_bytes())
            self.assertEqual(trace, [{"sent": LSP_INITIALIZE}])


if __name__ == "__main__":
    unittest.main()
