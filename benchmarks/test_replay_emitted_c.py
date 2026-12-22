import os
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from compiler_differential import corpus, file_inventory_sha256, inventory, parse_json, save
from replay_emitted_c import ARMS, PROGRAMS, compile_environment, save_report, sha256, verified_emissions


class EmittedReplayTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.steps = {step.fixture: step for step in corpus()
                      if step.name in {f"{case}-emit" for case in PROGRAMS}}
        self.report = {
            "compiler_sha256": {},
            "c_inventory_sha256": {},
            "comparisons": {
                "rust-repeat": {"mismatches": {}},
                "candidate-repeat": {"mismatches": {}},
                "candidate": {
                    "mismatches": {f"{case}-emit": ["files"] for case in PROGRAMS},
                    "c_layout_differences": [f"{case}-emit" for case in PROGRAMS],
                },
            },
        }
        for arm in ARMS:
            producer = self.root / f"{arm}.exe"
            producer.write_bytes(arm.encode())
            self.report["compiler_sha256"][arm] = sha256(producer)
            info = self.root / f"{arm}-info"
            info.mkdir()
            save(info / "command.json", {"command": [str(producer), "--build-info"], "exit": 0})
            for lane in (arm, f"{arm}-repeat"):
                inventories = self.report["c_inventory_sha256"].setdefault(lane, {})
                for case, step in self.steps.items():
                    output = self.root / lane / "outputs" / step.name
                    unit = output / "unit.c" / "unit.c"
                    unit.parent.mkdir(parents=True)
                    unit.write_text(f"/* {arm} */\nint main(void) {{ return 0; }}\n")
                    receipt = self.root / lane / "evidence" / step.name
                    receipt.mkdir(parents=True)
                    args = list(step.args)
                    args[2:2] = ("-o", f"../outputs/{step.name}/unit.c")
                    args.extend(("--cache-dir", f"../cache/{step.name}"))
                    save(receipt / "command.json", {
                        "command": [str(producer), *args],
                        "cwd": str(self.root / "active" / case),
                        "exit": 0,
                    })
                    files = inventory(output)
                    save(receipt / "files.json", files)
                    inventories[step.name] = file_inventory_sha256(files)
                    (receipt / "stdout").touch()
                    (receipt / "stderr").touch()

    def test_matching_producers_and_repeats(self):
        self.assertEqual(len(verified_emissions(self.root, self.report)), 4)

    def test_duplicated_lane_rejected(self):
        for suffix in ("", "-repeat"):
            shutil.copytree(self.root / f"candidate{suffix}", self.root / f"rust{suffix}", dirs_exist_ok=True)
        with self.assertRaisesRegex(ValueError, "Producer invocation"):
            verified_emissions(self.root, self.report)

    def test_swapped_lanes_rejected(self):
        prior = self.root / "prior"
        (self.root / "rust").rename(prior)
        (self.root / "candidate").rename(self.root / "rust")
        prior.rename(self.root / "candidate")
        with self.assertRaisesRegex(ValueError, "Producer invocation"):
            verified_emissions(self.root, self.report)

    def test_other_artifact_with_original_command_rejected(self):
        for suffix in ("", "-repeat"):
            for step in self.steps.values():
                rust = self.root / f"rust{suffix}"
                candidate = self.root / f"candidate{suffix}"
                shutil.copyfile(candidate / "outputs" / step.name / "unit.c" / "unit.c",
                                rust / "outputs" / step.name / "unit.c" / "unit.c")
                shutil.copyfile(candidate / "evidence" / step.name / "files.json",
                                rust / "evidence" / step.name / "files.json")
        with self.assertRaisesRegex(ValueError, "Emitted inventory digest changed"):
            verified_emissions(self.root, self.report)

    def test_two_sided_file_exchange_rejected(self):
        for suffix in ("", "-repeat"):
            for step in self.steps.values():
                for relative in (("outputs", step.name, "unit.c", "unit.c"),
                                 ("evidence", step.name, "files.json")):
                    rust = self.root.joinpath(f"rust{suffix}", *relative)
                    candidate = self.root.joinpath(f"candidate{suffix}", *relative)
                    first, second = rust.read_bytes(), candidate.read_bytes()
                    rust.write_bytes(second)
                    candidate.write_bytes(first)
        with self.assertRaisesRegex(ValueError, "Emitted inventory digest changed"):
            verified_emissions(self.root, self.report)

    def test_portable_summary_keeps_receipt_commands_raw(self):
        path = self.root / "summary.json"
        tool = Path.home() / "toolchain" / "cl.exe"
        save_report(path, {"link": {"path": str(tool)}})
        result = parse_json(path.read_bytes())
        self.assertEqual(result["link"]["path"].replace(os.sep, "/"), "<home>/toolchain/cl.exe")
        raw = parse_json((self.root / "rust-info" / "command.json").read_bytes())
        self.assertEqual(raw["command"][0], str(self.root / "rust.exe"))

    def test_malformed_inventory_map_rejected(self):
        self.report["c_inventory_sha256"] = {"rust": ["invalid"]}
        with self.assertRaisesRegex(ValueError, "Malformed emitted inventory receipt"):
            verified_emissions(self.root, self.report)

    def test_changed_producer_rejected(self):
        (self.root / "rust.exe").write_bytes(b"other executable")
        with self.assertRaisesRegex(ValueError, "Producer executable identity"):
            verified_emissions(self.root, self.report)

    def test_cl_environment_cannot_override_explicit_flags(self):
        with patch.dict(os.environ, {"Cl": "/fp:fast", "_cl_": "/fp:fast", "PATH": "tools"}, clear=True):
            self.assertEqual(compile_environment(), {"PATH": "tools"})


if __name__ == "__main__":
    unittest.main()
