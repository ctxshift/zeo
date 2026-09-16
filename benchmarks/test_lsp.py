"""Failure history must survive preflight errors and interrupted measurements."""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import lsp


class HistoryTests(unittest.TestCase):
    def test_missing_server_preserves_failure_report(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            argv = ["lsp.py", "--server", str(root / "missing"), "--output", str(root / "reports"),
                    "--notes", "missing executable fixture"]
            with patch("sys.argv", argv), contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit):
                lsp.main()
            report = json.loads(next((root / "reports").glob("*.json")).read_text())
            self.assertFalse(report["success"])
            self.assertIn("FileNotFoundError", report["error"])

    def test_failed_version_probes_preserve_separate_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            server = root / "server"
            server.write_bytes(b"fixture")
            output = root / "reports"
            argv = ["lsp.py", "--server", str(server), "--output", str(output),
                    "--notes", "failure fixture"]
            errors = [subprocess.CalledProcessError(1, "server"),
                      subprocess.TimeoutExpired("server", 10), KeyboardInterrupt()]
            for error in errors:
                with patch("sys.argv", argv), patch("lsp.subprocess.check_output", side_effect=error) as probe:
                    with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit):
                        lsp.main()
                    self.assertEqual(probe.call_args.kwargs["timeout"], 10)
            reports = [json.loads(p.read_text()) for p in output.glob("*.json")]
            self.assertEqual(len(reports), 3)
            self.assertTrue(all(not r["success"] and r["error"] for r in reports))

    def test_interrupt_retains_partial_sample(self):
        def interrupted_sample(server, source, functions, result):
            result["startup_ms"] = 12
            raise KeyboardInterrupt()

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            server = root / "server"
            server.write_bytes(b"fixture")
            argv = ["lsp.py", "--server", str(server), "--output", str(root / "reports"),
                    "--notes", "interrupted fixture"]
            with patch("sys.argv", argv), patch("lsp.subprocess.check_output", side_effect=["zeo-lsp fixture", "revision", b""]), patch("lsp.sample", side_effect=interrupted_sample):
                with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit):
                    lsp.main()
            report = json.loads(next((root / "reports").glob("*.json")).read_text())
            self.assertFalse(report["success"])
            self.assertEqual(report["samples"], [{"startup_ms": 12}])
            self.assertIn("KeyboardInterrupt", report["error"])


if __name__ == "__main__":
    unittest.main()
