"""Assemble a deterministic offline release kit around an indexed v1 snapshot."""

import argparse
from hashlib import sha256
from importlib import import_module
from io import BytesIO
import json
from pathlib import Path
import shutil
import tarfile
from tempfile import TemporaryDirectory

snapshot = import_module("bootstrap-snapshot")
HERE = Path(__file__).resolve().parent
INDEX = HERE.parent / "docs/bootstrap-snapshot-v1.json"
KIT = HERE / "bootstrap-release"
SUPPORT = (
    "README.md",
    "verify.cmake",
    "receipt.cmake",
    "toolchain.cmake",
    "driver/package.toml",
    "driver/package.lock",
    "driver/src/driver/main.zeo",
    "native/CMakeLists.txt",
)


def read_member(archive, path):
    stream = archive.extractfile(path)
    snapshot.require(stream is not None, f"Missing archive member: {path}")
    with stream:
        return stream.read()


def libuv_inventory(source, manifest_sha256, destination):
    with tarfile.open(source) as archive:
        manifest = read_member(archive, "snapshot.json")
        snapshot.require(sha256(manifest).hexdigest() == manifest_sha256, "Altered v1 snapshot manifest")
        uv = json.loads(manifest)["dependencies"]["libuv"]
        source_bytes = read_member(archive, uv["archive"])
    snapshot.require(sha256(source_bytes).hexdigest() == uv["sha256"], "Altered libuv source archive")
    with tarfile.open(fileobj=BytesIO(source_bytes)) as archive:
        archive.extractall(destination, filter="data")
    inventory = snapshot.inventory(destination / ("libuv-" + uv["commit"]))
    for notice, digest in uv["notice_digests"].items():
        snapshot.require(inventory.get(notice) == digest, f"Altered libuv notice: {notice}")
    return inventory


def normalized(path):
    return path.read_bytes().replace(b"\r\n", b"\n")


def package(source, out):
    index = json.loads(INDEX.read_bytes())
    checksum = snapshot.digest(source)
    hosts = [host for host, pins in index["hosts"].items() if pins["archive_sha256"] == checksum]
    snapshot.require(len(hosts) == 1, "Archive does not match the v1 snapshot index")
    host, = hosts
    revision = index["source_revision"][:12]
    name = f"zeo-bootstrap-release-v1-{host}-{revision}.tar"
    with TemporaryDirectory(prefix="zeo-bootstrap-release-") as tmp:
        root = Path(tmp) / "kit"
        root.mkdir()
        (root / "index.json").write_bytes(normalized(INDEX))
        for path in SUPPORT:
            dest = root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(normalized(KIT / path))
        pins = {
            "support": snapshot.inventory(root),
            "libuv": libuv_inventory(source, index["hosts"][host]["manifest_sha256"], Path(tmp) / "uv"),
        }
        encoded = (json.dumps(pins, indent=2, sort_keys=True) + "\n").encode("ascii")
        (root / "kit-inputs.json").write_bytes(encoded)
        entry = normalized(KIT / "bootstrap.cmake")
        marker = b"@KIT_INPUTS_SHA256@"
        snapshot.require(entry.count(marker) == 1, "Expected exactly one kit input digest marker")
        (root / "bootstrap.cmake").write_bytes(entry.replace(marker, sha256(encoded).hexdigest().encode("ascii")))
        shutil.copyfile(source, root / "snapshot.tar")
        snapshot.require(snapshot.digest(root / "snapshot.tar") == checksum, "Snapshot archive changed during assembly")
        out.mkdir(parents=True, exist_ok=True)
        artifact = out / name
        snapshot.archive(root, artifact)
    receipt = f"{snapshot.digest(artifact)}  {name}\n"
    (out / (name + ".sha256")).write_bytes(receipt.encode("ascii"))
    print(receipt, end="")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True, help="indexed v1 snapshot")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    package(args.archive, args.out)


if __name__ == "__main__":
    main()
