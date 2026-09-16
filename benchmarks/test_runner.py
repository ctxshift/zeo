import sys
import tempfile
import unittest
from pathlib import Path

import run


class RunnerTests(unittest.TestCase):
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
