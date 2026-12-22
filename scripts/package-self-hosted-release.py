"""Assemble the current locked source release around an unchanged v1 Stage 0."""

import argparse
from importlib import import_module
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
from tempfile import TemporaryDirectory
import tomllib

snapshot = import_module("bootstrap-snapshot")
HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
SUPPORT = "scripts/self-hosted-release"
SOURCE = (*snapshot.SOURCE_PATHS, "verification/lean/tests/paired-laws",
          "examples/verified-occupancy", "tests/fixtures/compiler-prerequisites/package.toml",
          "tests/fixtures/compiler-prerequisites/package.lock")
BOOTSTRAP = ("docs/bootstrap-snapshot-v1.json", "scripts/bootstrap-release/verify.cmake",
             "scripts/bootstrap-release/toolchain.cmake")


def bundle(args):
    revision = subprocess.check_output(
        ["git", "rev-parse", f"{args.revision}^{{commit}}"], cwd=ROOT, text=True
    ).strip()
    with TemporaryDirectory(dir=args.out) as tmp:
        root = Path(tmp) / "payload"
        root.mkdir()
        archive = Path(tmp) / "source.tar"
        subprocess.run(
            ["git", "archive", f"--output={archive}", revision, SUPPORT, *BOOTSTRAP, *SOURCE],
            cwd=ROOT, check=True,
        )
        with tarfile.open(archive) as source:
            source.extractall(root, filter="data")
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
