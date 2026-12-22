import hashlib
import importlib.util
import io
import json
import os
import tarfile
import tempfile
import unittest
from pathlib import Path

from cutover_evidence import HOSTS, PARITY_CHECKS, RUST_ARCHIVES, RUST_TAG, STAGES, sha

SPEC = importlib.util.spec_from_file_location("check_cutover", Path(__file__).with_name("check-cutover.py"))
gate = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(gate)
REVISION = "a" * 40
IDENTITY = "b" * 64


def write(path, raw):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(raw)
    return sha(path)


def document(path, value):
    return write(path, json.dumps(value).encode())


def fields(path, value):
    return write(path, "".join(f"{key}={item}\n" for key, item in value.items()).encode())


def controls(names):
    return {name: {"rejected": True} for name in names}


class CutoverTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=os.environ.get("ZEO_TEST_TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.hosts = {host: self.host_fixture(host) for host in HOSTS}
        checks = {
            check: {"passed": True, "sha256": write(self.root / f"parity/{check}.txt", check.encode())}
            for check in PARITY_CHECKS
        }
        self.parity_digest = document(self.root / "parity/review.json", {
            "format": 1, "revision": REVISION, "verdict": "accepted",
            "unresolved_differences": [], "checks": checks,
        })

    def host_fixture(self, host):
        directory = self.root / host
        offline = directory / "offline"
        system, machines, network = HOSTS[host]
        inv = b"emission inventory\n"
        lock = b"compiler lock\n"
        archive = directory / "source.tar"
        directory.mkdir()
        metadata = json.dumps({
            "format": 1, "revision": REVISION, "host": host,
            "lock_sha256": hashlib.sha256(lock).hexdigest(), "stage0_sha256": IDENTITY,
        }).encode()
        with tarfile.open(archive, "w") as stream:
            for name, content in (("compiler/package.lock", lock), ("distribution.json", metadata)):
                entry = tarfile.TarInfo(name)
                entry.size = len(content)
                stream.addfile(entry, io.BytesIO(content))
        archive_digest = sha(archive)
        result = {"revision": REVISION, "host": host, "archive_sha256": archive_digest}
        installer = {
            "host": host, "revision": REVISION, "source_archive_sha256": archive_digest,
            "compiler_lock_sha256": hashlib.sha256(lock).hexdigest(),
            "fixed_point_sha256": hashlib.sha256(inv).hexdigest(),
            **{key: IDENTITY for key in ("stage0_archive_sha256", "stage0_sha256", "stage1_sha256", "stage2_sha256")},
        }
        installer_digest = fields(offline / "receipt.txt", installer)
        result.update(result="qualified", network=network, lean_sha256=IDENTITY,
                      interpreter_controls="direct,indirect,bundled")
        if host == "windows-arm64":
            result.update(result="audited", network="pending-hosted-windows-controls")
        row = {
            "archive_sha256": archive_digest, "installer_receipt_sha256": installer_digest,
            "offline_result_sha256": fields(offline / "result.txt", result),
        }
        if host == "windows-arm64":
            self.hosted_fixture(directory, result, row)
        for name in gate.OFFLINE_COMMANDS:
            write(offline / f"{name}.exit", b"0\n")
        for name in ("direct", "indirect"):
            write(offline / f"{name}.exit", {"Windows": b"126", "Darwin": b"71", "Linux": b"0"}[system])
        write(offline / "publish-existing.exit", b"1\n")
        for stage in ("stage2", "stage3"):
            write(offline / f"{stage}-c.sha256", inv)
        write(offline / "rollback.sha256", f"{IDENTITY} name\n".encode() * 4)
        generation = {
            "producer_sha256": IDENTITY, "inventory_sha256": installer["fixed_point_sha256"],
            "files": {"c": IDENTITY}, "metadata_sha256": IDENTITY, "c_inventory_sha256": {"build": IDENTITY},
            "observations": 52, "observation_names": list(map(str, range(52))), "corpus_failures": [],
        }
        row["fixed_point_sha256"] = document(directory / "fixed-point.json", {
            "format": 1, "matrix": 1, "required_observations": 52, "passed": True,
            "declared": {key: result[key] for key in ("host", "revision", "archive_sha256")},
            "host_environment": {"system": system, "machine": sorted(machines)[0]},
            "receipt": installer, "stages": {"stage1": generation, "stage2": generation},
            "proof_errors": {}, "emission_mismatches": [],
            "corpus": {"mismatches": {}, "c_layout_differences": [], "artifact_kinds_match": True},
            "corruption_controls": controls({"c-unit", "header", "metadata"}),
            "proof_controls": {name: controls(gate.PROOF_CONTROLS) for name in ("verify-laws", "verify-contracts")},
        })
        stages = []
        suffix = ".exe" if system == "Windows" else ""
        for step in STAGES:
            location = directory / "rollback" / step
            cli_name = "zeo" if step == "rust" else "zeo-dev"
            hashes = {f"bin/{name}{suffix}": IDENTITY for name in (cli_name, "zeo-lsp")}
            if step != "rust":
                hashes["share/zeo/receipt.txt"] = installer_digest
            commands = {}
            for label in ("version", "check", "build", "lsp", "image"):
                commands[label] = {
                    "json": document(location / f"{label}.json", {"exit": 42 if label == "image" else 0}),
                    **{ext: write(location / f"{label}.{ext}", b"") for ext in ("stdout", "stderr")},
                }
            stages.append({
                "step": step, "cli_sha256": IDENTITY, "lsp_sha256": IDENTITY,
                "lsp_version": RUST_TAG[1:], "inventory_sha256": document(location / "inventory.json", hashes),
                "commands_sha256": commands,
            })
        row["rollback_sha256"] = document(directory / "rollback/result.json", {
            "format": 1, "passed": True, "revision": REVISION, "host": host,
            "source_archive_sha256": archive_digest, "installer_receipt_sha256": installer_digest,
            "rust_tag": RUST_TAG, "rust_archive_sha256": RUST_ARCHIVES[host], "stages": stages,
        })
        return row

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
                for name, address in zip(gate.ENDPOINTS, ("192.0.2.1", "127.0.0.1", "::1"))
            ]
            rows.append(json.dumps({"phase": phase, "identity": identity, "endpoints": endpoints}))
        digest = write(directory / "host-evidence/network-controls.jsonl", "\n".join(rows).encode())
        hosted = dict(worker, result="qualified", network=gate.WINDOWS_HOSTED,
                      worker_receipt_sha256=row["offline_result_sha256"], network_controls_sha256=digest)
        row["host_result_sha256"] = fields(directory / "host-evidence/result.txt", hosted)

    def report(self, parity=True):
        index_digest = document(self.root / "index.json", {
            "format": 1, "revision": REVISION, "hosts": self.hosts,
        })
        return gate.check(self.root, REVISION, index_digest, self.parity_digest if parity else None)

    def assert_hold(self, host, check):
        result = self.report()
        self.assertEqual(result["status"], "hold")
        self.assertFalse(result["hosts"][host][check]["passed"])

    def test_complete(self):
        self.assertEqual(self.report()["status"], "evidence-complete")

    def test_missing_independent_parity(self):
        result = self.report(parity=False)
        self.assertEqual(result["status"], "hold")
        self.assertFalse(result["parity"]["passed"])

    def test_unresolved_parity_difference(self):
        path = self.root / "parity/review.json"
        review = gate.read_json(path)
        review["unresolved_differences"] = ["checker diagnostic span mismatch"]
        self.parity_digest = document(path, review)
        self.assertFalse(self.report()["parity"]["passed"])

    def test_missing_host(self):
        del self.hosts["linux-x64"]
        self.assert_hold("linux-x64", "offline")

    def test_mixed_revision_even_with_current_digests(self):
        path = self.root / "linux-x64/fixed-point.json"
        review = gate.read_json(path)
        review["declared"]["revision"] = "1" * 40
        self.hosts["linux-x64"]["fixed_point_sha256"] = document(path, review)
        self.assert_hold("linux-x64", "fixed_point")

    def test_corrupt_receipt(self):
        write(self.root / "linux-arm64/offline/receipt.txt", b"corruption")
        self.assert_hold("linux-arm64", "offline")

    def test_corrupt_source_archive(self):
        write(self.root / "linux-arm64/source.tar", b"corruption")
        self.assert_hold("linux-arm64", "offline")

    def test_malformed_c_inventory(self):
        write(self.root / "linux-x64/offline/stage3-c.sha256", b"corruption")
        self.assert_hold("linux-x64", "offline")

    def test_missing_network_controls(self):
        (self.root / "windows-arm64/host-evidence/network-controls.jsonl").unlink()
        self.assert_hold("windows-arm64", "offline")

    def test_failed_offline_command(self):
        write(self.root / "macos-arm64/offline/install.exit", b"1")
        self.assert_hold("macos-arm64", "offline")

    def test_failed_fixed_point_control(self):
        path = self.root / "linux-x64/fixed-point.json"
        review = gate.read_json(path)
        review["corruption_controls"]["c-unit"]["rejected"] = False
        self.hosts["linux-x64"]["fixed_point_sha256"] = document(path, review)
        self.assert_hold("linux-x64", "fixed_point")

    def test_failed_rollback(self):
        path = self.root / "macos-arm64/rollback/result.json"
        review = gate.read_json(path)
        review["passed"] = False
        self.hosts["macos-arm64"]["rollback_sha256"] = document(path, review)
        self.assert_hold("macos-arm64", "rollback")

    def test_corrupt_rollback_run(self):
        document(self.root / "windows-x64/rollback/rust/image.json", {"exit": 0})
        self.assert_hold("windows-x64", "rollback")


if __name__ == "__main__":
    unittest.main()
