import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from pathlib import Path

import run
import generate
import runtime
import acceptance
import corpus


class RunnerTests(unittest.TestCase):
    def test_budget_evaluation_does_not_hide_a_workload_regression(self):
        frozen = {"method": {"build_samples": 3, "runtime_samples": 5, "private_edit_budget_seconds": 2,
                              "runtime_ratio_budget": 1.05}, "workloads": {
            name: {"parameters": {"variant": 0}, "weight": 0.5} for name in ["fast", "slow"]}}
        reports = {}
        for name, ratio in [("fast", 0.5), ("slow", 1.1)]:
            reports[name] = {"cold": {"iteration": {}},
                             "warm": [{"scenario": "private", "edit_to_launch_seconds": 1} for _ in range(3)],
                             "runtime": [{"profile": profile, "variant": 0, "observation": {"runtime_seconds": value}}
                                         for profile, value in [("iteration", ratio), ("shipping", 1)] for _ in range(5)]}
        result = acceptance.evaluate(frozen, reports)
        self.assertLess(result["aggregate_runtime_ratio"], 1)
        self.assertFalse(result["accepted"])
        reports["slow"]["runtime"].pop()
        self.assertIsNone(acceptance.evaluate(frozen, reports)["aggregate_runtime_ratio"])

    def test_failed_baseline_never_creates_warm_or_runtime_samples(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            generate.generate("parser", root / "fixture", 1, 1)
            method = {"profiles": ["debug", "iteration", "shipping"], "build_timeout_seconds": 1,
                      "runtime_timeout_seconds": 1, "runtime_samples": 5, "seed": 7}
            with patch.object(runtime, "native_object", return_value=([], {"exit": 0})), \
                 patch.object(run, "build", return_value={"exit": None, "timeout": True}) as build:
                report = acceptance.measure_workload(Path("unused"), root / "fixture", root / "work",
                                                      {"variant": 0, "rounds": 1}, method)
            self.assertEqual(build.call_count, 3)
            self.assertEqual(report["warm"], [])
            self.assertEqual(report["runtime"], [])
            self.assertIn("warm_unavailable", report)

    def test_freeze_verification_rejects_changed_source(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "compiler"
            compiler.write_bytes(b"compiler identity")
            with patch.object(corpus, "WORKLOADS", {"parser": {"modules": 1, "size": 1, "rounds": 1, "variant": 0}}):
                frozen = corpus.freeze(root / "corpus", compiler)
                corpus.verify(frozen, root / "corpus", compiler)
                extra = root / "corpus/parser/baseline.c"
                extra.write_text("int changed_input;\n")
                with self.assertRaisesRegex(ValueError, "auxiliary source changed"):
                    corpus.verify(frozen, root / "corpus", compiler)
                extra.unlink()
                path = root / "corpus/parser/part0/run.zeo"
                path.write_text(path.read_text() + "\n")
                with self.assertRaisesRegex(ValueError, "source changed"):
                    corpus.verify(frozen, root / "corpus", compiler)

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

    def test_compiler_accepts_generated_workloads_and_edits(self):
        binary = "zeo.exe" if os.name == "nt" else "zeo"
        compiler = (run.ROOT.parent / "target/debug" / binary).resolve()
        if not compiler.is_file():
            self.skipTest("build the local debug compiler to check generated Zeo")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in corpus.WORKLOADS:
                source = root / name
                spec = generate.generate(name, source, 2, 4)
                for case in ["cold", *spec["edits"]]:
                    with self.subTest(workload=name, case=case):
                        trial = root / f"{name}-{case}"
                        shutil.copytree(source, trial)
                        run.apply_edits(trial, spec.get("baseline_edits", {}).get(case, []))
                        run.apply_edits(trial, spec["edits"].get(case, []))
                        result = subprocess.run([compiler, "check", trial], capture_output=True, text=True)
                        expected = spec.get("expected_errors", {}).get(case)
                        if expected:
                            self.assertNotEqual(result.returncode, 0)
                            self.assertIn(expected, result.stderr)
                        else:
                            self.assertEqual(result.returncode, 0, result.stderr)

    def test_container_oracles_distinguish_byte_order_and_dispatch(self):
        spec = {"name": "containers", "modules": 1, "size": 1}
        for variant in range(4):
            self.assertEqual(runtime.oracle(spec, 7, 1, variant), 8)
        # Encoded 7 and 8 each have three trailing zero bytes; the slot returns both.
        self.assertEqual(runtime.oracle(spec, 7, 1, 4), (7 + 8) * 31**3)

    def test_build_runner_selects_the_requested_native_variant(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = root / "fixture"
            generate.generate("containers", fixture, 1, 1)
            expected = runtime.oracle({"name": "containers", "modules": 1, "size": 1}, 7, 1, 4)
            with patch.object(runtime, "native_object", return_value=([], {"exit": 0})), \
                 patch.object(run, "build", return_value={"exit": 0}), \
                 patch.object(run, "command", return_value={"exit": 42}) as command:
                records = run.measure(Path("unused"), fixture, root / "work", ["iteration"],
                                      1, 1, ["unchanged"], variant=4)
            self.assertNotIn("failure", records[0])
            environment = command.call_args.kwargs["env"]
            self.assertEqual(environment["ZEO_BENCH_VARIANT"], "4")
            self.assertEqual(environment["ZEO_BENCH_EXPECTED"], str(expected))

    def test_build_runner_can_disable_timing_records(self):
        with patch.object(run, "command", return_value={"exit": 0, "stderr": ""}) as command:
            run.build(Path("compiler"), Path("source"), Path("image"), Path("cache"),
                      "iteration", 1, timings=False)
        self.assertNotIn("--timings", command.call_args.args[0])

    def test_build_runner_can_prime_with_a_distinct_compiler(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = root / "fixture"
            generate.generate("parser", fixture, 1, 1)
            measured, prime = root / "measured", root / "prime"
            measured.write_bytes(b"measured")
            prime.write_bytes(b"prime")
            with patch.object(runtime, "native_object", return_value=([], {"exit": 0})), \
                 patch.object(run, "build", return_value={"exit": 0}) as build, \
                 patch.object(run, "command", return_value={"exit": 42}):
                records = run.measure(measured, fixture, root / "work", ["iteration"],
                                      1, 1, ["unchanged"], prime_compiler=prime)
            self.assertNotIn("failure", records[0])
            self.assertEqual(build.call_args_list[0].args[0], prime)
            self.assertEqual(build.call_args_list[1].args[0], measured)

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
