"""Regression checks for the indexed replay boundary and corpus CLI adapter."""

from importlib import import_module
from pathlib import Path
import tempfile
import unittest


replay = import_module("qualify-bootstrap-snapshot")


class QualificationTests(unittest.TestCase):
    def test_archive_digest_is_checked_before_extraction(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            source = root / "source"
            source.mkdir()
            (source / "support.h").write_bytes(b"/* runtime */\n")
            archive = root / "input.tar"
            replay.snapshot.archive(source, archive)
            output = root / "output"
            with self.assertRaisesRegex(SystemExit, "Archive SHA-256 mismatch: input.tar"):
                replay.unpack_verified(archive, "0" * 64, output)
            self.assertFalse(output.exists())
            replay.unpack_verified(archive, replay.digest(archive), output)
            self.assertEqual(replay.snapshot.inventory(output), replay.snapshot.inventory(source))

    def test_emit_adapter_preserves_package_flags_and_diagnostics(self):
        output = Path("out")
        runtime = Path("runtime")
        args = ["emit-c", "package.toml", "-o", "out/unit.c", "--target", "probe", "--locked",
                "--package-cache", "../packages", "--float-mode", "strict", "--runtime-checks", "on",
                "--diagnostic-format=json", "--cache-dir", "../cache/probe"]
        self.assertEqual(replay.development_args(args, output, runtime), [
            "emit-c", "package.toml", "out", "--runtime-checks", "on", "--float-mode", "strict",
            "--target", "probe", "--locked", "--package-cache", "../packages", "--diagnostic-format=json",
        ])

    def test_native_adapter_uses_archived_support_and_retains_negative_oracle(self):
        args = ["build", "bad.zeo", "-o", "out/app", "--diagnostic-format=json", "--cache-dir", "cache"]
        self.assertEqual(replay.development_args(args, Path("out"), Path("runtime")), [
            "build", "bad.zeo", "-o", "out/app", "--runtime-root", "runtime", "--no-cache",
            "--diagnostic-format=json",
        ])


if __name__ == "__main__":
    unittest.main()
