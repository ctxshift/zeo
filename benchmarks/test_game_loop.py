import json
from pathlib import Path
import tempfile
import unittest

import game_loop
import report_paths


class GameLoopTests(unittest.TestCase):
    def test_fixture_generation_and_edits(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fake_lib = root / "vendor_math.lib"
            fake_lib.write_bytes(b"fake-static-lib")
            vendor = {
                "path": fake_lib,
                "rel_asset": "src/native/windows/vendor_math.lib",
                "manifest_section": '[native-assets.windows-x64]\nlink-inputs = ["src/native/windows/vendor_math.lib"]',
                "sha256": "abc",
                "source_sha256": "def",
            }
            pkg = root / "pkg"
            game_loop.fixture(pkg, modules=4, entities=4, frames=10, vendor_info=vendor)
            manifest = (pkg / "package.toml").read_text(encoding="utf-8")
            self.assertIn("[cpp]", manifest)
            self.assertIn("[native-assets.windows-x64]", manifest)
            self.assertTrue((pkg / "src/sim0/update.zeo").is_file())
            self.assertTrue((pkg / "src/sim3/update.zeo").is_file())
            self.assertTrue((pkg / "src/math/vec3.zeo").is_file())
            self.assertTrue((pkg / "src/ecs/storage.zeo").is_file())
            self.assertTrue((pkg / "src/bridge/physics.zeo").is_file())
            before_main = (pkg / "src/app/main.zeo").read_text(encoding="utf-8")
            game_loop.apply_edit(pkg, "private", 4, 4, 10)
            self.assertIn("0.0005 + 0.0005", (pkg / "src/sim0/update.zeo").read_text(encoding="utf-8"))
            self.assertEqual((pkg / "src/app/main.zeo").read_text(encoding="utf-8"), before_main)
            game_loop.apply_edit(pkg, "signature", 4, 4, 10)
            self.assertIn("extra_drag: f32", (pkg / "src/sim0/update.zeo").read_text(encoding="utf-8"))
            self.assertIn(", 0.0);", (pkg / "src/app/main.zeo").read_text(encoding="utf-8"))

    def test_oracle_is_deterministic_and_portable(self):
        first = game_loop.oracle(4, 4, 10)
        second = game_loop.oracle(4, 4, 10)
        self.assertEqual(first, second)
        self.assertEqual(first["steps"], 40)
        self.assertGreater(first["energy"], 0.0)
        sample = {"compiler": str(Path.home() / "zeo.exe")}
        self.assertTrue(json.loads(report_paths.dumps(sample))["compiler"].startswith("<home>"))


if __name__ == "__main__":
    unittest.main()
