#!/usr/bin/env python3
"""Rehearse a published Rust rollback using a disposable native install."""

import argparse
import platform
import queue
import secrets
import shutil
import subprocess
import sys
import threading
from pathlib import Path

from cutover_evidence import (
    HOSTS, LSP_EXIT, LSP_INITIALIZE, LSP_INITIALIZED, LSP_SHUTDOWN_MIN, RUST_ARCHIVES, RUST_TAG, SOURCE, STAGES,
    authenticate, hex_value, inventory, lsp_reply, lsp_shutdown, pinned_rust_name,
    read_fields, read_lsp_frame, require, require_candidate, sha, source_lsp_version, write_json,
)

from cutover_image import check_native_image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from release_archive import (  # noqa: E402
    extract_tar_gz_verified, extract_zip_verified, send_lsp_message,
)

def run(directory, label, arguments, expected=0):
    proc = subprocess.run(arguments, cwd=directory, stdin=subprocess.DEVNULL, capture_output=True, timeout=120)
    (directory / f"{label}.stdout").write_bytes(proc.stdout)
    (directory / f"{label}.stderr").write_bytes(proc.stderr)
    write_json(directory / f"{label}.json", {"argv": list(map(str, arguments)), "exit": proc.returncode})
    require(proc.returncode == expected, f"{directory.name}/{label}: exit {proc.returncode}, expected {expected}")
    return proc.stdout


def probe_lsp(directory, argv, version, timeout=30):
    replies = queue.Queue()
    transcript = []

    def read_replies(stream, capture):
        try:
            for _ in range(3):
                reply = read_lsp_frame(stream, capture)
                replies.put(reply)
                if reply is None:
                    break
        except (OSError, ValueError) as error:
            replies.put(error)

    def receive():
        try:
            message = replies.get(timeout=timeout)
        except queue.Empty as error:
            raise ValueError("LSP response timed out with stdin still open") from error
        if isinstance(message, BaseException):
            raise ValueError(f"invalid LSP reply: {message}") from message
        return message

    with (directory / "lsp.stderr").open("wb") as stderr, (directory / "lsp.stdout").open("wb") as stdout:
        with subprocess.Popen(argv, cwd=directory, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=stderr, bufsize=0) as proc:
            reader = threading.Thread(target=read_replies, args=(proc.stdout, stdout), daemon=True)
            reader.start()

            def send(request):
                require(proc.poll() is None, "LSP exited before completing the exchange")
                send_lsp_message(proc.stdin, request)
                transcript.append({"sent": request})

            def receive_reply(request_id):
                reply = receive()
                require(isinstance(reply, dict), "expected JSON-RPC response")
                transcript.append({"received": reply})
                lsp_reply(reply, request_id, version)

            try:
                send(LSP_INITIALIZE)
                receive_reply(LSP_INITIALIZE["id"])
                send(LSP_INITIALIZED)
                shutdown_id = LSP_SHUTDOWN_MIN + secrets.randbelow(0x80000000 - LSP_SHUTDOWN_MIN)
                send(lsp_shutdown(shutdown_id))
                receive_reply(shutdown_id)
                send(LSP_EXIT)
                require(receive() is None, "unexpected LSP response after shutdown")
                status = proc.wait(timeout=timeout)
                require(status == 0 and not proc.stdin.closed, "LSP must exit cleanly with stdin still open")
                transcript.append({"exit": status, "stdin_open": True})
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=timeout)
                reader.join(timeout)
                write_json(directory / "lsp.transcript.json", transcript)
                write_json(directory / "lsp.json", {"argv": list(map(str, argv)), "exit": proc.returncode})


def smoke(step, active, expected, output, host, suffix, candidate_version):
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
    probe_lsp(directory, [lsp], version)
    (directory / "app.zeo").write_bytes(SOURCE)
    run(directory, "check", [cli, "check", "app.zeo"])
    image = directory / f"example{suffix}"
    run(directory, "build", [cli, "build", "app.zeo", "-o", image])
    check_native_image(image, host)
    run(directory, "image", [image], expected=42)
    require(inventory(active) == expected, f"{step}: active install changed")
    write_json(directory / "inventory.json", expected)
    return {
        "step": step, "cli_sha256": expected[cli_name], "lsp_sha256": expected[lsp_name],
        "lsp_version": version, "inventory_sha256": sha(directory / "inventory.json"),
        "source_sha256": sha(directory / "app.zeo"), "image_sha256": sha(image),
        "transcript_sha256": sha(directory / "lsp.transcript.json"),
        "commands_sha256": {
            label: {ext: sha(directory / f"{label}.{ext}") for ext in ("json", "stdout", "stderr")}
            for label in ("version", "check", "build", "lsp", "image")
        },
    }


def rehearse(args):
    host = args.host
    args.revision = args.revision.lower()
    args.archive_sha256 = args.archive_sha256.lower()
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
    require(source_lsp_version((payload / "source/compiler/src/lsp/server.zeo").read_bytes())
            == args.lsp_version, "expected LSP version differs from installed candidate source")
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
    stages = [smoke(STAGES[0], active, expected, evidence, host, suffix, args.lsp_version)]
    active.rename(held)
    prior.rename(active)
    stages.append(smoke(STAGES[1], active, rust, evidence, host, suffix, args.lsp_version))
    active.rename(prior)
    held.rename(active)
    stages.append(smoke(STAGES[2], active, expected, evidence, host, suffix, args.lsp_version))
    require(inventory(prior) == rust and inventory(candidate) == expected,
            "prior or original install changed")
    write_json(evidence / "result.json", {
        "format": 3, "passed": True, "revision": args.revision, "host": host,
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
