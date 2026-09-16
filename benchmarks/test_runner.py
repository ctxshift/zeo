import sys
import tempfile
import unittest
from unittest.mock import patch
from pathlib import Path

import run
import generate
import runtime


class RunnerTests(unittest.TestCase):
    def test_vm_oracle_and_program_length(self):
        import vm
        program = vm.instructions(1, 2)
        self.assertEqual(sum(map(len, program)), 33)
        self.assertEqual(len(program), 20)
        spec = {"name": "vm", "modules": 2, "size": 1}
        self.assertEqual(runtime.oracle(spec, 7, 1), (7 * 3 + 1) + ((7 + 1) * 5 + 8))

    def test_services_oracle_and_rejected_edit_summary(self):
        spec = {"name": "services", "modules": 1, "size": 1}
        # One request: body error 8, ASCII response 186, release + shutdown 2,
        # and independent one-step jobs starting from 7 and 8.
        expected = runtime.signed(8 + 186 + 2 + (7 * 1664525 + 1013904223) + (8 * 1664525 + 1013904223))
        self.assertEqual(runtime.oracle(spec, 7, 1), expected)
        summary = run.summarize([{"profile": "iteration", "scenario": "permission", "expected_error": "thread-affine"}])
        self.assertEqual(summary["iteration/permission"]["diagnostics"], 1)
        self.assertIsNone(summary["iteration/permission"]["median_seconds"])

    def test_native_helper_failure_is_reported(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = root / "fixture"
            generate.generate("parser", fixture, 1, 1)
            with patch.dict("os.environ", {"CC": "zeo-missing-native-compiler"}):
                report = runtime.measure(Path("unused"), fixture, root / "output", ["iteration"], 1, 1, 7, 1)
                self.assertIn("failure", report["profiles"]["iteration"])
                records = run.measure(Path("unused"), fixture, root / "build", ["iteration"], 1, 1, ["cold"])
                self.assertIn("failure", records[0])

    def test_parser_generation_is_deterministic_and_oracle_is_independent(self):
        with tempfile.TemporaryDirectory() as directory:
            first, second = Path(directory) / "first", Path(directory) / "second"
            spec = generate.generate("parser", first, 2, 3)
            generate.generate("parser", second, 2, 3)
            self.assertEqual(run.source_scale(first), run.source_scale(second))
            self.assertEqual(runtime.oracle(spec, 7, 1), 143)
            self.assertEqual(runtime.oracle(spec, 7, 2), 288)

    def test_container_oracles_distinguish_byte_order_and_dispatch(self):
        spec = {"name": "containers", "modules": 1, "size": 1}
        for variant in range(4):
            self.assertEqual(runtime.oracle(spec, 7, 1, variant), 8)
        # Encoded 7 and 8 each have three trailing zero bytes; the slot returns both.
        self.assertEqual(runtime.oracle(spec, 7, 1, 4), (7 + 8) * 31**3)

    def test_launch_failure_is_a_record(self):
        result = run.command(["zeo-benchmark-nonexistent-command"])
        self.assertIsNone(result["exit"])
        self.assertIn("launch_error", result)

    def test_timeout_is_a_failure(self):
        result = run.command([sys.executable, "-c", "import time; time.sleep(10)"], timeout=0.05)
        self.assertIsNone(result["exit"])
        self.assertTrue(result["timeout"])

    def test_content_changes_and_native_objects_are_recorded(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ["unit.c", "unit.obj", "unit.o"]:
                (root / name).write_bytes(b"before")
            before = run.inventory(root)
            (root / "unit.c").write_bytes(b"after")
            after = run.inventory(root)
            self.assertEqual(len(before), 3)
            self.assertNotEqual(before["unit.c"], after["unit.c"])
            self.assertEqual(before["unit.obj"], after["unit.obj"])


if __name__ == "__main__":
    unittest.main()
