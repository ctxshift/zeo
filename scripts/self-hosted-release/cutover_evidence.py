"""Shared inputs for the maintainer-side cutover checks."""

import hashlib
import json
import re
import stat
from pathlib import Path

SOURCE = b"fn main() -> i32 { return 42; }\n"
LSP_INITIALIZE = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}
LSP_INITIALIZED = {"jsonrpc": "2.0", "method": "initialized", "params": {}}
LSP_EXIT = {"jsonrpc": "2.0", "method": "exit", "params": None}
LSP_SHUTDOWN_MIN = 1024


def lsp_shutdown(request_id):
    require(type(request_id) is int and LSP_SHUTDOWN_MIN <= request_id <= 0x7fffffff, "invalid LSP shutdown request ID")
    return {"jsonrpc": "2.0", "id": request_id, "method": "shutdown", "params": None}


def read_lsp_frame(stream, capture=None):
    headers = {}
    for _ in range(16):
        line = stream.readline(8192)
        if capture is not None:
            capture.write(line)
            capture.flush()
        if not line and not headers:
            return None
        require(line.endswith(b"\r\n"), "invalid or truncated LSP header")
        if line == b"\r\n":
            break
        key, colon, value = line[:-2].partition(b":")
        key = key.lower()
        require(colon and key not in headers, "invalid or duplicate LSP header")
        headers[key] = value.strip()
    else:
        raise ValueError("too many LSP headers")
    length = headers.get(b"content-length", b"")
    require(re.fullmatch(rb"[0-9]{1,7}", length) and 0 < int(length) <= 1024 * 1024,
            "invalid or oversized LSP frame")
    body = bytearray()
    while len(body) < int(length):
        chunk = stream.read(int(length) - len(body))
        require(chunk, "truncated LSP response body")
        if capture is not None:
            capture.write(chunk)
            capture.flush()
        body.extend(chunk)
    message = parse_json(body.decode("utf-8"))
    require(isinstance(message, dict), "LSP response is not an object")
    return message


def lsp_reply(message, request_id, version):
    require(message["jsonrpc"] == "2.0" and type(message["id"]) is int
            and message["id"] == request_id and "error" not in message,
            f"unexpected LSP reply to request {request_id}")
    if request_id == 1:
        require(message["result"]["serverInfo"] == {"name": "zeo-lsp", "version": version}
                and isinstance(message["result"]["capabilities"], dict), "unexpected LSP identity or capabilities")
    else:
        require(message["result"] is None, "unexpected LSP shutdown result")


def source_lsp_version(source):
    matches = re.findall(rb'^const VERSION: Text = "([0-9]+\.[0-9]+\.[0-9]+(?:[-+][\w.+-]+)?)";\r?$', source, re.MULTILINE)
    require(len(matches) == 1, "candidate source has no unique LSP version")
    return matches[0].decode("ascii")

RUST_TAG = "v0.3.5"
RUST_ARCHIVES = {
    "linux-arm64": "101153efcd2d713b0481a33d78f10e7db892b83831a0a5383562d25f2f6c51bd",
    "linux-x64": "8b8cc70d1038ac9b0949cb1ae689ea0f9002af063138e74a38c4eade18cf412a",
    "macos-arm64": "3e67e6dcf54822c115eb0a6988c110004acb85fc92989c94f2ff1ddbff32eef6",
    "windows-arm64": "5d60aece7995e959070f06656df83f2f601173a719e8bb6896fe1d04dd2b7444",
    "windows-x64": "5ce4e37824ae97016a899cec976b92ed1f2c96891280b71383f10f3c1bff2f8b",
}
HOSTS = {
    "linux-arm64": ("Linux", {"aarch64", "arm64"}, "linux-private-network-namespace"),
    "linux-x64": ("Linux", {"x86_64", "amd64"}, "linux-private-network-namespace"),
    "macos-arm64": ("Darwin", {"arm64"}, "macos-seatbelt-deny-network"),
    "windows-arm64": ("Windows", {"arm64", "aarch64"}, "disconnected-windows-guest"),
    "windows-x64": ("Windows", {"amd64", "x86_64"}, "disconnected-windows-guest"),
}
WINDOWS_HOSTED = "hosted-windows-wfp-user"
STAGES = ("candidate", "rust", "reactivated")
PARITY_CHECKS = (
    "positive", "negative", "runtime", "interop", "verification",
    "source-tools", "editor", "sdk", "self-build-performance",
)


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def hex_value(value, size=64):
    return isinstance(value, str) and re.fullmatch(f"[0-9a-f]{{{size}}}", value) is not None


def sha(path):
    with path.open("rb") as stream:
        return stream_sha(stream)


def stream_sha(stream):
    digest = hashlib.sha256()
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(block)
    return digest.hexdigest()


def authenticate(path, expected):
    require(hex_value(expected) and sha(path) == expected, f"{path.name}: SHA-256 mismatch")


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate evidence key {key}")
        result[key] = value
    return result


def parse_json(raw):
    return json.loads(raw, object_pairs_hook=unique)


def read_json(path):
    document = parse_json(path.read_bytes())
    require(isinstance(document, dict), f"{path.name}: expected JSON object")
    return document


def read_fields(path):
    return unique(line.split("=", 1) for line in path.read_text(encoding="utf-8").splitlines())


def pinned_rust_name(host):
    extension = ".zip" if host.startswith("windows-") else ".tar.gz"
    return f"zeo-{RUST_TAG}-{host}{extension}"


def require_candidate(receipt, host, revision, archive_sha):
    require(receipt["host"] == host and receipt["revision"] == revision
            and receipt["source_archive_sha256"] == archive_sha, "installer candidate mismatch")
    for key in ("stage0_archive_sha256", "compiler_lock_sha256", "fixed_point_sha256",
                "stage0_sha256", "stage1_sha256", "stage2_sha256"):
        require(hex_value(receipt[key]), f"invalid installer digest {key}")


def reparse_point(path):
    return getattr(path.lstat(), "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT


def inventory(root):
    result = {}
    for entry in sorted(root.rglob("*")):
        require(not entry.is_symlink() and not reparse_point(entry),
                f"unsupported install entry {entry.relative_to(root)}")
        name = entry.relative_to(root).as_posix()
        if entry.is_dir():
            result[name] = "directory"
        else:
            require(entry.is_file(), f"unsupported install entry {name}")
            result[name] = sha(entry)
    require(result, "empty install")
    return result


def write_json(path, document):
    with Path(path).open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(document, stream, indent=2, sort_keys=True)
        stream.write("\n")
