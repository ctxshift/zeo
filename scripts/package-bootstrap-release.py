"""Assemble a deterministic offline release kit around an indexed v1 snapshot."""

import argparse
from importlib import import_module
import json
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory

snapshot = import_module("bootstrap-snapshot")
HERE = Path(__file__).resolve().parent
INDEX = HERE.parent / "docs/bootstrap-snapshot-v1.json"
SUPPORT = (
    "README.md",
    "bootstrap.cmake",
    "verify.cmake",
    "receipt.cmake.in",
    "driver/package.toml",
    "driver/package.lock",
    "driver/src/driver/main.zeo",
    "native/CMakeLists.txt",
)


def package(source, out):
    index = json.loads(INDEX.read_bytes())
    checksum = snapshot.digest(source)
    hosts = [host for host, pins in index["hosts"].items() if pins["archive_sha256"] == checksum]
    snapshot.require(len(hosts) == 1, "Archive does not match the v1 snapshot index")
    host, = hosts
    revision = index["source_revision"][:12]
    name = f"zeo-bootstrap-release-v1-{host}-{revision}.tar"
    with TemporaryDirectory(prefix="zeo-bootstrap-release-") as tmp:
        root = Path(tmp)
        shutil.copyfile(source, root / "snapshot.tar")
        snapshot.require(snapshot.digest(root / "snapshot.tar") == checksum, "Snapshot archive changed during assembly")
        for path, origin in (("index.json", INDEX), *((p, HERE / "bootstrap-release" / p) for p in SUPPORT)):
            dest = root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(origin.read_bytes().replace(b"\r\n", b"\n"))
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
