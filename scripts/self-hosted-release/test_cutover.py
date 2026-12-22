import hashlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from cutover_evidence import HOSTS, LSP_REQUESTS, RUST_TAG, SOURCE, STAGES, pinned_rust_name, sha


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
        {"jsonrpc": "2.0", "id": 2, "result": None},
    ))
    output = io.BytesIO()
    transcript = []
    for request in LSP_REQUESTS:
        transcript.append({"sent": request})
        if "id" in request:
            reply = next(replies)
            rehearsal.send_lsp_message(output, reply)
            transcript.append({"received": reply})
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
        self.offline_fixture(offline, host, system)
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
        native = {"WindowsSDKVersion": "10.0", "VCToolsVersion": "14.52"} if system == "Windows" else (
            {"SDKROOT": "/SDK"} if system == "Darwin" else {}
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
            "fixtures": {name: {"sample.zeo": {"bytes": 42, "sha256": IDENTITY}} for name in gate.FIXTURES},
            "packages": packages,
        })
        rollback = self.rollback_fixture(directory, host)
        row["rollback_sha256"] = document(directory / "rollback/result.json", {
            "format": 2, "passed": True, "revision": REVISION, "host": host,
            "source_archive_sha256": archive_digest, "installer_receipt_sha256": installer_digest,
            "rust_tag": RUST_TAG, "rust_archive_sha256": self.rust_pins[host], "stages": rollback,
        })
        return row

    def offline_fixture(self, offline, host, system):
        for name in gate.OFFLINE_COMMANDS:
            write(offline / f"{name}.exit", b"0\n")
        for name in gate.AUDIT_DENIALS:
            write(offline / f"{name}.exit", {"Windows": b"126", "Darwin": b"71", "Linux": b"0"}[system])
            write(offline / f"{name}.exec.txt", b"forbidden /controlled/program\n")
            write(offline / f"{name}.stderr", b"audit forbidden exec\nOperation not permitted\n")
        write(offline / "publish-existing.exit", b"1\n")
        for name, output in (("lean-version", b"Lean version 4.24.0"), ("executable", b"offline package"),
                             ("lsp", b'{"name":"overlay"}'), ("test", b"arrival fills the last slot")):
            write(offline / f"{name}.stdout", output)
        for name, status in (("export", "exported"), ("suggest", "suggested"), ("proof", "verified")):
            document(offline / name / "report.json", {"state": status})
        for name in ("replay", "run-image", "test-image"):
            write(offline / f"{name}.exec.txt", b"/controlled/program\n")
            write(offline / f"{name}.stderr", b"audit exec program\n")
        if system == "Windows":
            tools = [f"C:/native/{name}.exe" for name in ("cl", "link", "lib", "cmake", "ninja", "rc", "mt")]
            modern = host == "windows-x64"
            policies = ("ordinary", "allow", "console", "forbid") if modern else ("ordinary", "allow", "forbid")
            for number in range(1, 4):
                for label in policies:
                    name = f"mixed-{label}-{number}"
                    write(offline / f"{name}.exit", b"126" if label == "forbid" else b"37")
                    stderr = b"audit exec program\n"
                    if label == "forbid":
                        stderr += b"audit forbidden exec program/marker.exe\n"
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
        write(offline / "native-tools.sha256", "".join(f"{IDENTITY}  {tool}\n" for tool in tools).encode())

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
            header = b"MZ" if windows else b"\xcf\xfa\xed\xfe" if host.startswith("macos-") else b"\x7fELF"
            stages.append({
                "step": step, "cli_sha256": identity, "lsp_sha256": identity,
                "lsp_version": VERSION, "inventory_sha256": document(location / "inventory.json", hashes),
                "commands_sha256": commands, "source_sha256": write(location / "app.zeo", SOURCE),
                "image_sha256": write(location / f"example{suffix}", header + b"fixture"),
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
                            "argv": ["compiler", name], "exit": exit_code, "elapsed_seconds": 1,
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

    def test_fixed_point_semantic_corruptions(self):
        cases = (
            lambda d: d["declared"].update(revision="1" * 40),
            lambda d: d["host_environment"].pop("native"),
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


class InteractiveLspTest(unittest.TestCase):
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
            self.assertEqual(trace, [{"sent": LSP_REQUESTS[0]}])


if __name__ == "__main__":
    unittest.main()
