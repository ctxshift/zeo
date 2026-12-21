"""Regression checks for the indexed replay boundary and corpus CLI adapter."""

from importlib import import_module
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch


replay = import_module("qualify-bootstrap-snapshot")


class QualificationTests(unittest.TestCase):
    def test_matching_failures_do_not_qualify_for_release(self):
        with self.assertRaisesRegex(SystemExit, "Full corpus failed"):
            replay.require_parity(["valid-tests"], bootstrap_only=False)
        replay.require_parity(["valid-tests"], bootstrap_only=True)
        replay.require_parity([], bootstrap_only=False)

    def test_shim_target_change_is_visible(self):
        with tempfile.TemporaryDirectory() as scratch:
            launcher = Path(scratch) / "tool.exe"
            launcher.write_bytes(b"launcher")
            target = launcher.with_name("target.exe")
            launcher.with_suffix(".shim").write_text(f'path = "{target}"\n', encoding="utf-8")
            target.write_bytes(b"original")
            original = replay.tool_identity(launcher)
            target.write_bytes(b"replacement")
            self.assertNotEqual(original, replay.tool_identity(launcher))

    def test_fallback_command_shim(self):
        with patch.object(replay.shutil, "which", side_effect=lambda name, path: "zeo.cmd" if name == "zeo" else None):
            with self.assertRaisesRegex(SystemExit, "Fallback tool.*zeo"):
                replay.check_tool_path("tools")

    def test_required_fixture_paths(self):
        with tempfile.TemporaryDirectory() as scratch:
            with patch.object(sys, "path", [str(replay.ROOT / "benchmarks"), *sys.path]):
                corpus = import_module("compiler_differential")
            inputs = corpus.prepare_fixtures(Path(scratch) / "fixtures")
            replay.check_fixture_paths(inputs)
            del inputs["probe"]["reject/missing_module.zeo"]
            with self.assertRaisesRegex(SystemExit, "missing_module"):
                replay.check_fixture_paths(inputs)

    def test_abnormal_compiler_exit(self):
        for code in (None, -11, 101, 3221225477):
            self.assertTrue(replay.abnormal_exit("missing_module-check", code))
        self.assertFalse(replay.abnormal_exit("missing_module-check", 1))
        self.assertFalse(replay.abnormal_exit("trap-debug-run", 101))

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

    def test_emission_metadata_maps_roots_and_preserves_flags(self):
        with tempfile.TemporaryDirectory() as scratch:
            def record(name, profile):
                root = Path(scratch) / name / "snapshot"
                output = Path(scratch) / name / "output"
                receipt = output / "evidence/emit-c.json"
                receipt.parent.mkdir(parents=True)
                receipt.write_text(json.dumps({
                    "command": [str(root / "producer"), "emit-c", "compiler/package.toml",
                                str(output / "generated-c"), "--profile", profile,
                                "--locked", "--package-cache", str(root / "packages")],
                    "cwd": str(root / "source"), "exit": 0,
                }), encoding="utf-8")
                return replay.emission_metadata(output, root, "manifest-digest")

            first = record("first", "iteration")
            self.assertEqual(first, record("second", "iteration"))
            self.assertNotEqual(first, record("third", "shipping"))
            self.assertNotIn(scratch, json.dumps(first))

    def test_artifact_comparison_rejects_missing_extra_and_altered(self):
        reference = {"generated-c/zeo_unit_0.c": "c", "generated-c/zeo_program.h": "h", "emission.json": "meta"}
        for candidate, mismatch in (
            ({**reference, "generated-c/extra.c": "extra"}, "extra.c"),
            ({key: value for key, value in reference.items() if key != "generated-c/zeo_unit_0.c"}, "zeo_unit_0.c"),
            ({**reference, "generated-c/zeo_program.h": "changed"}, "zeo_program.h"),
            ({**reference, "emission.json": "changed"}, "emission.json"),
        ):
            with self.subTest(mismatch=mismatch), self.assertRaisesRegex(SystemExit, mismatch):
                replay.compare_artifacts(reference, candidate)
        replay.compare_artifacts(reference, dict(reversed(list(reference.items()))))

    def test_mismatch_controls_use_real_files_and_restore_control_copy(self):
        with tempfile.TemporaryDirectory() as scratch:
            out = Path(scratch)
            source = out / "stage"
            generated = source / "generated-c"
            generated.mkdir(parents=True)
            (generated / "zeo_program.h").write_bytes(b"header\n")
            (source / "emission.json").write_bytes(b"{}\n")
            reference = replay.snapshot.inventory(source)
            result = replay.mismatch_controls(source, reference, out)
            self.assertEqual(set(result), {"generated-c/zeo_program.h", "emission.json"})
            self.assertEqual(replay.snapshot.inventory(source), reference)
            self.assertEqual(replay.snapshot.inventory(out / "mismatch-control"), reference)


if __name__ == "__main__":
    unittest.main()
