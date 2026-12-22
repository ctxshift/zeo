import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from c_emission_replay import SEED_REVISION
from self_build_cost import known_seed_limit, measure_build, native_activity, valid_build_info, verified_windows_reuse, verify_image


class SelfBuildCostTests(unittest.TestCase):
    def test_expected_seed_limit_requires_exact_rejection_and_no_artifact(self):
        with TemporaryDirectory() as work:
            source = Path(work) / "source"
            source.mkdir()
            failing = source / "cursor.zeo"
            failing.write_bytes(b"fn next() { }\n")
            image = Path(work) / "seed"
            primary = {"path": str(failing), "byte_start": 12, "byte_end": 13,
                       "line": 1, "column": 13, "end_line": 1, "end_column": 14}
            diagnostic = {"code": "E0001", "severity": "error", "primary": primary,
                          "message": "generic specialization limit exceeded (256)"}

            def envelope(*diagnostics):
                return json.dumps({"diagnostics": diagnostics}).encode()

            def sample(stderr, stdout=b"", **result):
                with patch("self_build_cost.capture", return_value=({"exit": 1, **result}, stdout, stderr)):
                    return measure_build("seed", ("build",), source, image, Path(work) / "receipt", 1)

            raw = envelope(diagnostic)
            expected = sample(raw)
            self.assertTrue(known_seed_limit(expected, image, SEED_REVISION))
            self.assertEqual(expected["failure_diagnostic"], diagnostic)
            for field in ("line", "column", "end_line", "end_column"):
                for value in (float(primary[field]), True):
                    with self.subTest(field=field, value=value):
                        failure = sample(envelope({**diagnostic, "primary": {**primary, field: value}}))
                        self.assertFalse(known_seed_limit(failure, image, SEED_REVISION))
            for value in (float("nan"), float("inf"), float("-inf")):
                with self.subTest(value=value):
                    failure = sample(envelope({**diagnostic, "extra": value}))
                    self.assertFalse(known_seed_limit(failure, image, SEED_REVISION))
            self.assertFalse(known_seed_limit(expected, image, "0" * 40))
            for failure in (
                sample(raw, exit=-15), sample(raw, exit=None), sample(raw, timeout_seconds=1),
                sample(raw, stdout=b"fatal on stdout"), sample(raw + b"\nfatal on stderr"),
                sample(b"wrapper error: " + raw), sample(raw[:-2]), sample(raw + raw),
                sample(envelope(diagnostic, {**diagnostic, "message": "second error"})),
                sample(envelope({**diagnostic, "message": "wrapper: " + diagnostic["message"]})),
                sample(envelope({**diagnostic, "code": "E9999"})),
                sample(envelope({**diagnostic, "primary": {**primary, "byte_end": 10000}})),
                sample(envelope({**diagnostic, "primary": {**primary, "column": 2}})),
                sample(envelope({**diagnostic, "primary": None})),
            ):
                self.assertFalse(known_seed_limit(failure, image, SEED_REVISION), failure)
            image.write_bytes(b"unexpected output")
            self.assertFalse(known_seed_limit(expected, image, SEED_REVISION))

    def test_build_info_cannot_be_an_empty_success(self):
        result = {"exit": 0}
        self.assertFalse(valid_build_info(result, b"", self_hosted=True))
        self.assertFalse(valid_build_info(result, b"zeo 0.3.5", self_hosted=False))
        self.assertTrue(valid_build_info(result, b"manifest parser: compiled Zeo\n", self_hosted=True))
        reference = b"zeo 0.3.5\nmanifest parser: 452e11b0f18d\nlanguage surface: 0544dd7c6fb5\n"
        self.assertTrue(valid_build_info(result, reference, self_hosted=False))
        self.assertFalse(valid_build_info({"exit": -15}, reference, self_hosted=False))

    def test_fake_compiler_that_copies_a_zero_exit_program_fails_the_live_oracle(self):
        with TemporaryDirectory() as work:
            root = Path(work)
            image = root / "compiler"
            image.write_bytes(b"placeholder")
            receipt = root / "receipt"
            receipt.mkdir()

            def fake_capture(command, *_args):
                if command[1:] == ("--build-info",):
                    return {"exit": 0}, b"manifest parser: compiled Zeo\n", b""
                if "build" in command:
                    command[command.index("-o") + 1].write_bytes(b"placeholder")
                return {"exit": 0}, b"", b""

            with patch("self_build_cost.capture", side_effect=fake_capture) as capture:
                self.assertFalse(verify_image(image, root, receipt, 1))
                self.assertEqual(capture.call_count, 3)

    def test_unstructured_rejection_does_not_pass_image_smoke(self):
        with TemporaryDirectory() as work:
            root = Path(work)
            image = root / "compiler"
            image.write_bytes(b"placeholder")
            receipt = root / "receipt"
            receipt.mkdir()

            def fake_capture(command, *_args):
                if command[1:] == ("--build-info",):
                    return {"exit": 0}, b"manifest parser: compiled Zeo\n", b""
                if len(command) == 1:
                    return {"exit": 42}, b"", b""
                if command[2].name == "positive.zeo":
                    command[command.index("-o") + 1].write_bytes(b"placeholder")
                    return {"exit": 0}, b"", b""
                return {"exit": 1}, b"", b"compiler unavailable"

            with patch("self_build_cost.capture", side_effect=fake_capture):
                self.assertFalse(verify_image(image, root, receipt, 1))

    def test_windows_reuse_requires_exact_unique_unit_sets(self):
        clean = native_activity(b"native compile a.c\nnative compile b.c\n", True)
        warm = native_activity(b"native cache hit b.c\nnative cache hit a.c\n", True)
        self.assertTrue(verified_windows_reuse(clean, warm))
        for faulty in (
            b"native cache hit a.c\nnative cache hit a.c\n",
            b"native cache hit b.c\nnative cache hit c.c\n",
            b"native cache hit a.c\nnative cache hit b.c\nnative compile c.c\n",
        ):
            self.assertFalse(verified_windows_reuse(clean, native_activity(faulty, True)))
        duplicate = native_activity(b"native compile a.c\nnative compile a.c\n", True)
        duplicate_hits = native_activity(b"native cache hit a.c\nnative cache hit a.c\n", True)
        self.assertFalse(verified_windows_reuse(duplicate, duplicate_hits))

    def test_posix_counters_are_unavailable(self):
        self.assertEqual(native_activity(b"native POSIX build: compiling without an object cache", False),
                         {"cache_hits": None, "native_compiles": None})


if __name__ == "__main__":
    unittest.main()
