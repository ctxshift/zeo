"""Exercise the vendor CLI with local archives and isolated example directories."""

import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile


SCRIPT = Path(__file__).with_name("fetch_vendor.py").resolve()
FILES = {"upstream/file.c": b"original\n", "upstream/subdir/file.h": b"header\n"}


def content_hash(files):
    contents = b"".join(
        name.encode("utf-8") + b"\0" + len(data).to_bytes(8, "little") + data
        for name, data in sorted(files.items())
    )
    return hashlib.sha256(contents).hexdigest()


class VendorTests(unittest.TestCase):
    def setUp(self):
        workspace = self.enterContext(tempfile.TemporaryDirectory())
        self.cwd = Path(workspace)
        self.vendor = self.cwd / "src/vendor"
        self.dest = self.vendor / "library"

    def fixture(self, kind="zip", files=FILES):
        self.archive = self.cwd / f"fixture.{kind}"
        if kind == "zip":
            with zipfile.ZipFile(self.archive, "w") as archive:
                for name, data in files.items():
                    archive.writestr(name, data)
        else:
            with tarfile.open(self.archive, "w:gz") as archive:
                for name, data in files.items():
                    entry = tarfile.TarInfo(name)
                    entry.size = len(data)
                    archive.addfile(entry, io.BytesIO(data))
        return {
            "url": self.archive.as_uri(),
            "archive_type": kind,
            "archive_sha256": hashlib.sha256(self.archive.read_bytes()).hexdigest(),
            "content_sha256": content_hash({"file.c": FILES["upstream/file.c"]}),
            "dest": "src/vendor/library",
            "files": [{"from": "upstream/file.c", "to": "file.c"}],
        }

    def manifest(self, source, name="vendor.json"):
        (self.cwd / name).write_text(json.dumps({"schema": 1, "sources": [source]}), encoding="utf-8")

    def invoke(self, *args, expected=0):
        result = subprocess.run([sys.executable, SCRIPT, "--json", *args],
                                cwd=self.cwd, text=True, capture_output=True)
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        return json.loads(result.stdout)

    def test_fetch_zip_and_verify(self):
        self.manifest(self.fixture(), "pinned.json")
        stamp = self.invoke("--manifest", "pinned.json")
        self.assertEqual(stamp["status"], "installed")
        self.assertEqual(stamp["sources"][0]["files"], ["file.c"])
        self.assertEqual((self.dest / "file.c").read_bytes(), FILES["upstream/file.c"])
        self.assertEqual(self.invoke("--manifest", "pinned.json", "--verify-only")["status"], "verified")
        (self.dest / "file.c").write_bytes(b"tampered")
        self.invoke("--manifest", "pinned.json", "--verify-only", expected=1)

    def test_tar_directory_with_filter_and_exclusion(self):
        source = self.fixture("tar.gz", {**FILES, "upstream/skip.h": b"skip", "upstream/README": b"skip"})
        source["files"] = []
        source["dir_copies"] = [{"from": "upstream", "to": ".", "include_ext": [".c", ".h"],
                                 "exclude": ["skip.h"]}]
        source["content_sha256"] = content_hash({name.removeprefix("upstream/"): data
                                                for name, data in FILES.items()})
        self.manifest(source)
        stamp = self.invoke()
        self.assertEqual(stamp["sources"][0]["files"], ["file.c", "subdir/file.h"])
        self.assertEqual((self.dest / "subdir/file.h").read_bytes(), FILES["upstream/subdir/file.h"])

    def test_archive_hash_mismatch(self):
        source = self.fixture()
        source["archive_sha256"] = "0" * 64
        self.manifest(source)
        self.assertIn("archive SHA-256 mismatch", self.invoke(expected=1)["error"])
        self.assertFalse(self.vendor.exists())

    def test_content_hash_mismatch_preserves_previous_install(self):
        source = self.fixture()
        self.manifest(source)
        self.invoke()
        stamp = (self.vendor / ".vendor-stamp.json").read_bytes()
        source["content_sha256"] = "0" * 64
        self.manifest(source)
        self.assertIn("content SHA-256 mismatch", self.invoke(expected=1)["error"])
        self.assertEqual((self.vendor / ".vendor-stamp.json").read_bytes(), stamp)
        self.assertEqual((self.dest / "file.c").read_bytes(), FILES["upstream/file.c"])

    def test_replacements(self):
        source = self.fixture()
        source["replacements"] = [{"file": "file.c", "old": "original", "new": "patched", "count": 1}]
        source["content_sha256"] = content_hash({"file.c": b"patched\n"})
        self.manifest(source)
        self.invoke()
        self.assertEqual((self.dest / "file.c").read_bytes(), b"patched\n")
        source["replacements"][0]["count"] = 2
        self.manifest(source)
        self.assertIn("replacement count 1, expected 2", self.invoke(expected=1)["error"])

    def test_idempotent_and_verify_without_archive(self):
        self.manifest(self.fixture())
        self.invoke()
        self.archive.unlink()
        self.assertEqual(self.invoke()["status"], "up to date")
        self.assertEqual(self.invoke("--verify-only")["status"], "verified")
        self.invoke("--force", expected=1)
        (self.dest / "file.c").unlink()
        self.invoke(expected=1)

    def test_reject_archive_traversal(self):
        self.manifest(self.fixture(files={**FILES, "../escaped.c": b"invalid"}))
        self.assertIn("unsafe relative path", self.invoke(expected=1)["error"])
        self.assertFalse(self.vendor.exists())

    def test_reject_archive_symlink(self):
        source = self.fixture("tar.gz")
        with tarfile.open(self.archive, "w:gz") as archive:
            link = tarfile.TarInfo("upstream/file.c")
            link.type = tarfile.SYMTYPE
            link.linkname = "../../outside"
            archive.addfile(link)
        source.pop("archive_sha256")
        self.manifest(source)
        self.assertIn("non-regular archive member", self.invoke(expected=1)["error"])

    def test_clean(self):
        self.manifest(self.fixture())
        self.invoke()
        for directory in ("build", ".zeo-cache"):
            (self.cwd / directory).mkdir()
        self.assertEqual(self.invoke("--clean")["status"], "cleaned")
        for path in (self.vendor, self.cwd / "build", self.cwd / ".zeo-cache"):
            self.assertFalse(path.exists())
        self.assertTrue((self.cwd / "vendor.json").is_file())


if __name__ == "__main__":
    unittest.main()
