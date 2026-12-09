"""Resolve release metadata, package archives, and verify release binaries."""

import argparse
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
ARCH_ALIASES = {
    "x86_64": {"x86_64", "amd64"},
    "arm64": {"arm64", "aarch64"},
}


def read_package_version(manifest: Path) -> str:
    in_package = False
    version_pattern = re.compile(r'^version\s*=\s*"([^"]+)"(?:\s*(?:#.*)?)?$')
    for raw_line in manifest.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            in_package = line == "[package]"
            continue
        if in_package:
            match = version_pattern.match(line)
            if match:
                return match.group(1)
    raise SystemExit(f"Could not find [package].version in {manifest}")


def validate_host_arch(expected_arch: str) -> str:
    actual = platform.machine().lower()
    allowed = ARCH_ALIASES.get(expected_arch)
    if allowed is None:
        raise SystemExit(f"Unsupported expected architecture: {expected_arch}")
    if actual not in allowed:
        raise SystemExit(
            f"Host architecture {actual!r} does not match expected {expected_arch!r}"
        )
    return actual


def validate_safe_member_path(member_name: str) -> None:
    if not member_name or "\\" in member_name or member_name.startswith("/"):
        raise SystemExit(f"Unsafe archive member path: {member_name!r}")
    parts = PurePosixPath(member_name).parts
    if not parts or any(part in ("", ".", "..") for part in parts):
        raise SystemExit(f"Invalid archive member path segments: {member_name!r}")


def run_checked(cmd: list[str], *, cwd: Path, timeout: int = 300) -> str:
    result = subprocess.run(
        cmd,
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    if result.returncode != 0:
        raise SystemExit(
            f"Command failed ({result.returncode}): {' '.join(cmd)}\n"
            f"--- stdout ---\n{result.stdout}"
            f"--- stderr ---\n{result.stderr}"
        )
    return result.stdout


def cmd_meta(args: argparse.Namespace) -> None:
    version = read_package_version(args.manifest)
    validate_host_arch(args.expected_arch)
    if args.ref and args.ref.startswith("refs/tags/"):
        if not args.ref.startswith("refs/tags/v"):
            raise SystemExit(f"Expected a tag starting with 'v', got {args.ref!r}")
        tag_version = args.ref.removeprefix("refs/tags/v")
        if tag_version != version:
            raise SystemExit(
                f"Tag version {tag_version!r} does not match Cargo.toml version {version!r}"
            )

    tag = f"v{version}"
    archive = f"zeo-{tag}-{args.target}.{args.archive_ext}"
    output = f"version={version}\ntag={tag}\narchive={archive}\n"
    sys.stdout.write(output)
    if args.github_output:
        with Path(args.github_output).open("a", encoding="utf-8", newline="\n") as handle:
            handle.write(output)


def cmd_package(args: argparse.Namespace) -> None:
    bin_dir = args.bin_dir
    output = args.output
    output.parent.mkdir(parents=True, exist_ok=True)
    name = output.name

    if name.endswith(".zip"):
        binaries = ("zeo.exe", "zeo-lsp.exe")
        sources = []
        for binary in binaries:
            src = bin_dir / binary
            if not src.is_file():
                raise SystemExit(f"Missing release binary: {src}")
            sources.append((src, f"bin/{binary}"))
        with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            for src, arcname in sources:
                zf.write(src, arcname=arcname)
    elif name.endswith(".tar.gz"):
        binaries = ("zeo", "zeo-lsp")
        sources = []
        for binary in binaries:
            src = bin_dir / binary
            if not src.is_file():
                raise SystemExit(f"Missing release binary: {src}")
            sources.append((src, f"bin/{binary}"))
        with tarfile.open(output, "w:gz") as tf:
            dir_info = tarfile.TarInfo("bin")
            dir_info.type = tarfile.DIRTYPE
            dir_info.mode = 0o755
            dir_info.uid = 0
            dir_info.gid = 0
            dir_info.uname = ""
            dir_info.gname = ""
            tf.addfile(dir_info)
            for src, arcname in sources:
                stat_result = src.stat()
                file_info = tarfile.TarInfo(arcname)
                file_info.type = tarfile.REGTYPE
                file_info.size = stat_result.st_size
                file_info.mode = 0o755
                file_info.mtime = int(stat_result.st_mtime)
                file_info.uid = 0
                file_info.gid = 0
                file_info.uname = ""
                file_info.gname = ""
                with src.open("rb") as handle:
                    tf.addfile(file_info, handle)
    else:
        raise SystemExit(f"Unsupported archive format for {output}")


def extract_zip_verified(archive: Path, dest_dir: Path) -> tuple[Path, Path]:
    expected = {"bin/zeo.exe", "bin/zeo-lsp.exe"}
    with zipfile.ZipFile(archive, "r") as zf:
        seen = set()
        infos = zf.infolist()
        for info in infos:
            if info.is_dir():
                raise SystemExit(f"Unexpected directory entry in zip: {info.filename!r}")
            validate_safe_member_path(info.filename)
            if info.filename in seen:
                raise SystemExit(f"Duplicate zip entry: {info.filename!r}")
            seen.add(info.filename)
        if seen != expected:
            raise SystemExit(f"Unexpected zip contents {sorted(seen)}, expected {sorted(expected)}")
        for info in infos:
            dest = dest_dir / info.filename
            dest.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(info, "r") as src_f, dest.open("wb") as dst_f:
                shutil.copyfileobj(src_f, dst_f)
    return dest_dir / "bin" / "zeo.exe", dest_dir / "bin" / "zeo-lsp.exe"


def extract_tar_gz_verified(archive: Path, dest_dir: Path) -> tuple[Path, Path]:
    allowed = {"bin", "bin/zeo", "bin/zeo-lsp"}
    required = {"bin/zeo", "bin/zeo-lsp"}
    with tarfile.open(archive, "r:gz") as tf:
        members = tf.getmembers()
        seen = set()
        for member in members:
            norm = member.name.rstrip("/")
            validate_safe_member_path(norm)
            if norm in seen:
                raise SystemExit(f"Duplicate tar entry: {norm!r}")
            if norm not in allowed:
                raise SystemExit(f"Unexpected tar entry: {member.name!r}")
            if member.issym() or member.islnk():
                raise SystemExit(f"Disallowed link entry in tar: {member.name!r}")
            if norm == "bin":
                if not member.isdir():
                    raise SystemExit(f"Expected directory entry for 'bin', got {member.type!r}")
            elif not member.isreg():
                raise SystemExit(f"Expected regular file entry for {norm!r}, got {member.type!r}")
            seen.add(norm)
        if not required.issubset(seen):
            raise SystemExit(f"Missing required tar binaries: {sorted(required - seen)}")
        (dest_dir / "bin").mkdir(parents=True, exist_ok=True)
        for member in members:
            norm = member.name.rstrip("/")
            if norm == "bin":
                continue
            extracted = tf.extractfile(member)
            if extracted is None:
                raise SystemExit(f"Unable to read tar member {norm!r}")
            dest = dest_dir / norm
            with extracted, dest.open("wb") as dst_f:
                shutil.copyfileobj(extracted, dst_f)
            dest.chmod(member.mode & 0o777)

    zeo_bin = dest_dir / "bin" / "zeo"
    lsp_bin = dest_dir / "bin" / "zeo-lsp"
    for binary in (zeo_bin, lsp_bin):
        if not os.access(binary, os.X_OK):
            raise SystemExit(f"Extracted binary is not executable: {binary}")
    return zeo_bin, lsp_bin


def send_lsp_message(stream, payload: dict) -> None:
    body = json.dumps(payload).encode("utf-8")
    header = f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
    stream.write(header)
    stream.write(body)
    stream.flush()


def read_lsp_message(stream) -> dict:
    content_length = None
    while True:
        line = stream.readline()
        if not line:
            raise SystemExit("Unexpected EOF reading zeo-lsp headers")
        if line == b"\r\n":
            break
        text = line.decode("ascii", errors="replace").strip()
        if ":" in text:
            key, value = text.split(":", 1)
            if key.lower() == "content-length":
                content_length = int(value.strip())
    if content_length is None or content_length < 0:
        raise SystemExit("Missing valid Content-Length header from zeo-lsp")
    buf = bytearray()
    while len(buf) < content_length:
        chunk = stream.read(content_length - len(buf))
        if not chunk:
            raise SystemExit("Unexpected EOF reading zeo-lsp body")
        buf.extend(chunk)
    return json.loads(bytes(buf).decode("utf-8"))


def verify_lsp_handshake(lsp_bin: Path, expected_version: str, cwd: Path) -> None:
    proc = subprocess.Popen(
        [str(lsp_bin)],
        cwd=cwd,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None
    try:
        send_lsp_message(
            proc.stdin,
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"capabilities": {}},
            },
        )
        while True:
            msg = read_lsp_message(proc.stdout)
            if msg.get("id") == 1:
                if "error" in msg:
                    raise SystemExit(f"zeo-lsp initialize failed: {msg['error']}")
                server_info = msg.get("result", {}).get("serverInfo", {})
                if server_info.get("name") != "zeo-lsp":
                    raise SystemExit(f"Unexpected zeo-lsp serverInfo.name: {server_info!r}")
                if server_info.get("version") != expected_version:
                    raise SystemExit(
                        f"Unexpected zeo-lsp serverInfo.version: {server_info.get('version')!r} "
                        f"(expected {expected_version!r})"
                    )
                break

        send_lsp_message(
            proc.stdin,
            {"jsonrpc": "2.0", "method": "initialized", "params": {}},
        )
        send_lsp_message(
            proc.stdin,
            {"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": None},
        )
        while True:
            msg = read_lsp_message(proc.stdout)
            if msg.get("id") == 2:
                if "error" in msg:
                    raise SystemExit(f"zeo-lsp shutdown failed: {msg['error']}")
                break

        send_lsp_message(
            proc.stdin,
            {"jsonrpc": "2.0", "method": "exit", "params": None},
        )
        proc.stdin.close()
        returncode = proc.wait(timeout=15)
        if returncode != 0:
            stderr_text = proc.stderr.read().decode("utf-8", errors="replace")
            raise SystemExit(f"zeo-lsp exited {returncode}\n{stderr_text}")
    finally:
        for stream in (proc.stdin, proc.stdout, proc.stderr):
            try:
                stream.close()
            except OSError:
                pass
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)


def cmd_verify(args: argparse.Namespace) -> None:
    archive = args.archive.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="zeo-release-verify-") as tmp_dir:
        tmp = Path(tmp_dir)
        if archive.name.endswith(".zip"):
            zeo_bin, lsp_bin = extract_zip_verified(archive, tmp)
        elif archive.name.endswith(".tar.gz"):
            zeo_bin, lsp_bin = extract_tar_gz_verified(archive, tmp)
        else:
            raise SystemExit(f"Unsupported archive format for {archive}")

        zeo_bin = zeo_bin.resolve(strict=True)
        lsp_bin = lsp_bin.resolve(strict=True)

        zeo_version = run_checked([str(zeo_bin), "--version"], cwd=tmp).strip()
        if zeo_version != f"zeo {args.expected_version}":
            raise SystemExit(
                f"Unexpected zeo version output: {zeo_version!r} (expected 'zeo {args.expected_version}')"
            )
        lsp_version = run_checked([str(lsp_bin), "--version"], cwd=tmp).strip()
        if lsp_version != f"zeo-lsp {args.expected_version}":
            raise SystemExit(
                f"Unexpected zeo-lsp version output: {lsp_version!r} (expected 'zeo-lsp {args.expected_version}')"
            )

        verify_lsp_handshake(lsp_bin, args.expected_version, tmp)

        if args.skip_hosted_std:
            with tempfile.TemporaryDirectory(prefix="zeo-release-standalone-") as smoke_dir:
                project = Path(smoke_dir) / "smoke"
                src_app = project / "src" / "app"
                src_app.mkdir(parents=True, exist_ok=True)
                (project / "package.toml").write_text(
                    'manifest-version = 1\n\n[package]\nname = "smoke"\nversion = "0.1.0"\n'
                    'source-root = "src"\n\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
                    encoding="utf-8",
                    newline="\n",
                )
                (src_app / "main.zeo").write_text(
                    "fn answer() -> i32 {\n"
                    "    return 42;\n"
                    "}\n\n"
                    "fn main() -> i32 {\n"
                    "    if answer() == 42 {\n"
                    "        return 0;\n"
                    "    }\n"
                    "    return 1;\n"
                    "}\n\n"
                    'test "answer is 42" {\n'
                    "    if answer() != 42 {\n"
                    "        return Result.Err(1);\n"
                    "    }\n"
                    "}\n",
                    encoding="utf-8",
                    newline="\n",
                )
                run_checked([str(zeo_bin), "fmt", "--check"], cwd=project)
                run_checked([str(zeo_bin), "check"], cwd=project)
                run_checked([str(zeo_bin), "lint", "--deny-warnings"], cwd=project)
                test_out = run_checked([str(zeo_bin), "test"], cwd=project)
                if "1 passed; 0 failed" not in test_out.splitlines():
                    raise SystemExit(f"Unexpected standalone test output:\n{test_out}")
                exe_suffix = ".exe" if os.name == "nt" else ""
                shipping_rel = Path("build") / f"app-shipping{exe_suffix}"
                run_checked(
                    [str(zeo_bin), "build", "-o", str(shipping_rel), "--profile", "shipping"],
                    cwd=project,
                )
                shipping_bin = (project / shipping_rel).resolve(strict=True)
                run_checked([str(shipping_bin)], cwd=project)

            print(
                f"Verified {archive.name}: {zeo_version}, {lsp_version}, zeo-lsp handshake, standalone smoke + shipping build"
            )
            return

        run_checked(
            [sys.executable, str(ROOT / "scripts/verify-hosted-init.py"), "--zeo", str(zeo_bin)],
            cwd=ROOT,
            timeout=600,
        )

        with tempfile.TemporaryDirectory(prefix="zeo-release-smoke-") as smoke_dir:
            work = Path(smoke_dir)
            project = work / "smoke"
            run_checked([str(zeo_bin), "init", "smoke"], cwd=work)
            run_checked([str(zeo_bin), "fetch"], cwd=project)
            run_checked([str(zeo_bin), "fmt", "--check"], cwd=project)
            run_checked([str(zeo_bin), "check", "--locked"], cwd=project)
            run_checked([str(zeo_bin), "lint", "--locked", "--deny-warnings"], cwd=project)
            test_out = run_checked([str(zeo_bin), "test", "--locked"], cwd=project)
            if "1 passed; 0 failed" not in test_out.splitlines():
                raise SystemExit(f"Unexpected smoke test output:\n{test_out}")
            exe_suffix = ".exe" if os.name == "nt" else ""
            shipping_rel = Path("build") / f"app-shipping{exe_suffix}"
            run_checked(
                [
                    str(zeo_bin),
                    "build",
                    "-o",
                    str(shipping_rel),
                    "--profile",
                    "shipping",
                    "--locked",
                ],
                cwd=project,
            )
            shipping_bin = (project / shipping_rel).resolve(strict=True)
            app_out = run_checked([str(shipping_bin)], cwd=project)
            if app_out.splitlines() != ["Hello from Zeo!"]:
                raise SystemExit(f"Unexpected shipping executable output: {app_out!r}")

        print(
            f"Verified {archive.name}: {zeo_version}, {lsp_version}, zeo-lsp handshake, hosted quickstart + shipping build"
        )


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    meta = subparsers.add_parser("meta", help="Resolve Cargo version and validate runner metadata.")
    meta.add_argument("--manifest", type=Path, required=True)
    meta.add_argument(
        "--target",
        choices=("windows-x64", "windows-arm64", "linux-x64", "linux-arm64", "macos-arm64"),
        required=True,
    )
    meta.add_argument("--archive-ext", choices=("zip", "tar.gz"), required=True)
    meta.add_argument("--expected-arch", choices=("x86_64", "arm64"), required=True)
    meta.add_argument("--ref", default="")
    meta.add_argument("--github-output", default="")
    meta.set_defaults(handler=cmd_meta)

    package = subparsers.add_parser("package", help="Archive zeo and zeo-lsp binaries.")
    package.add_argument("--bin-dir", type=Path, required=True)
    package.add_argument("--output", type=Path, required=True)
    package.set_defaults(handler=cmd_package)

    verify = subparsers.add_parser("verify", help="Verify archive layout, versions, and hosted workflow.")
    verify.add_argument("--archive", type=Path, required=True)
    verify.add_argument("--expected-version", required=True)
    verify.add_argument("--skip-hosted-std", action="store_true")
    verify.set_defaults(handler=cmd_verify)

    return parser.parse_args()


def main() -> None:
    args = parse_args()
    args.handler(args)


if __name__ == "__main__":
    main()
