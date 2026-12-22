#!/usr/bin/env python3
"""Check the five-host, same-revision evidence for a self-hosted release candidate."""

import argparse
import io
import ipaddress
import json
import math
import re
import subprocess
import sys
import tarfile
import zipfile
from functools import lru_cache
from pathlib import Path, PurePosixPath, PureWindowsPath

from cutover_evidence import (
    HOSTS, LSP_EXIT, LSP_INITIALIZE, LSP_INITIALIZED, PARITY_CHECKS, RUST_ARCHIVES, RUST_TAG,
    SOURCE, STAGES, WINDOWS_HOSTED, authenticate, hex_value, lsp_reply, lsp_shutdown, parse_json,
    pinned_rust_name, read_fields, read_json, read_lsp_frame, require, require_candidate,
    source_lsp_version, stream_sha, sha, write_json,
)

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benchmarks"))
from compiler_differential import MATRIX, corpus, file_inventory_sha256, report_bytes
from cutover_image import check_native_image
from cutover_offline import (
    check_audit_paths, check_graph_and_lsp, check_observed_build_tools, compiler_setting_matches, native_path,
)

OFFLINE_COMMANDS = """
    install check resolve analyze graph build executable run test lint fmt fmt-check lsp lsp-build
    export lean-version suggest proof rollback-stage0 reactivate replay run-image test-image
""".split()
POSIX_COMMANDS = "archive-compile-a archive-compile-b archive-link-a archive-link-b archive-dependencies".split()
POSIX_FAILURES = "output-directory link-failure compile-failure missing-host-asset".split()
AUDIT_DENIALS = "direct indirect sibling-image long-nonce nested-image".split()
OBSERVATIONS = sorted({step.name for step in corpus()} | {
    "probe-build-fold", "probe-build-missing-assembler", "probe-build-missing-source", "probe-build-unknown-symbol",
    "trap-debug-run", "trap-iteration-run", "trap-shipping-run",
    "valid-debug-run", "valid-iteration-run", "valid-shipping-run", "valid-unchecked-run",
})
FIXTURES = {"invalid", "probe", "runtime", "valid", "verification"}
C_OBSERVATIONS = {step.name for step in corpus() if step.artifact == "c"}
PROOF_OBSERVATIONS = {step.name for step in corpus() if step.artifact == "proof"}
HISTORICAL_SEED = "b5e698e39a356f5495461ce2b74c758d22140e81"
FIXTURE_SOURCES = {
    "valid": "tests/fixtures/test_layout",
    "verification": "examples/verified-parity",
    "probe": "tests/fixtures/compiler-prerequisites",
}
GENERATED_FIXTURES = {
    "invalid": {
        "package.toml": {"bytes": 140, "sha256": "d3c5cfdd4274f046c665084380b9862fbbc33aed31b51a6663a67cdf52171f31"},
        "src/app/main.zeo": {"bytes": 45, "sha256": "b263a8e9002eeba45baf0a21a524dd720ecaa5d4e1e39bb4e47ed0120d035ee7"},
    },
    "runtime": {
        "trap.zeo": {"bytes": 92, "sha256": "4fb7071f8256a301e8821cfa37a585c4b3a91e498943ddc1ee3441407ebf74af"},
    },
}
GENERATED_C = re.compile(r"zeo_(?:entry\.c|program\.h|unit_[0-9]+\.c)")
PROOF_CONTROLS = {
    "manifest-producer", "report-producer", "manifest-digest",
    "proof-metadata", "proof-json-bytes", "lean-bytes",
}
ENDPOINTS = ("external-ipv4", "loopback-InterNetwork", "loopback-InterNetworkV6")
EVIDENCE_ERRORS = (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError, tarfile.TarError, zipfile.BadZipFile,
                   subprocess.SubprocessError)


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
        outside, local4, local6 = [ipaddress.ip_address(endpoint["address"]) for endpoint in endpoints]
        require(outside.version == 4 and outside.is_global and not outside.is_multicast
                and local4 == ipaddress.ip_address("127.0.0.1") and local6 == ipaddress.ip_address("::1"),
                "expected distinct external IPv4, IPv4 loopback and IPv6 loopback controls")
        for endpoint, first in zip(endpoints, rows[0]["endpoints"]):
            require(all(endpoint[key] == first[key] for key in ("address", "port", "name"))
                    and type(endpoint["port"]) is int and 0 < endpoint["port"] <= 65535,
                    "Windows network endpoints changed")
            status = "AccessDenied" if index in (3, 5) else "connected"
            require(endpoint["status"] == status, "Windows network isolation control failed")


def archive_member(archive, name):
    member = archive.getmember(name)
    require(member.isfile(), f"{name}: expected regular archive member")
    return archive.extractfile(member)


def check_archive(directory, archive_sha, receipt, lean_sha):
    path = directory / "source.tar"
    authenticate(path, archive_sha)
    with tarfile.open(path, "r:") as archive:
        with archive_member(archive, "compiler/package.lock") as stream:
            require(stream_sha(stream) == receipt["compiler_lock_sha256"],
                    "source archive compiler lock mismatch")
        with archive_member(archive, "distribution.json") as stream:
            metadata = parse_json(stream.read())
        require(metadata["format"] == 1 and metadata["revision"] == receipt["revision"]
                and metadata["host"] == receipt["host"] and metadata["lock_sha256"] == receipt["compiler_lock_sha256"]
                and metadata["stage0_sha256"] == receipt["stage0_archive_sha256"],
                "source archive manifest differs from installer receipt")
        lean = ROOT / "scripts/self-hosted-release/lean.json"
        snapshot = ROOT / "docs/bootstrap-snapshot-v1.json"
        for name, pin in (("release/lean.json", lean), ("index.json", snapshot)):
            with archive_member(archive, name) as stream:
                content = stream.read()
            require(parse_json(content) == read_json(pin)
                    and stream_sha(io.BytesIO(content)) == metadata["payload"][name],
                    f"{name}: archive policy pin mismatch")
        host = receipt["host"]
        require(read_json(lean)[host]["sha256"] == lean_sha, "Lean archive does not match host pin")
        frozen = read_json(snapshot)["hosts"][host]["archive_sha256"]
        with archive_member(archive, "snapshot.tar") as stream:
            require(stream_sha(stream) == receipt["stage0_archive_sha256"] == frozen
                    == metadata["payload"]["snapshot.tar"],
                    "frozen Stage 0 archive does not match host pin")
        with archive_member(archive, "compiler/src/lsp/server.zeo") as stream:
            lsp_version = source_lsp_version(stream.read())
        if host.startswith("windows-"):
            with archive_member(archive, "release/test-windows-audit.cmake") as stream:
                controls = stream.read()
            require(stream_sha(io.BytesIO(controls)) == metadata["payload"]["release/test-windows-audit.cmake"],
                    "Windows audit controls differ from the archive manifest")
            profiles = re.findall(rb"foreach\(policy ([a-z ]+)\)", controls)
            require(profiles in ([b"ordinary allow forbid"], [b"ordinary allow console forbid"]),
                    "unknown Windows mixed-process audit profile")
            return tuple(profiles[0].decode("ascii").split()), lsp_version
    return (), lsp_version


def audit_status(offline, name, expected):
    status = (offline / f"{name}.exit").read_text(encoding="utf-8").strip()
    require(re.fullmatch(r"[0-9]+", status) and (expected is None or status == str(expected)),
            f"offline {name} failed or has an unexpected exit")
    return int(status)


def check_audit_controls(offline, system, windows_policies, root, network):
    for name in AUDIT_DENIALS:
        expected = {"Linux": 0, "Windows": 126, "Darwin": None}[system]
        code = audit_status(offline, name, expected)
        require(system != "Darwin" or code != 0, f"{name}: seatbelt process denial missing")
    for number in range(1, 4):
        for kind in windows_policies:
            name = f"mixed-{kind}-{number}"
            work = root / "mixed-process-controls" / f"{kind}-{number}"
            args = (offline / f"{name}.command.txt").read_text(encoding="utf-8").splitlines()
            mode = "smoke" if network == "pending-hosted-windows-controls" else "offline"
            workload = kind if kind in {"ordinary", "console"} else "mixed"
            require(len(args) == 6 and native_path("windows-x64", args[0]) == root / "control/windows-audit.exe"
                    and args[1] == mode and list(map(PureWindowsPath, args[2:5])) ==
                    [work, work / "allow.txt", work / "probe.exe"] and args[5] == workload,
                    f"{name}: wrong Windows mixed-process audit command")
            denied = kind == "forbid"
            audit_status(offline, name, 126 if denied else 37)
            stderr = (offline / f"{name}.stderr").read_text(encoding="utf-8", errors="replace")
            marker = re.findall(r"^audit forbidden exec (.+)$", stderr, re.MULTILINE)
            want = ("mixed-process-controls", f"{kind}-{number}", "marker.exe")
            require((len(marker) == 1 and native_path("windows-x64", marker[0]).parts[-3:] == want)
                    if denied else not marker,
                    f"{name}: expected mixed process marker classification")
            if not denied:
                expected = "reaped" if "console" in windows_policies else "detached"
                cleanup = re.search(rf"^audit {expected} idle MSVC PDB server ", stderr, re.MULTILINE)
                require(bool(cleanup) == (kind != "ordinary"), f"{name}: mixed process server cleanup mismatch")
                if cleanup and expected == "reaped":
                    events = re.findall(r"^audit (exec .*marker\.exe|stopping idle MSVC PDB server .*)$",
                                        stderr, re.MULTILINE)
                    require(len(events) == 2 and events[0].startswith("exec "),
                            f"{name}: child marker must precede compiler server shutdown")


def check_native_tools(offline, approved, host):
    path = offline / "native-tools.sha256"
    authenticate(path, approved["native_tools_sha256"])
    windows = host.startswith("windows-")
    path_type = PureWindowsPath if windows else PurePosixPath
    tools = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        digest, name = line.split("  ", 1)
        tool = path_type(name)
        require(hex_value(digest) and tool.is_absolute() and tool not in tools and ".." not in tool.parts,
                "invalid or duplicate native tool inventory entry")
        tools[tool] = digest
    names = {tool.name.lower() for tool in tools}
    if windows:
        require({"cl.exe", "link.exe", "lib.exe", "cmake.exe", "ninja.exe", "rc.exe", "mt.exe"} <= names,
                "Windows compiler, SDK or build tools missing")
        arch = host.rsplit("-", 1)[1]
        require(all(any(tool.name.lower() == name and tool.parent.name.lower() == arch
                        for tool in tools) for name in ("rc.exe", "mt.exe")),
                "Windows SDK tool paths do not match host architecture")
    elif host == "macos-arm64":
        require({"clang", "ld", "ar", "xcrun", "cmake", "ninja"} <= names, "macOS native tools missing")
    else:
        architecture = "x86_64" if host == "linux-x64" else "aarch64"
        require({"cmake", "ninja"} <= names
                and any(re.fullmatch(rf"(?:{architecture}-linux-gnu-)?(?:gcc|clang)(?:-[0-9]+)?", n) for n in names)
                and any(re.fullmatch(rf"(?:{architecture}-linux-gnu-)?(?:ld(?:\.bfd|\.lld)?|lld)", n) for n in names)
                and names & {"ar", f"{architecture}-linux-gnu-ar"}, "Linux native tools missing")
    return tools


def check_native_environment(offline, tools, host, native):
    if host.startswith("windows-"):
        sdk_version = native["WindowsSDKVersion"].rstrip("\\/")
        arch = host.rsplit("-", 1)[1]
        require(re.fullmatch(r"[0-9]+(?:\.[0-9]+){3}", sdk_version)
                and re.fullmatch(r"[0-9]+(?:\.[0-9]+){2}", native["VCToolsVersion"])
                and all(any(tuple(part.lower() for part in tool.parts[-3:]) == (sdk_version, arch, name)
                            for tool in tools) for name in ("rc.exe", "mt.exe")),
                "fixed-point Windows SDK paths differ from tool inventory")
    elif host == "macos-arm64":
        sdk = PurePosixPath(native["SDKROOT"])
        require(sdk.is_absolute() and sdk.parent.name == "SDKs" and sdk.suffix == ".sdk"
                and sdk.parent.parent / "usr/bin/clang" in tools, "fixed-point macOS SDK differs from tool inventory")
    if "CC" in native:
        compiler = native_path(host, native["CC"])
        build = check_observed_build_tools(offline, host, tools)
        require(compiler_setting_matches(compiler, build, host, tools),
                "fixed-point CC differs from the installer resolved C compiler")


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

    for name in OFFLINE_COMMANDS:
        audit_status(offline, name, 0)
    audit_status(offline, "publish-existing", 1)
    if system != "Windows":
        for name in POSIX_COMMANDS:
            audit_status(offline, name, 0)
        for name in POSIX_FAILURES:
            audit_status(offline, name, 1)
    windows_policies, version = check_archive(directory, archive_sha, receipt, result["lean_sha256"])
    tools = check_native_tools(offline, approved, host)
    lean_directory = read_json(ROOT / "scripts/self-hosted-release/lean.json")[host]["directory"]
    # Check process exit controls before replay path reconciliation, so a failing exit is reported directly.
    cwd = (offline / "replay.command.txt").read_text(encoding="utf-8").partition("\n")[0].removeprefix("cwd=")
    check_audit_controls(offline, system, windows_policies, native_path(host, cwd), result["network"])
    root = check_audit_paths(offline, host, result, lean_directory, tools)
    check_graph_and_lsp(offline, host, root, version)
    for name, expected in (("lean-version", b"version 4.24.0"), ("executable", b"offline package"),
                           ("test", b"arrival fills the last slot")):
        require(expected in (offline / f"{name}.stdout").read_bytes(), f"{name}: offline witness missing")
    for name, state in (("export", "exported"), ("suggest", "suggested"), ("proof", "verified")):
        require(read_json(offline / name / "report.json")["state"] == state, f"{name}: proof witness missing")
    authenticate(offline / "stage2-c.sha256", receipt["fixed_point_sha256"])
    authenticate(offline / "stage3-c.sha256", receipt["fixed_point_sha256"])
    rollback = (offline / "rollback.sha256").read_text(encoding="utf-8").splitlines()
    old, current = receipt["stage0_sha256"], receipt["stage2_sha256"]
    require(old != current and rollback == [f"{old}  frozen-v1-stage0", f"{current}  candidate",
                                            f"{old}  rollback", f"{current}  reactivation"],
            "offline Stage 0 rollback identity mismatch")


def check_fixed(directory, approved, host, revision, archive_sha):
    path = directory / "fixed-point.json"
    authenticate(path, approved["fixed_point_sha256"])
    fixed = read_json(path)
    require(fixed["format"] == 1 and fixed["matrix"] == MATRIX and fixed["passed"] is True
            and fixed["required_observations"] == len(OBSERVATIONS)
            and "error" not in fixed and "emission_error" not in fixed, "fixed-point qualification failed")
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
    native = environment.get("native")
    required = {"WindowsSDKVersion", "VCToolsVersion"} if system == "Windows" else (
        {"SDKROOT"} if system == "Darwin" else set()
    )
    require(isinstance(native, dict) and required <= native.keys()
            and set(native) <= {"CC", "SDKROOT", "WindowsSDKVersion", "VCToolsVersion"}
            and all(isinstance(value, str) and value.strip() for value in native.values())
            and re.fullmatch(r"\d+\.\d+\.\d+(?:[a-z0-9]+)?", environment.get("python", "")),
            "fixed-point native toolchain declaration missing or malformed")
    offline = directory / "offline"
    check_native_environment(offline, check_native_tools(offline, approved, host), host, native)
    stages = fixed["stages"]
    require(set(stages) == {"stage1", "stage2"}, "fixed-point stage missing")
    for name, stage in stages.items():
        require(stage["producer_sha256"] == receipt[f"{name}_sha256"]
                and stage["inventory_sha256"] == receipt["fixed_point_sha256"],
                f"{name} fixed-point identity mismatch")
        require("error" not in stage and stage["observations"] == len(OBSERVATIONS)
                and stage["observation_names"] == OBSERVATIONS and stage["corpus_failures"] == [],
                f"{name} corpus incomplete or failed")
        emitted = "stage2-c" if name == "stage1" else "stage3-c"
        require(stage["emitted_tree"] == emitted and hex_value(stage["metadata_sha256"]),
                f"{name} emission metadata missing")
        validate_emission_inventory(directory / "offline" / f"{emitted}.sha256", stage["files"],
                                    receipt["fixed_point_sha256"])
        require(set(stage["c_inventory_sha256"]) == C_OBSERVATIONS
                and all(map(hex_value, stage["c_inventory_sha256"].values())),
                f"{name} C corpus inventories incomplete or malformed")
    for key in ("files", "metadata_sha256", "observation_names", "c_inventory_sha256"):
        require(stages["stage1"][key] and stages["stage1"][key] == stages["stage2"][key],
                f"fixed-point stages disagree on {key}")
    require(fixed["proof_errors"] == {} and fixed["emission_mismatches"] == []
            and fixed["corpus"] == {"mismatches": {}, "c_layout_differences": [], "artifact_kinds_match": True},
            "fixed-point comparison failed")
    require(hex_value(fixed["runtime_payload_sha256"]), "fixed point runtime identity missing")
    require(fixed["fixtures"] == expected_fixture_inventory(ROOT, revision),
            "fixed point fixtures differ from the candidate revision's corpus inputs")
    source_archive = directory / "source.tar"
    authenticate(source_archive, archive_sha)
    package_files, runtime_files, manifest_digest = fixed_inputs(source_archive)
    require(fixed["packages"] == package_files and fixed["runtime_payload_sha256"] == file_inventory_sha256(runtime_files),
            "fixed point packages or runtime inventory differ from the archive")
    emission = emission_metadata(receipt, package_files, manifest_digest)
    emission_digest = stream_sha(io.BytesIO(report_bytes(emission)))
    require(all(stage["metadata_sha256"] == emission_digest for stage in stages.values()),
            "fixed point deterministic emission metadata differs")
    different_producers = receipt["stage1_sha256"] != receipt["stage2_sha256"]
    raw_mismatches = {name: ["files"] for name in PROOF_OBSERVATIONS} if different_producers else {}
    require(fixed["raw_corpus"] == {"mismatches": raw_mismatches, "c_layout_differences": []},
            "raw corpus had unexplained differences")
    check_fixed_controls(fixed, stages["stage2"]["files"])


@lru_cache(maxsize=4)
def expected_fixture_inventory(root, revision):
    git = ["git", "--no-replace-objects"]
    tree = subprocess.run([*git, "ls-tree", "-r", "-z", revision, "--", *FIXTURE_SOURCES.values()],
                          cwd=root, check=True, capture_output=True).stdout
    files = {name: {} for name in FIXTURE_SOURCES}
    blobs = []
    for entry in tree.split(b"\0"):
        if not entry:
            continue
        fields, name = entry.split(b"\t", 1)
        mode, kind, oid = fields.split()
        path = PurePosixPath(name.decode("utf-8"))
        if set(path.parts) & {"build", ".zeo-cache", ".zeo-packages", "__pycache__"}:
            continue
        require(kind == b"blob" and mode in {b"100644", b"100755"}, "nonregular corpus fixture input")
        group, relative = next((group, path.relative_to(scope).as_posix())
                               for group, scope in FIXTURE_SOURCES.items() if path.is_relative_to(scope))
        blobs.append((group, relative, oid))
    response = subprocess.run(
        [*git, "cat-file", "--batch"], cwd=root, check=True, capture_output=True,
        input=b"".join(oid + b"\n" for _, _, oid in blobs),
    ).stdout
    stream = io.BytesIO(response)
    for group, relative, oid in blobs:
        actual, kind, size = stream.readline().split()
        require(actual == oid and kind == b"blob" and size.isdigit(), "invalid retained Git fixture blob")
        count = int(size)
        content = stream.read(count)
        require(len(content) == count and stream.read(1) == b"\n", "truncated retained Git fixture blob")
        files[group][relative] = {"bytes": count, "sha256": stream_sha(io.BytesIO(content))}
    require(all(files.values()) and not stream.read(1), "missing corpus fixture source tree")
    return dict(files, **GENERATED_FIXTURES)


def fixed_inputs(path):
    with tarfile.open(path, "r:") as archive:
        with archive_member(archive, "distribution.json") as stream:
            data = stream.read()
        payload = parse_json(data)["payload"]
        packages = {}
        runtime = {"packages/": None, "source/": None, "distribution.json": {
            "bytes": len(data), "sha256": stream_sha(io.BytesIO(data)),
        }}
        for name, digest in payload.items():
            group, _, relative = name.partition("/")
            if group not in {"packages", "compiler", "src", "verification"} or name == "packages":
                continue
            runtime_name = name if group == "packages" else f"source/{name}"
            entry = None
            if digest == "directory":
                runtime_name += "/"
                relative += "/"
            else:
                member = archive.getmember(name)
                require(member.isfile() and hex_value(digest), "invalid fixed point archive input inventory")
                entry = {"bytes": member.size, "sha256": digest}
            runtime[runtime_name] = entry
            if group == "packages":
                packages[relative] = entry
        require(packages and file_inventory(packages, directories=True), "fixed point package inventory missing")
        return packages, runtime, payload["compiler/package.toml"]


def emission_metadata(receipt, packages, manifest_digest):
    metadata = {key: receipt[key] for key in ("revision", "host", "source_archive_sha256",
                                             "stage0_archive_sha256", "compiler_lock_sha256")}
    return dict(metadata, argv=["<producer>", "emit-c", "bundle/compiler/package.toml", "<generated>",
                               "--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict",
                               "--target", "zeo-dev", "--locked", "--package-cache", "bundle/packages"],
                package_inventory_sha256=file_inventory_sha256(packages), source_manifest_sha256=manifest_digest)


def file_inventory(files, directories=False):
    return bool(files) and all((value is None and directories and name.endswith("/")) or
                               (isinstance(value, dict) and set(value) == {"bytes", "sha256"}
                                and type(value["bytes"]) is int and value["bytes"] >= 0
                                and hex_value(value["sha256"])) for name, value in files.items())


def validate_emission_inventory(path, files, digest):
    authenticate(path, digest)
    require(file_inventory(files) and {"zeo_entry.c", "zeo_program.h"} <= files.keys()
            and any(name.startswith("zeo_unit_") for name in files)
            and all(GENERATED_C.fullmatch(name) and info["bytes"] > 0 for name, info in files.items()),
            "missing or malformed generated C inventory")
    expected = "".join(f"{files[name]['sha256']}  {name}\n" for name in sorted(files))
    require(path.read_text(encoding="utf-8") == expected, "reported generated files differ from raw C inventory")


def check_fixed_controls(fixed, emitted):
    controls = fixed["corruption_controls"]
    require(set(controls) == {"c-unit", "header", "metadata"}, "emission controls missing")
    unit = controls["c-unit"]["changed"]
    require(unit.startswith("generated-c/zeo_unit_") and unit.removeprefix("generated-c/") in emitted,
            "deliberate C unit control did not change an emitted unit")
    for label, changed in (("c-unit", unit), ("header", "generated-c/zeo_program.h"), ("metadata", "emission.json")):
        control = controls[label]
        require(control == {"changed": changed, "mismatches": [changed], "rejected": True}
                and control["rejected"] is True, f"{label}: fixed-point mismatch control failed")
    require(set(fixed["proof_controls"]) == PROOF_OBSERVATIONS, "proof controls missing")
    for proof, checks in fixed["proof_controls"].items():
        require(set(checks) == PROOF_CONTROLS, f"{proof}: provenance or byte controls missing")
        for label, check in checks.items():
            detail = {key: value for key, value in check.items() if key != "rejected"}
            require(check["rejected"] is True, f"{proof}/{label}: proof control failed")
            if label in {"manifest-producer", "report-producer", "manifest-digest"}:
                require(set(detail) == {"error"} and "provenance" in detail["error"],
                        f"{proof}/{label}: expected a provenance rejection")
            else:
                require(detail == {"mismatches": {proof: ["files"]}}, f"{proof}/{label}: missing proof bytes mismatch")


def check_rollback(directory, approved, host, revision, archive_sha):
    evidence = directory / "rollback"
    require("rollback_sha256" in approved, "published Rust rollback receipt missing")
    authenticate(evidence / "result.json", approved["rollback_sha256"])
    review = read_json(evidence / "result.json")
    require(review["format"] == 3 and review["passed"] is True and review["host"] == host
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
    rust_binaries = published_rust(directory, host, suffix)
    source_archive = directory / "source.tar"
    authenticate(source_archive, archive_sha)
    with tarfile.open(source_archive, "r:") as archive, archive_member(archive, "compiler/src/lsp/server.zeo") as source:
        candidate_version = source_lsp_version(source.read())
    inventories = {}
    active_path = None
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
            require(files == rust_binaries, "rollback binaries differ from the published archive")
        else:
            require(stage["cli_sha256"] == stage["lsp_sha256"] == receipt["stage2_sha256"]
                    and files["share/zeo/receipt.txt"] == review["installer_receipt_sha256"],
                    "rollback did not execute audited candidate")
        version = RUST_TAG[1:] if step == "rust" else candidate_version
        require(stage["lsp_version"] == version, f"{step}: unexpected LSP version")
        current_path = check_rollback_commands(subdirectory, stage, cli, suffix, version, host)
        require(active_path is None or active_path == current_path, "rehearsal changed the active prefix path")
        active_path = current_path
    require(inventories["candidate"] == inventories["reactivated"], "candidate was not restored byte for byte")


def published_rust(directory, host, suffix):
    archive_path = directory / pinned_rust_name(host)
    authenticate(archive_path, RUST_ARCHIVES[host])
    inventory = {"bin": "directory"}
    opener = zipfile.ZipFile if suffix else tarfile.open
    with opener(archive_path) as archive:
        for name in ("zeo", "zeo-lsp"):
            binary = f"bin/{name}{suffix}"
            with (archive.open(binary) if suffix else archive_member(archive, binary)) as stream:
                inventory[binary] = stream_sha(stream)
    return inventory


def check_rollback_commands(directory, stage, cli, suffix, version, host):
    step = stage["step"]
    paths = PureWindowsPath if suffix else PurePosixPath
    source = directory / "app.zeo"
    authenticate(source, stage["source_sha256"])
    require(source.read_bytes() == SOURCE, f"{step}: rollback fixture differs")
    image = f"example{suffix}"
    image_file = directory / image
    authenticate(image_file, stage["image_sha256"])
    check_native_image(image_file, host)

    commands = {}
    require(set(stage["commands_sha256"]) == {"version", "check", "build", "lsp", "image"},
            f"{step}: rollback command coverage incomplete")
    for label, digests in stage["commands_sha256"].items():
        require(set(digests) == {"json", "stdout", "stderr"}, f"{step}/{label}: command record incomplete")
        for extension, digest in digests.items():
            authenticate(directory / f"{label}.{extension}", digest)
        command = read_json(directory / f"{label}.json")
        require(type(command["exit"]) is int and command["exit"] == (42 if label == "image" else 0),
                f"{step}/{label} failed")
        commands[label] = command["argv"]
    compiler = paths(commands["version"][0])
    require(compiler.is_absolute() and compiler.parts[-3:] == ("active", "bin", f"{cli}{suffix}"),
            f"{step}: CLI must come from the disposable active prefix")
    active = compiler.parents[1]
    original_image = active.parent / "evidence" / step / image
    version_flag = "--version" if step == "rust" else "--help"
    for label, expected in (
        ("version", [version_flag]), ("check", ["check", "app.zeo"]),
        ("build", ["build", "app.zeo", "-o", str(original_image)]),
    ):
        argv = commands[label]
        require(paths(argv[0]) == compiler and argv[1:] == expected, f"{step}/{label}: unexpected CLI argv")
    require(len(commands["image"]) == len(commands["lsp"]) == 1
            and paths(commands["image"][0]) == original_image
            and paths(commands["lsp"][0]) == active / "bin" / f"zeo-lsp{suffix}",
            f"{step}: LSP or native image argv mismatch")
    output = (directory / "version.stdout").read_bytes()
    require(output.strip() == f"zeo {version}".encode() if step == "rust"
            else b"usage: zeo-dev source" in output, f"{step}: CLI version or help result mismatch")
    check_transcript(directory, stage["transcript_sha256"], version)
    return active


def check_transcript(directory, digest, version):
    transcript = directory / "lsp.transcript.json"
    authenticate(transcript, digest)
    events = parse_json(transcript.read_bytes())
    require(len(events) == 7, "interactive LSP transcript incomplete")
    shutdown_id = events[3]["sent"]["id"]
    output = io.BytesIO((directory / "lsp.stdout").read_bytes())
    initialize = read_lsp_frame(output)
    shutdown = read_lsp_frame(output)
    require(initialize is not None and shutdown is not None, "missing retained LSP response")
    lsp_reply(initialize, LSP_INITIALIZE["id"], version)
    lsp_reply(shutdown, shutdown_id, version)
    expected = [
        {"sent": LSP_INITIALIZE}, {"received": initialize}, {"sent": LSP_INITIALIZED},
        {"sent": lsp_shutdown(shutdown_id)}, {"received": shutdown}, {"sent": LSP_EXIT},
        {"exit": 0, "stdin_open": True},
    ]
    # Python equality treats JSON true, 1 and 1.0 as equal.
    require(json.dumps(events, sort_keys=True) == json.dumps(expected, sort_keys=True)
            and not output.read(1), "unexpected retained JSON-RPC event or output")


PARITY_CASES = {
    "positive": {"compile"}, "negative": {"diagnostics"}, "runtime": {"execution"},
    "interop": {"c", "cpp"}, "verification": {"export", "proof"},
    "source-tools": {"cli", "lsp"}, "editor": {"activation"}, "sdk": {"consumer"},
    "self-build-performance": {"clean", "warm"},
}


def parity_candidate_hosts(root, approved, revision):
    require(set(approved) == HOSTS.keys(), "parity requires all authenticated host inputs")
    identities = {}
    for host, row in approved.items():
        path = root / host / "offline/receipt.txt"
        authenticate(path, row["installer_receipt_sha256"])
        receipt = read_fields(path)
        require_candidate(receipt, host, revision, row["archive_sha256"])
        rust = row["parity_rust_sha256"]
        require(hex_value(rust) and rust != receipt["stage2_sha256"], f"{host}: independent Rust compiler missing")
        identities[host] = {
            "archive_sha256": row["archive_sha256"], "installer_receipt_sha256": row["installer_receipt_sha256"],
            "candidate_sha256": receipt["stage2_sha256"], "rust_sha256": rust,
        }
    return identities


def historical_seed_limit(observed, reference_revision):
    if (reference_revision != HISTORICAL_SEED or observed["exit"] != 1
            or observed["stdout"] != "" or observed.get("image_sha256") is not None):
        return False
    try:
        envelope = parse_json(observed["stderr"])
    except ValueError:
        return False
    if not isinstance(envelope, dict) or set(envelope) != {"diagnostics"}:
        return False
    diagnostics = envelope["diagnostics"]
    if not isinstance(diagnostics, list) or len(diagnostics) != 1 or not isinstance(diagnostics[0], dict):
        return False
    diagnostic = diagnostics[0]
    primary = diagnostic.get("primary")
    return (diagnostic.get("severity") == "error" and diagnostic.get("code") == "E0001"
            and diagnostic.get("message") == "generic specialization limit exceeded (256)"
            and isinstance(primary, dict) and str(primary.get("path", "")).endswith(".zeo")
            and type(primary.get("byte_start")) is int and type(primary.get("byte_end")) is int
            and 0 <= primary["byte_start"] < primary["byte_end"])


def check_parity(root, digest, revision, index_digest, approved):
    require(digest is not None, "independent parity review missing")
    parity = root / "parity"
    path = parity / "review.json"
    authenticate(path, digest)
    review = read_json(path)
    require(review["format"] == 2 and review["revision"] == revision
            and review["index_sha256"] == index_digest and review["verdict"] == "accepted",
            "independent parity review is open, rejected, or bound to different candidate evidence")
    require(review["unresolved_differences"] == [], "unresolved parity differences")
    identities = parity_candidate_hosts(root, approved, revision)
    require(review["hosts"] == identities, "independent parity review compiler identities differ")
    require(set(review["checks"]) == set(PARITY_CHECKS), "parity coverage incomplete")
    for check in PARITY_CHECKS:
        item = review["checks"][check]
        require(item["passed"] is True, f"parity {check} failed")
        evidence = parity / f"{check}.json"
        authenticate(evidence, item["sha256"])
        record = read_json(evidence)
        require(record["format"] == 1 and record["revision"] == revision and record["category"] == check
                and set(record["hosts"]) == HOSTS.keys(), f"{check}: structured parity coverage incomplete")
        for host, cases in record["hosts"].items():
            require(PARITY_CASES[check] <= cases.keys(), f"{check}/{host}: required parity observations missing")
            for name, pair in cases.items():
                require(re.fullmatch(r"[a-z0-9][a-z0-9-]*", name), f"{check}/{host}: invalid case name")
                expected = pair["expected_exit"]
                require(hex_value(pair["input_sha256"]) and type(expected) is int
                        and (check != "negative" or expected != 0), f"{check}/{host}/{name}: invalid parity workload")
                for lane in ("candidate", "rust"):
                    command = parity / check / host / name / f"{lane}.json"
                    authenticate(command, pair[f"{lane}_record_sha256"])
                    observed = read_json(command)
                    argv = observed["argv"]
                    require(observed["compiler_sha256"] == identities[host][f"{lane}_sha256"]
                            and observed["input_sha256"] == pair["input_sha256"]
                            and type(observed["exit"]) is int
                            and isinstance(argv, list) and argv and all(isinstance(arg, str) and arg for arg in argv)
                            and isinstance(observed["stdout"], str) and isinstance(observed["stderr"], str),
                            f"{check}/{host}/{name}: {lane} command outcome or identity differs")
                    if check == "self-build-performance" and lane == "rust":
                        require(not historical_seed_limit(observed, approved[host].get("parity_rust_revision")),
                                f"{host}/{name}: historical Rust seed hit its known specialization limit. "
                                "No successful comparable self-build")
                    successful = check != "negative" and (check != "runtime" or name in PARITY_CASES[check])
                    require(observed["exit"] == expected and (not successful or expected == 0),
                            f"{check}/{host}/{name}: {lane} did not satisfy the required exit")
                    if check == "negative":
                        require(observed["stdout"].strip() or observed["stderr"].strip(),
                                f"{host}/{name}: missing {lane} diagnostic output")
                    if check == "self-build-performance":
                        seconds = observed["elapsed_seconds"]
                        require(type(seconds) in (float, int) and math.isfinite(seconds) and seconds > 0
                                and hex_value(observed["image_sha256"]),
                                f"{host}/{name}: missing measured {lane} self-build or executable digest")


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
    capture(report["parity"], check_parity, root, parity_digest, revision, index_digest, approved)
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
    parity_digest = args.parity_review_sha256.lower() if args.parity_review_sha256 is not None else None
    report = check(args.evidence, args.revision.lower(), args.index_sha256.lower(), parity_digest)
    write_json(args.report, report)
    print(report["status"])
    return 0 if report["status"] == "evidence-complete" else 1


if __name__ == "__main__":
    sys.exit(main())
