#!/usr/bin/env python3
"""Rehearse a published Rust rollback using a disposable native install."""

import argparse
import io
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

from cutover_evidence import (
    HOSTS, RUST_ARCHIVES, RUST_TAG, STAGES, authenticate, hex_value, inventory,
    pinned_rust_name, read_fields, require, require_candidate, sha, write_json,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from release_archive import (  # noqa: E402
    extract_tar_gz_verified, extract_zip_verified, read_lsp_message, send_lsp_message,
)

SOURCE = "fn main() -> i32 { return 42; }\n"


def run(directory, label, arguments, expected=0, stdin=None):
    proc = subprocess.run(arguments, cwd=directory, input=stdin, capture_output=True, timeout=120)
    (directory / f"{label}.stdout").write_bytes(proc.stdout)
    (directory / f"{label}.stderr").write_bytes(proc.stderr)
    write_json(directory / f"{label}.json", {"argv": list(map(str, arguments)), "exit": proc.returncode})
    require(proc.returncode == expected, f"{directory.name}/{label}: exit {proc.returncode}, expected {expected}")
    return proc.stdout


def probe_lsp(directory, lsp, version):
    request = io.BytesIO()
    for message in (
        {"id": 1, "method": "initialize", "params": {"capabilities": {}}},
        {"method": "initialized", "params": {}},
        {"id": 2, "method": "shutdown", "params": None},
        {"method": "exit", "params": None},
    ):
        send_lsp_message(request, {"jsonrpc": "2.0", **message})
    response = io.BytesIO(run(directory, "lsp", [lsp], stdin=request.getvalue()))
    messages = []
    while response.tell() < len(response.getbuffer()):
        messages.append(read_lsp_message(response))
    require(len(messages) == 2, "expected initialize and shutdown replies")
    initialize, shutdown = messages
    require(initialize["id"] == 1 and "error" not in initialize
            and initialize["result"]["serverInfo"] == {"name": "zeo-lsp", "version": version},
            "unexpected LSP initialize result")
    require(shutdown["id"] == 2 and "error" not in shutdown and shutdown["result"] is None,
            "unexpected LSP shutdown result")


def smoke(step, active, expected, output, suffix, candidate_version):
    directory = output / step
    directory.mkdir()
    rust = step == "rust"
    cli_name = f"bin/{'zeo' if rust else 'zeo-dev'}{suffix}"
    lsp_name = f"bin/zeo-lsp{suffix}"
    require(inventory(active) == expected, f"{step}: active install inventory mismatch")
    cli, lsp = active / cli_name, active / lsp_name
    version = RUST_TAG[1:] if rust else candidate_version
    if rust:
        require(run(directory, "version", [cli, "--version"]).strip() == f"zeo {version}".encode(),
                "unexpected published Rust CLI version")
    else:
        require(b"zeo-dev" in run(directory, "version", [cli, "--help"]), "unexpected candidate CLI help")
    probe_lsp(directory, lsp, version)
    (directory / "app.zeo").write_bytes(SOURCE.encode())
    run(directory, "check", [cli, "check", "app.zeo"])
    image = directory / f"example{suffix}"
    run(directory, "build", [cli, "build", "app.zeo", "-o", image])
    run(directory, "image", [image], expected=42)
    require(inventory(active) == expected, f"{step}: active install changed")
    write_json(directory / "inventory.json", expected)
    return {
        "step": step, "cli_sha256": expected[cli_name], "lsp_sha256": expected[lsp_name],
        "lsp_version": version, "inventory_sha256": sha(directory / "inventory.json"),
        "commands_sha256": {
            name: {file.suffix[1:]: sha(file) for file in directory.glob(f"{name}.*")}
            for name in ("version", "check", "build", "lsp", "image")
        },
    }


def rehearse(args):
    host = args.host
    system, machines, _ = HOSTS[host]
    require(platform.system() == system and platform.machine().lower() in machines,
            f"rehearsal must use a native {host} host")
    require(hex_value(args.revision, 40), "expected full lowercase Git revision")
    require(hex_value(args.archive_sha256), "expected lowercase source archive SHA-256")
    candidate = args.install.resolve(strict=True)
    output = args.output.resolve()
    require(candidate not in output.parents and candidate != output, "output overlaps verified install")
    payload = candidate / "share/zeo"
    receipt = read_fields(payload / "receipt.txt")
    require_candidate(receipt, host, args.revision, args.archive_sha256)
    require(sha(payload / "stage2-c.sha256") == receipt["fixed_point_sha256"],
            "installed C inventory differs from receipt")
    require(sha(payload / "source/compiler/package.lock") == receipt["compiler_lock_sha256"],
            "installed compiler lock differs from receipt")
    expected = inventory(candidate)
    suffix = ".exe" if system == "Windows" else ""
    for name in ("zeo-dev", "zeo-lsp"):
        require(expected[f"bin/{name}{suffix}"] == receipt["stage2_sha256"],
                f"installed {name} differs from audited Stage 2")
    rust_archive = args.rust_archive.resolve(strict=True)
    require(rust_archive.name == pinned_rust_name(host), "incorrect published Rust asset name")
    authenticate(rust_archive, RUST_ARCHIVES[host])

    output.mkdir()
    evidence = output / "evidence"
    evidence.mkdir()
    active, prior, held = (output / name for name in ("active", "prior", "held"))
    extractor = extract_zip_verified if suffix else extract_tar_gz_verified
    extractor(rust_archive, prior)
    rust = inventory(prior)
    shutil.copytree(candidate, active)
    stages = [smoke(STAGES[0], active, expected, evidence, suffix, args.lsp_version)]
    active.rename(held)
    prior.rename(active)
    stages.append(smoke(STAGES[1], active, rust, evidence, suffix, args.lsp_version))
    active.rename(prior)
    held.rename(active)
    stages.append(smoke(STAGES[2], active, expected, evidence, suffix, args.lsp_version))
    require(inventory(prior) == rust and inventory(candidate) == expected,
            "prior or original install changed")
    write_json(evidence / "result.json", {
        "format": 1, "passed": True, "revision": args.revision, "host": host,
        "source_archive_sha256": args.archive_sha256,
        "installer_receipt_sha256": expected["share/zeo/receipt.txt"],
        "rust_archive_sha256": RUST_ARCHIVES[host], "rust_tag": RUST_TAG, "stages": stages,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", required=True, choices=HOSTS)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--archive-sha256", required=True)
    parser.add_argument("--install", required=True, type=Path)
    parser.add_argument("--rust-archive", required=True, type=Path)
    parser.add_argument("--lsp-version", required=True, help="candidate LSP version from the source revision")
    parser.add_argument("--output", required=True, type=Path, help="fresh disposable directory with existing parent")
    try:
        rehearse(parser.parse_args())
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Rollback rehearsal failed: {error}\n")


if __name__ == "__main__":
    main()
