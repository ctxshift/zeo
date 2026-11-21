import json
import os
from pathlib import Path
import unittest

import report_paths


class PortableReports(unittest.TestCase):
    def test_nested_commands_keys_and_measurements(self):
        checkout = Path(__file__).resolve().parents[1]
        source = str(checkout / "examples" / "main.zeo")
        tool = str(Path.home() / "tools" / "cc")
        report = {"command": [tool, source], "sources": {source: 42}, "seconds": 1.25}
        saved = json.loads(report_paths.dumps(report))
        self.assertEqual(saved["command"][0].replace(os.sep, "/"), "<home>/tools/cc")
        self.assertEqual(saved["command"][1].replace(os.sep, "/"), "<repo>/examples/main.zeo")
        self.assertEqual(saved["sources"], {saved["command"][1]: 42})
        self.assertEqual(saved["seconds"], report["seconds"])
        self.assertEqual(report["command"], [tool, source])
