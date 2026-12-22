"""Exercise POSIX native test capture after the child has been reaped."""

import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/native-bootstrap/native/test_capture_posix.c"


@unittest.skipUnless(sys.platform.startswith("linux") or sys.platform == "darwin", "POSIX test adapter")
class CaptureTests(unittest.TestCase):
    def test_interrupted_final_drain_keeps_both_tails(self):
        compiler = shlex.split(os.environ.get("CC", "cc"))
        strip = "-Wl,-dead_strip" if sys.platform == "darwin" else "-Wl,--gc-sections"
        with tempfile.TemporaryDirectory(prefix="zeo-capture-") as scratch:
            work = Path(scratch)
            image = work / "test_capture"
            subprocess.run([*compiler, "-std=c17", "-ffunction-sections", strip,
                            "-I", ROOT / "compiler/src/native", FIXTURE, "-o", image],
                           cwd=work, check=True, timeout=30)
            subprocess.run([image], cwd=work, check=True, timeout=10)


if __name__ == "__main__":
    unittest.main()
