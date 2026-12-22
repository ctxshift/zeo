"""Assemble the current locked source release around an unchanged v1 Stage 0."""

import argparse
from hashlib import sha256
from importlib import import_module
import json
from pathlib import Path, PurePosixPath
import shutil
import subprocess
from tempfile import TemporaryDirectory
import tomllib

snapshot = import_module("bootstrap-snapshot")
HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
GIT = ("git", "--no-replace-objects", "-c", "core.autocrlf=false")
SUPPORT = "scripts/self-hosted-release"
WASI_WIT_PINS = {
    "assets/wasi-wit-0.3.0.tar.gz": "596182ecd79311c8d010389b78b0253d54bee596254002df504ea5cf0124b894",
    "assets/wasi-wit-0.3.1.tar.gz": "319d0eacc2d7abb8d5ccc44ac0e5c0d1ea0ebd8098ec83569aced46dbf9eb3e8",
}
SOURCE = (*snapshot.SOURCE_PATHS, *WASI_WIT_PINS, "verification/lean/lean-toolchain",
          "verification/lean/Zeo.lean", "verification/lean/Zeo", "examples/verified-occupancy",
          "tests/fixtures/compiler-prerequisites/package.toml", "tests/fixtures/compiler-prerequisites/package.lock")
BOOTSTRAP = ("docs/bootstrap-snapshot-v1.json", "scripts/bootstrap-release/verify.cmake",
             "scripts/bootstrap-release/toolchain.cmake")


def copy_revision_sources(revision, root, *, scopes=(SUPPORT, *BOOTSTRAP, *SOURCE)):
    records = subprocess.check_output(
        [*GIT, "ls-tree", "-r", "-z", "--full-tree", revision, "--", *scopes], cwd=ROOT
    )
    entries = {}
    for record in records.split(b"\0"):
        if not record:
            continue
        metadata, name = record.split(b"\t", 1)
        mode, kind, oid = metadata.split()
        path = PurePosixPath(name.decode("utf-8"))
        snapshot.require(kind == b"blob" and mode in (b"100644", b"100755")
                         and not path.is_absolute() and ".." not in path.parts,
                         f"Unsupported source tree entry: {path}")
        snapshot.require(path not in entries, f"Duplicate source tree entry: {path}")
        entries[path] = oid
    for scope in map(PurePosixPath, scopes):
        snapshot.require(any(path == scope or path.is_relative_to(scope) for path in entries),
                         f"Missing source tree input: {scope}")

    # Read Git blobs directly. Archive attributes may hide or rewrite tracked inputs.
    expected = {}
    with subprocess.Popen([*GIT, "cat-file", "--batch"], cwd=ROOT,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as blobs:
        for path, oid in entries.items():
            blobs.stdin.write(oid + b"\n")
            blobs.stdin.flush()
            header = blobs.stdout.readline().split()
            snapshot.require(len(header) == 3 and header[:2] == [oid, b"blob"]
                             and header[2].isdigit(), f"Invalid source blob: {path}")
            size = int(header[2])
            data = blobs.stdout.read(size)
            snapshot.require(len(data) == size and blobs.stdout.read(1) == b"\n",
                             f"Truncated source blob: {path}")
            destination = root / path
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
            expected[path.as_posix()] = sha256(data).hexdigest()
            expected.update({parent.as_posix(): "directory" for parent in path.parents
                             if parent != PurePosixPath(".")})
        blobs.stdin.close()
        snapshot.require(blobs.wait() == 0, "Could not read Git source blobs")
    snapshot.match(snapshot.inventory(root), expected)


def bundle(args):
    revision = subprocess.check_output(
        [*GIT, "rev-parse", "--verify", "--end-of-options", f"{args.revision}^{{commit}}"],
        cwd=ROOT, text=True,
    ).strip()
    with TemporaryDirectory(dir=args.out) as tmp:
        root = Path(tmp) / "payload"
        root.mkdir()
        copy_revision_sources(revision, root)
        for path, digest in WASI_WIT_PINS.items():
            snapshot.require(snapshot.digest(root / path) == digest, f"WASI WIT pin mismatch: {path}")
        shutil.move(root / SUPPORT, root / "release")
        shutil.move(root / BOOTSTRAP[0], root / "index.json")
        for path in BOOTSTRAP[1:]:
            shutil.move(root / path, root / "release" / Path(path).name)
        for path in ("docs", "scripts/bootstrap-release", "scripts"):
            (root / path).rmdir()
        index = json.loads((root / "index.json").read_bytes())
        frozen = index["hosts"][args.host]["archive_sha256"]
        snapshot.require(snapshot.digest(args.stage0) == frozen, "Expected the indexed v1 archive")
        shutil.copyfile(args.stage0, root / "snapshot.tar")
        snapshot.require(snapshot.digest(root / "snapshot.tar") == frozen, "Stage 0 changed during copy")

        lock = root / "compiler/package.lock"
        packages = []
        for package in tomllib.loads(lock.read_text(encoding="utf-8"))["packages"]:
            if package["source"] == "path" and package.get("path") == ".":
                packages.append("compiler")
                continue
            snapshot.require(package["source"] == "registry:zeo",
                             f"Unsupported package source: {package['source']}")
            path = Path("packages", "zeo", package["name"], package["version"])
            cached = args.cache / path.relative_to("packages")
            _, payload = snapshot.published_package(cached, package)
            snapshot.copy_payload(cached, root / path, payload)
            snapshot.published_package(root / path, package)
            for license in ("LICENSE", "NOTICE", "README.md"):
                if (cached / license).is_file():
                    shutil.copyfile(cached / license, root / path / license)
            packages.append(path.as_posix())

        sources = []
        for package in packages:
            manifest = tomllib.loads((root / package / "package.toml").read_text(encoding="utf-8"))
            tables = [manifest.get("c", {}).get(key, {})
                      for key in (args.host.split("-")[0], args.host)]
            snapshot.require(all(set(table) <= {"sources"} for table in tables),
                             f"Unsupported native options: {package}")
            paths = [*manifest.get("common-sources", ()), *manifest.get("native-sources", ())]
            for table in tables:
                paths.extend(table.get("sources", ()))
            for name in paths:
                path = f"{package}/{name}"
                snapshot.require((root / path).is_file(), f"Missing native input: {path}")
                sources.append(path)

        record = {
            "format": 1, "revision": revision, "host": args.host, "stage0_sha256": frozen,
            "lock_sha256": snapshot.digest(lock), "native_sources": sources,
            "payload": snapshot.inventory(root),
        }
        (root / "distribution.json").write_text(json.dumps(record, sort_keys=True, indent=2) + "\n",
                                                encoding="utf-8", newline="\n")
        name = f"zeo-self-hosted-source-{args.host}-{revision[:12]}.tar"
        artifact = args.out / name
        snapshot.archive(root, artifact)
    receipt = f"{snapshot.digest(artifact)}  {name}\n"
    (args.out / (name + ".sha256")).write_text(receipt, encoding="ascii", newline="\n")
    print(receipt, end="")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--host", choices=sorted(snapshot.HOSTS), required=True)
    parser.add_argument("--stage0", type=Path, required=True)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    bundle(args)


if __name__ == "__main__":
    main()
