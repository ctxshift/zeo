#!/usr/bin/env python3
"""Check the five-host, same-revision evidence for a self-hosted release candidate."""

import argparse
import sys
import tarfile
from pathlib import Path

from cutover_evidence import (
    HOSTS, PARITY_CHECKS, RUST_ARCHIVES, RUST_TAG, STAGES, WINDOWS_HOSTED, authenticate,
    hex_value, parse_json, read_fields, read_json, require, require_candidate, stream_sha, write_json,
)

OFFLINE_COMMANDS = """
    install check resolve analyze graph build run test lint fmt fmt-check lsp lsp-build
    export suggest proof rollback-stage0 reactivate replay
""".split()
PROOF_CONTROLS = {
    "manifest-producer", "report-producer", "manifest-digest",
    "proof-metadata", "proof-json-bytes", "lean-bytes",
}
ENDPOINTS = ("external-ipv4", "loopback-InterNetwork", "loopback-InterNetworkV6")
EVIDENCE_ERRORS = (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError, tarfile.TarError)


def check_windows_host(directory, approved, worker):
    path = directory / "host-evidence/result.txt"
    authenticate(path, approved["host_result_sha256"])
    hosted = read_fields(path)
    require(hosted["result"] == "qualified" and hosted["network"] == WINDOWS_HOSTED,
            "Windows controller did not qualify")
    require(all(hosted[key] == worker[key] for key in (
        "host", "revision", "archive_sha256", "lean_sha256", "interpreter_controls",
    )), "Windows worker and controller disagree")
    authenticate(directory / "offline/result.txt", hosted["worker_receipt_sha256"])
    control_log = directory / "host-evidence/network-controls.jsonl"
    authenticate(control_log, hosted["network_controls_sha256"])
    rows = [parse_json(line) for line in control_log.read_bytes().splitlines()]
    require(len(rows) == 7, "missing Windows network controls")
    expected_phases = (
        ("before-policy", "agent"), ("before-policy", "worker-child"),
        ("before-replay", "agent"), ("before-replay", "worker-child"),
        ("after-replay", "agent"), ("after-replay", "worker-child"),
        ("after-policy", "worker-child"),
    )
    for index, (row, phase) in enumerate(zip(rows, expected_phases)):
        require((row["phase"], row["identity"]) == phase, "unexpected Windows network probe order")
        endpoints = row["endpoints"]
        require(tuple(endpoint["name"] for endpoint in endpoints) == ENDPOINTS,
                "missing Windows control endpoint")
        for endpoint, first in zip(endpoints, rows[0]["endpoints"]):
            require(all(endpoint[key] == first[key] for key in ("address", "port", "name"))
                    and type(endpoint["port"]) is int and 0 < endpoint["port"] <= 65535,
                    "Windows network endpoints changed")
            status = "AccessDenied" if index in (3, 5) else "connected"
            require(endpoint["status"] == status, "Windows network isolation control failed")


def check_archive(directory, archive_sha, receipt):
    path = directory / "source.tar"
    authenticate(path, archive_sha)
    with tarfile.open(path, "r:") as archive:
        lock = archive.getmember("compiler/package.lock")
        manifest = archive.getmember("distribution.json")
        require(lock.isfile() and manifest.isfile(), "source archive inputs must be regular files")
        with archive.extractfile(lock) as stream:
            require(stream_sha(stream) == receipt["compiler_lock_sha256"],
                    "source archive compiler lock mismatch")
        with archive.extractfile(manifest) as stream:
            metadata = parse_json(stream.read())
        require(metadata["format"] == 1 and metadata["revision"] == receipt["revision"]
                and metadata["host"] == receipt["host"] and metadata["lock_sha256"] == receipt["compiler_lock_sha256"]
                and metadata["stage0_sha256"] == receipt["stage0_archive_sha256"],
                "source archive manifest differs from installer receipt")


def check_offline(directory, approved, host, revision, archive_sha):
    offline = directory / "offline"
    authenticate(offline / "result.txt", approved["offline_result_sha256"])
    authenticate(offline / "receipt.txt", approved["installer_receipt_sha256"])
    receipt = read_fields(offline / "receipt.txt")
    result = read_fields(offline / "result.txt")
    require_candidate(receipt, host, revision, archive_sha)
    require(result["host"] == host and result["revision"] == revision
            and result["archive_sha256"] == archive_sha, "offline candidate mismatch")
    require(result["interpreter_controls"] == "direct,indirect,bundled"
            and hex_value(result["lean_sha256"]), "missing offline controls")
    system, _, network = HOSTS[host]
    if system == "Windows" and result["network"] == "pending-hosted-windows-controls":
        require(result["result"] == "audited", "Windows worker did not finish the audit")
        check_windows_host(directory, approved, result)
    else:
        require(result["result"] == "qualified" and result["network"] == network,
                "offline process or network qualification failed")

    def exit_code(name):
        return int((offline / f"{name}.exit").read_text(encoding="utf-8"))

    for name in OFFLINE_COMMANDS:
        require(exit_code(name) == 0, f"offline {name} failed")
    require(exit_code("publish-existing") != 0, "existing-prefix publication control did not fail")
    for name in ("direct", "indirect"):
        code = exit_code(name)
        require({"Windows": code == 126, "Darwin": code != 0, "Linux": code == 0}[system],
                f"interpreter {name} control failed")
    authenticate(offline / "stage2-c.sha256", receipt["fixed_point_sha256"])
    authenticate(offline / "stage3-c.sha256", receipt["fixed_point_sha256"])
    rollback = (offline / "rollback.sha256").read_text(encoding="utf-8").splitlines()
    require([line.split()[0] for line in rollback] == [receipt["stage0_sha256"], receipt["stage2_sha256"]] * 2,
            "offline Stage 0 rollback identity mismatch")
    check_archive(directory, archive_sha, receipt)


def check_fixed(directory, approved, host, revision, archive_sha):
    path = directory / "fixed-point.json"
    authenticate(path, approved["fixed_point_sha256"])
    fixed = read_json(path)
    require(fixed["format"] == fixed["matrix"] == 1 and fixed["passed"] is True
            and fixed["required_observations"] == 52, "fixed-point qualification failed")
    require(fixed["declared"] == {"host": host, "revision": revision, "archive_sha256": archive_sha},
            "fixed-point candidate mismatch")
    authenticate(directory / "offline/receipt.txt", approved["installer_receipt_sha256"])
    receipt = read_fields(directory / "offline/receipt.txt")
    require_candidate(receipt, host, revision, archive_sha)
    require(fixed["receipt"] == receipt, "fixed-point installer receipt mismatch")
    environment = fixed["host_environment"]
    system, machines, _ = HOSTS[host]
    require(environment["system"] == system and environment["machine"].lower() in machines,
            "fixed-point host environment mismatch")
    stages = fixed["stages"]
    require(set(stages) == {"stage1", "stage2"}, "fixed-point stage missing")
    for name, stage in stages.items():
        require(stage["producer_sha256"] == receipt[f"{name}_sha256"]
                and stage["inventory_sha256"] == receipt["fixed_point_sha256"],
                f"{name} fixed-point identity mismatch")
        require(stage["observations"] == len(stage["observation_names"])
                == len(set(stage["observation_names"])) == 52 and stage["corpus_failures"] == [],
                f"{name} corpus incomplete or failed")
    for key in ("files", "metadata_sha256", "observation_names", "c_inventory_sha256"):
        require(stages["stage1"][key] and stages["stage1"][key] == stages["stage2"][key],
                f"fixed-point stages disagree on {key}")
    require(fixed["proof_errors"] == {} and fixed["emission_mismatches"] == []
            and fixed["corpus"] == {"mismatches": {}, "c_layout_differences": [], "artifact_kinds_match": True},
            "fixed-point comparison failed")
    check_controls(fixed["corruption_controls"], {"c-unit", "header", "metadata"})
    require(set(fixed["proof_controls"]) == {"verify-laws", "verify-contracts"}, "proof controls missing")
    for controls in fixed["proof_controls"].values():
        check_controls(controls, PROOF_CONTROLS)


def check_controls(controls, names):
    require(set(controls) == names and all(control["rejected"] is True for control in controls.values()),
            "deliberate corruption was not rejected")


def check_rollback(directory, approved, host, revision, archive_sha):
    evidence = directory / "rollback"
    require("rollback_sha256" in approved, "published Rust rollback receipt missing")
    authenticate(evidence / "result.json", approved["rollback_sha256"])
    review = read_json(evidence / "result.json")
    require(review["format"] == 1 and review["passed"] is True and review["host"] == host
            and review["revision"] == revision and review["source_archive_sha256"] == archive_sha,
            "published rollback failed or used different candidate")
    require(review["rust_tag"] == RUST_TAG and review["rust_archive_sha256"] == RUST_ARCHIVES[host],
            "published rollback archive mismatch")
    receipt_file = directory / "offline/receipt.txt"
    authenticate(receipt_file, approved["installer_receipt_sha256"])
    receipt = read_fields(receipt_file)
    require_candidate(receipt, host, revision, archive_sha)
    require(review["installer_receipt_sha256"] == approved["installer_receipt_sha256"],
            "rollback installer receipt mismatch")
    require(tuple(stage["step"] for stage in review["stages"]) == STAGES, "incomplete rollback rehearsal")
    suffix = ".exe" if host.startswith("windows-") else ""
    inventories = {}
    for stage in review["stages"]:
        step = stage["step"]
        subdirectory = evidence / step
        authenticate(subdirectory / "inventory.json", stage["inventory_sha256"])
        files = inventories[step] = read_json(subdirectory / "inventory.json")
        cli = "zeo" if step == "rust" else "zeo-dev"
        require(hex_value(stage["cli_sha256"]) and stage["cli_sha256"] == files[f"bin/{cli}{suffix}"]
                and hex_value(stage["lsp_sha256"]) and stage["lsp_sha256"] == files[f"bin/zeo-lsp{suffix}"],
                f"{step} compiler identity mismatch")
        if step == "rust":
            require(stage["lsp_version"] == RUST_TAG[1:], "unexpected Rust LSP version")
        else:
            require(stage["cli_sha256"] == stage["lsp_sha256"] == receipt["stage2_sha256"]
                    and files["share/zeo/receipt.txt"] == review["installer_receipt_sha256"],
                    "rollback did not execute audited candidate")
        for label in ("version", "check", "build", "lsp", "image"):
            digests = stage["commands_sha256"][label]
            for extension in ("json", "stdout", "stderr"):
                authenticate(subdirectory / f"{label}.{extension}", digests[extension])
            command = read_json(subdirectory / f"{label}.json")
            require(type(command["exit"]) is int and command["exit"] == (42 if label == "image" else 0),
                    f"{step}/{label} failed")
    require(inventories["candidate"] == inventories["reactivated"], "candidate was not restored byte for byte")


def check_parity(root, digest, revision):
    require(digest is not None, "independent parity review missing")
    path = root / "parity/review.json"
    authenticate(path, digest)
    review = read_json(path)
    require(review["format"] == 1 and review["revision"] == revision and review["verdict"] == "accepted",
            "independent parity review is open, rejected, or from another revision")
    require(review["unresolved_differences"] == [], "unresolved parity differences")
    require(set(review["checks"]) == set(PARITY_CHECKS), "parity coverage incomplete")
    for check in PARITY_CHECKS:
        item = review["checks"][check]
        require(item["passed"] is True, f"parity {check} failed")
        authenticate(root / "parity" / f"{check}.txt", item["sha256"])


def check(root, revision, index_digest, parity_digest):
    report = {"revision": revision, "hosts": {}, "parity": {}, "index": {}}

    def capture(record, action, *args):
        try:
            action(*args)
            record["passed"] = True
        except EVIDENCE_ERRORS as error:
            record.update(passed=False, reason=str(error))

    def load_index():
        require(hex_value(revision, 40), "expected full lowercase Git revision")
        path = root / "index.json"
        authenticate(path, index_digest)
        index = read_json(path)
        require(index["format"] == 1 and index["revision"] == revision, "candidate index revision mismatch")
        require(set(index["hosts"]) <= HOSTS.keys(), "candidate index contains an undeclared host")
        approved.update(index["hosts"])

    approved = {}
    capture(report["index"], load_index)
    for host in HOSTS:
        checks = report["hosts"][host] = {}
        for key, action in (("offline", check_offline), ("fixed_point", check_fixed), ("rollback", check_rollback)):
            record = checks[key] = {}
            if host not in approved:
                record.update(passed=False, reason="host missing from authenticated index")
            else:
                row = approved[host]
                capture(record, lambda: action(root / host, row, host, revision, row["archive_sha256"]))
    capture(report["parity"], check_parity, root, parity_digest, revision)
    passed = report["index"]["passed"] and report["parity"]["passed"] and all(
        record["passed"] for checks in report["hosts"].values() for record in checks.values()
    )
    report["status"] = "evidence-complete" if passed else "hold"
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence", required=True, type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--index-sha256", required=True)
    parser.add_argument("--parity-review-sha256")
    parser.add_argument("--report", required=True, type=Path)
    args = parser.parse_args()
    report = check(args.evidence, args.revision, args.index_sha256, args.parity_review_sha256)
    write_json(args.report, report)
    print(report["status"])
    return 0 if report["status"] == "evidence-complete" else 1


if __name__ == "__main__":
    sys.exit(main())
