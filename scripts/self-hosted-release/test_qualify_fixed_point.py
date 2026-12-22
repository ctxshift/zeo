import importlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

gate = importlib.import_module("qualify-fixed-point")


class FixedPointTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def test_generated_inventory_binds_every_byte(self):
        generated = self.root / "generated"
        generated.mkdir()
        for name in ("zeo_entry.c", "zeo_program.h", "zeo_unit_0.c"):
            (generated / name).write_bytes(b"original\n")
        inventory = self.root / "stage2-c.sha256"
        files = gate.generated_files(generated)
        inventory.write_text("".join(f"{item['sha256']}  {name}\n" for name, item in files.items()),
                             encoding="utf-8")
        self.assertEqual(gate.stage_inventory(inventory, files), gate.digest(inventory))
        (generated / "zeo_program.h").write_bytes(b"other\n")
        with self.assertRaisesRegex(ValueError, "inventory does not match"):
            gate.stage_inventory(inventory, gate.generated_files(generated))
        (generated / "extra").mkdir()
        with self.assertRaisesRegex(ValueError, "Unexpected generated C inputs"):
            gate.generated_files(generated)

    def test_emission_commands_require_two_distinct_producer_paths(self):
        build = self.root / "original" / "build"
        stdout = self.root / "install.stdout"
        lines = []
        for stage in range(3):
            argv = [str(build / f"stage{stage}/bin" / gate.EXE), "emit-c",
                    str(build / "bundle/compiler/package.toml"), str(build / f"stage{stage + 1}-c"),
                    *gate.FLAGS, str(build / "bundle/packages")]
            lines.append("-- " + ";".join(argv))
        stdout.write_text("\n".join(lines), encoding="utf-8")
        commands = gate.emission_commands(stdout)
        self.assertEqual(commands[1], commands[2])
        lines[2] = lines[2].replace("stage2/bin".replace("/", gate.os.sep),
                                    "stage1/bin".replace("/", gate.os.sep), 1)
        stdout.write_text("\n".join(lines), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Stage 2 emission command"):
            gate.emission_commands(stdout)

    def test_independent_corruption_controls_identify_the_altered_path(self):
        original = self.root / "first"
        generated = original / "generated-c"
        generated.mkdir(parents=True)
        (generated / "zeo_unit_1.c").write_bytes(b"unit\n")
        (generated / "zeo_program.h").write_bytes(b"header\n")
        gate.corpus.save(original / gate.METADATA, {"argv": gate.FLAGS})
        candidate = self.root / "second"
        gate.shutil.copytree(original, candidate)
        evidence = self.root / "evidence"
        evidence.mkdir()
        checks = gate.controls(original, candidate, evidence)
        self.assertEqual({label: check["mismatches"] for label, check in checks.items()},
                         {"c-unit": ["generated-c/zeo_unit_1.c"], "header": ["generated-c/zeo_program.h"],
                          "metadata": ["emission.json"]})
        self.assertEqual(gate.mismatches(original, candidate), [])

    def test_lanes_reuse_the_cli_path_with_their_own_producer_bytes(self):
        output = self.root / "output"
        evidence = output / "evidence"
        evidence.mkdir(parents=True)
        payload = self.root / "payload"
        (payload / "source").mkdir(parents=True)
        (payload / "packages").mkdir()
        (payload / "distribution.json").write_bytes(b"{}")
        build = self.root / "build"
        receipt = {}
        for stage in ("stage1", "stage2"):
            producer = build / stage / "bin" / gate.EXE
            producer.parent.mkdir(parents=True)
            producer.write_text(stage, encoding="utf-8")
            receipt[f"{stage}_sha256"] = gate.digest(producer)
        report = {"packages": {}, "stages": {"stage1": {}, "stage2": {}}}
        invocations = []

        def replay(compiler, directory, name, fixtures, inputs, packages, timeout):
            invocations.append((compiler, directory, gate.digest(compiler)))
            result = gate.corpus.Observation(0, "", "", {})
            return {"sample": result}, [], {"sample": None}

        with patch.object(gate.corpus, "capture", return_value=({"exit": 0}, b"", b"")), \
                patch.object(gate.corpus, "replay", side_effect=replay):
            gate.run_lanes(output, evidence, build, payload, receipt, report, 1)
        cli = output / "tool/bin" / gate.EXE
        self.assertEqual(invocations, [(cli, output, receipt["stage1_sha256"]),
                                       (cli, output, receipt["stage2_sha256"])])
        self.assertEqual(report["corpus"]["mismatches"], {})

    def test_producer_differences_preserve_strict_proof_bytes(self):
        evidence = self.root / "evidence"
        receipt = {"stage1_sha256": "1" * 64, "stage2_sha256": "2" * 64}
        observations = {}
        for stage, digest in (("stage1", receipt["stage1_sha256"]), ("stage2", receipt["stage2_sha256"])):
            results = {}
            for name in gate.PROOF_CASES:
                output = evidence / f"{stage}-corpus/outputs" / name
                (output / "proof").mkdir(parents=True)
                manifest = {gate.PRODUCER: digest, "laws": []}
                gate.corpus.save(output / gate.MANIFEST, manifest)
                gate.corpus.save(output / gate.REPORT, {
                    "state": "exported", gate.PRODUCER: digest, "inputs": manifest,
                    "manifest_sha256": gate.digest(output / gate.MANIFEST),
                })
                (output / "proof/Obligations.lean").write_bytes(b"theorem example : True := trivial\n")
                files = gate.corpus.inventory(output)
                results[name] = gate.corpus.Observation(
                    0, "", "", files, gate.corpus.proof_payload(output, files, digest))
            observations[stage] = results, {name: "proof" for name in results}
        summary = {}
        gate.compare_lanes(observations, evidence, receipt, summary)
        self.assertEqual(summary["raw_corpus"]["mismatches"], {name: ["files"] for name in gate.PROOF_CASES})
        self.assertEqual(summary["corpus"]["mismatches"], {})
        self.assertEqual(summary["proof_errors"], {})
        self.assertEqual(set(summary["proof_controls"]), gate.PROOF_CASES)
        for checks in summary["proof_controls"].values():
            self.assertEqual(set(checks), set(gate.PROOF_CONTROLS))
            self.assertTrue(all(check["rejected"] for check in checks.values()), checks)

    def test_acceptance_requires_each_full_oracle_pass_and_every_control(self):
        lane = {"observations": 52, "corpus_failures": []}
        report = {
            "stages": {"stage1": dict(lane), "stage2": dict(lane)},
            "corpus": {"artifact_kinds_match": True, "mismatches": {}},
            "emission_mismatches": [],
            "proof_errors": {},
            "proof_controls": {name: {label: {"rejected": True} for label in gate.PROOF_CONTROLS}
                               for name in gate.PROOF_CASES},
            "corruption_controls": {label: {"rejected": True} for label in ("c-unit", "header", "metadata")},
        }
        self.assertTrue(gate.accepted(report))
        report["stages"]["stage1"]["corpus_failures"] = ["oracle error"]
        self.assertFalse(gate.accepted(report))
        report["stages"]["stage1"] = dict(lane)
        report["stages"]["stage2"]["observations"] = 51
        self.assertFalse(gate.accepted(report))
        report["stages"]["stage2"] = dict(lane)
        report["corruption_controls"]["metadata"]["rejected"] = False
        self.assertFalse(gate.accepted(report))


if __name__ == "__main__":
    unittest.main()
