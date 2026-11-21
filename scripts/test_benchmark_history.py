import copy
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest
from unittest import mock
from types import SimpleNamespace

import benchmark_history as history
import run_benchmark

INPUTS = {"fixture": {"fixture.json": "edits-one"}, "harness": {"run.py": "timing-one"}}

def report(seconds=1.0):
    return {"environment": {"compiler_sha256": "compiler-one", "platform": "test"},
            "scale": {"sha256": {"main.zeo": "source-one"}}, "method": "restarted build",
            "compiler_timings": "on", "variant": 0,
            "records": [{"profile": "iteration", "scenario": "private", "sample": 0,
                         "edit_to_launch_seconds": seconds}]}


class HistoryTests(unittest.TestCase):
    def test_imported_report_uses_portable_paths_before_hashing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / "history.jsonl"
            raw = report()
            raw["environment"]["compiler"] = str(Path.home() / "tools" / "zeo")
            source = root / "report.json"
            source.write_text(json.dumps(raw))
            history.record(source, history=log)
            entry = json.loads(log.read_text())
            archived = (root / entry["report"]).read_bytes()
            self.assertEqual(history.hashlib.sha256(archived).hexdigest(), entry["report_sha256"])
            self.assertTrue(json.loads(archived)["environment"]["compiler"].startswith("<home>"))
            self.assertEqual(json.loads(source.read_bytes()), raw)

    def assert_unverified_archive_keeps_evidence(self, root, archive_contents=None):
        log = root / "history.jsonl"
        archived = root / "reports" / "archived.json"
        archived.parent.mkdir()
        expected = json.dumps(report()).encode()
        if archive_contents is not None:
            archived.write_bytes(archive_contents)
        samples = [
            {"seconds": 1.0, "failure": None, "pointer": "/records/0"},
            {"seconds": None, "failure": "timed out", "pointer": "/records/1"},
        ]
        run = {
            "schema": 1, "recorded_utc": "2026-09-17T00:00:00+00:00",
            "measured_utc": "2026-09-17T00:00:00+00:00", "label": "historical",
            "report": "reports/archived.json", "report_sha256": history.hashlib.sha256(expected).hexdigest(),
            "partial": False, "compiler_revision": None,
            "observations": [{
                "comparison_key": "verified-same-key", "workload": "fixture",
                "profile": "iteration", "scenario": "private",
                "metric": "edit_to_launch_seconds", "samples": samples,
            }],
        }
        log.write_text(json.dumps(run) + "\n")
        before = log.read_bytes()

        current = history.current_observations(run, log)[0]
        self.assertEqual(current["prime_compiler_relationship"], "unverified")
        self.assertEqual(
            current["comparison_key"],
            history.relationship_key("verified-same-key", "unverified"),
        )
        self.assertNotEqual(
            current["comparison_key"],
            history.relationship_key("verified-same-key", "distinct"),
        )
        self.assertEqual(current["samples"], samples)

        history.render(log)
        rendered = log.with_suffix(".md").read_text()
        self.assertIn("1 / 2", rendered)
        self.assertEqual(log.read_bytes(), before)

    def test_missing_archive_uses_unverified_comparison_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assert_unverified_archive_keeps_evidence(Path(directory))

    def test_hash_mismatch_uses_unverified_comparison_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assert_unverified_archive_keeps_evidence(
                Path(directory), b"corrupt archived report")

    def test_unix_host_identity_keeps_hardware_but_ignores_free_memory(self):
        original = {"host": {"cpu": {"stdout": "cpu model", "seconds": 1},
                             "ram": "MemTotal: 100\nMemFree: 50"}}
        changed = copy.deepcopy(original)
        changed["host"]["ram"] = "MemTotal: 100\nMemFree: 20"
        changed["host"]["cpu"]["seconds"] = 2
        self.assertEqual(history.environment_key(original), history.environment_key(changed))
        changed["host"]["cpu"]["stdout"] = "different cpu"
        self.assertNotEqual(history.environment_key(original), history.environment_key(changed))

    def test_compiler_changes_compare_but_source_or_toolchain_changes_do_not(self):
        original = report()
        key = history.observations(original, INPUTS)[0]["comparison_key"]
        changed = copy.deepcopy(original)
        changed["environment"]["compiler_sha256"] = "compiler-two"
        self.assertEqual(key, history.observations(changed, INPUTS)[0]["comparison_key"])
        self.assertNotEqual(history.observations(original)[0]["comparison_key"], history.observations(changed)[0]["comparison_key"])
        changed["scale"]["sha256"]["main.zeo"] = "different-source"
        self.assertNotEqual(key, history.observations(changed, INPUTS)[0]["comparison_key"])
        changed = copy.deepcopy(original)
        changed["environment"]["native_version"] = {"stdout": "different compiler"}
        self.assertNotEqual(key, history.observations(changed, INPUTS)[0]["comparison_key"])
        changed_inputs = copy.deepcopy(INPUTS)
        changed_inputs["fixture"]["fixture.json"] = "different edit"
        self.assertNotEqual(key, history.observations(original, changed_inputs)[0]["comparison_key"])

    def test_prime_compiler_relationship_separates_comparison_series(self):
        same = report()
        same["environment"]["compiler"] = "compiler.exe"
        same["prime_compiler"] = {"path": "compiler.exe", "sha256": "compiler-one"}
        same_key = history.observations(same, INPUTS)[0]["comparison_key"]

        distinct = copy.deepcopy(same)
        distinct["prime_compiler"] = {"path": "prime.exe", "sha256": "compiler-zero"}
        distinct_key = history.observations(distinct, INPUTS)[0]["comparison_key"]
        self.assertNotEqual(same_key, distinct_key)

        later_revision = copy.deepcopy(distinct)
        later_revision["environment"].update({
            "compiler": "compiler-two.exe", "compiler_sha256": "compiler-two"})
        later_revision["prime_compiler"] = {
            "path": "prime-two.exe", "sha256": "compiler-three"}
        self.assertEqual(
            distinct_key,
            history.observations(later_revision, INPUTS)[0]["comparison_key"],
        )

    def test_build_options_separate_comparison_series(self):
        original = report()
        key = history.observations(original, INPUTS)[0]["comparison_key"]
        legacy = copy.deepcopy(original)
        legacy.pop("compiler_timings")
        legacy.pop("variant")
        self.assertEqual(key, history.observations(legacy, INPUTS)[0]["comparison_key"])
        changed = copy.deepcopy(original)
        changed["compiler_timings"] = "off"
        self.assertNotEqual(key, history.observations(changed, INPUTS)[0]["comparison_key"])
        changed = copy.deepcopy(original)
        changed["variant"] = 4
        self.assertNotEqual(key, history.observations(changed, INPUTS)[0]["comparison_key"])

    def test_wrapper_context_records_selected_build_options(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory)
            (fixture / "fixture.json").write_text(json.dumps({"name": "fixture"}))
            context = run_benchmark.input_context([
                "--fixture", str(fixture), "--variant", "4", "--timings", "off"])
        self.assertEqual(context["variant"], 4)
        self.assertEqual(context["compiler_timings"], "off")

    def test_preserves_regressions_failures_and_immutable_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / "history.jsonl"
            source = root / "report.json"
            source.write_text(json.dumps(report()))
            self.assertTrue(history.record(source, log, "baseline", context=INPUTS))
            self.assertFalse(history.record(source, log, "duplicate"))
            original = history.load_history(log)[0]
            original_bytes = (root / original["report"]).read_bytes()
            worse = report(2.0)
            worse["records"].append({"profile": "iteration", "scenario": "private", "failure": "timed out"})
            source.write_text(json.dumps(worse))
            self.assertTrue(history.record(source, log, "regression", context=INPUTS))
            self.assertEqual(original_bytes, (root / original["report"]).read_bytes())
            rows = history.load_history(log)
            self.assertEqual(len(rows), 2)
            self.assertEqual(rows[1]["observations"][0]["samples"][1]["failure"], "timed out")
            history.render(log)
            rendered = log.with_suffix(".md").read_text()
            self.assertIn("+100.0%", rendered)
            self.assertIn("1 / 2", rendered)
            self.assertIsNone(rows[0]["compiler_revision"])

    def test_render_reindexes_archived_reports_without_rewriting_history(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log, source = root / "history.jsonl", root / "report.json"
            same = report()
            same["environment"]["compiler"] = "compiler.exe"
            same["prime_compiler"] = {"path": "compiler.exe", "sha256": "compiler-one"}
            source.write_text(json.dumps(same))
            history.record(source, log, "same", context=INPUTS)
            distinct = copy.deepcopy(same)
            distinct["records"][0]["edit_to_launch_seconds"] = 2.0
            distinct["prime_compiler"] = {"path": "prime.exe", "sha256": "compiler-zero"}
            source.write_text(json.dumps(distinct))
            history.record(source, log, "distinct", context=INPUTS)

            rows = history.load_history(log)
            for row in rows:
                row["observations"][0]["comparison_key"] = "legacy-stale-key"
                row["observations"][0].pop("prime_compiler_relationship", None)
            log.write_text("".join(json.dumps(row) + "\n" for row in rows))
            before = log.read_bytes()

            history.render(log)

            self.assertEqual(before, log.read_bytes())
            self.assertEqual(log.with_suffix(".md").read_text().count("## build fixture"), 2)

    def test_writer_death_releases_lock_and_failed_publication_keeps_history(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source, log = root / "report.json", root / "history.jsonl"
            source.write_text(json.dumps(report()))
            script = "import sys; from pathlib import Path; from benchmark_history import locked; " \
                     "lock=locked(Path(sys.argv[1])); lock.__enter__(); print('locked',flush=True); sys.stdin.read()"
            process = subprocess.Popen([sys.executable, "-c", script, str(log)], cwd=Path(__file__).parent,
                                       stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            try:
                self.assertEqual(process.stdout.readline().strip(), "locked")
                with self.assertRaises(OSError):
                    history.record(source, log)
            finally:
                process.kill()
                process.wait(timeout=10)
                process.stdin.close()
                process.stdout.close()
            history.record(source, log)
            before = log.read_bytes()
            source.write_text(json.dumps(report(2)))
            original_replace = history.os.replace
            def interrupted_replace(src, dst):
                if dst == log:
                    raise OSError("interrupted history publication")
                return original_replace(src, dst)
            with mock.patch.object(history.os, "replace", side_effect=interrupted_replace):
                with self.assertRaises(OSError):
                    history.record(source, log)
            self.assertEqual(before, log.read_bytes())
            history.record(source, log)
            self.assertEqual(len(history.load_history(log)), 2)

    def test_rejects_invalid_timing_without_appending(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source, log = root / "report.json", root / "history.jsonl"
            source.write_text(json.dumps(report(-1)))
            with self.assertRaises(ValueError):
                history.record(source, log)
            self.assertFalse(log.exists())

    def test_incomplete_acceptance_needs_explicit_partial_label(self):
        data = {"frozen": {"workloads": {"missing": {}}}, "workloads": {}}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source, log = root / "report.json", root / "history.jsonl"
            source.write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError, "--partial"):
                history.record(source, log)
            self.assertFalse(log.exists())
            history.record(source, log, partial=True)
            self.assertTrue(history.load_history(log)[0]["partial"])

    def test_acceptance_retains_timeout_diagnostic_and_runtime_failures(self):
        data = {"frozen": {"workloads": {"parser": {
            "scale": {"sha256": {}}, "auxiliary_sha256": {}, "fixture_sha256": "fixture",
            "parameters": {"size": 10}}}, "input_sha256": {"run.py": "harness"},
            "method": {"runtime_checks": "on", "seed": 7, "build_timeout_seconds": 120,
                       "runtime_timeout_seconds": 60}}, "workloads": {"parser": {
            "cold": {"debug": {"build": {"exit": None, "seconds": 120}, "failure": "timeout"}},
            "warm": [{"profile": "iteration", "scenario": "invalid", "expected_error": "E1234",
                      "diagnostic_seconds": 0.1}],
            "runtime": [{"profile": "iteration", "variant": 0, "rounds": 100,
                         "observation": {"runtime_seconds": 2}, "failure": "bad oracle"}]}}}
        rows = history.observations(data)
        self.assertEqual([row["metric"] for row in rows], ["compiler_seconds", "diagnostic_seconds", "runtime_seconds"])
        self.assertEqual([row["samples"][0]["failure"] for row in rows], ["timeout", None, "bad oracle"])
        changed = copy.deepcopy(data)
        changed["frozen"]["method"]["runtime_checks"] = "off"
        self.assertNotEqual(rows[0]["comparison_key"], history.observations(changed)[0]["comparison_key"])

    def test_wrapper_archives_failed_run_and_preserves_exit_status(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "measurement"
            log = root / "history.jsonl"
            def launch(command, **kwargs):
                if command[0] == "git":
                    return SimpleNamespace(returncode=0, stdout="checkout-revision\n")
                output.mkdir()
                data = report(None)
                data["records"][0]["failure"] = "build timed out"
                (output / "report.json").write_text(json.dumps(data))
                return SimpleNamespace(returncode=1)
            original_record, original_render = history.record, history.render
            with mock.patch("sys.argv", ["run_benchmark.py", "--output", str(output)]), \
                 mock.patch.object(run_benchmark.subprocess, "run", side_effect=launch), \
                 mock.patch.object(history, "record", side_effect=lambda path, **kwargs: original_record(path, log, **kwargs)), \
                 mock.patch.object(history, "render", side_effect=lambda: original_render(log)):
                self.assertEqual(run_benchmark.main(), 1)
            entry = history.load_history(log)[0]
            self.assertEqual(entry["checkout_revision"], "checkout-revision")
            self.assertIsNone(entry["compiler_revision"])
            self.assertEqual(entry["observations"][0]["samples"][0]["failure"], "build timed out")
            self.assertIn("unavailable", log.with_suffix(".md").read_text())
            with mock.patch("sys.argv", ["run_benchmark.py", "--output=" + str(output)]), \
                 mock.patch.object(run_benchmark.subprocess, "run", return_value=SimpleNamespace(returncode=1, stdout="")), \
                 mock.patch.object(history, "record") as record_call:
                self.assertEqual(run_benchmark.main(), 1)
                record_call.assert_not_called()

    def test_wrapper_preserves_checkpoint_after_keyboard_interrupt(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            path = output / "report.json"
            def launch(command, **kwargs):
                if command[0] == "git":
                    return SimpleNamespace(returncode=0, stdout="checkout\n")
                path.write_text(json.dumps({"frozen": {"workloads": {"pending": {}}}, "workloads": {}}))
                raise KeyboardInterrupt
            with mock.patch("sys.argv", ["run_benchmark.py", "--acceptance", "--output", str(output)]), \
                 mock.patch.object(run_benchmark.subprocess, "run", side_effect=launch), \
                 mock.patch.object(history, "record") as record_call, \
                 mock.patch.object(history, "render"):
                self.assertEqual(run_benchmark.main(), 130)
                self.assertTrue(record_call.call_args.kwargs["partial"])

    def test_wrapper_retains_report_if_fixture_disappears(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            def launch(command, **kwargs):
                if command[0] == "git":
                    return SimpleNamespace(returncode=0, stdout="checkout\n")
                (output / "report.json").write_text(json.dumps(report()))
                return SimpleNamespace(returncode=0)
            with mock.patch("sys.argv", ["run_benchmark.py", "--output", str(output)]), \
                 mock.patch.object(run_benchmark.subprocess, "run", side_effect=launch), \
                 mock.patch.object(run_benchmark, "input_context", side_effect=[INPUTS, FileNotFoundError()]), \
                 mock.patch.object(history, "record") as record_call, \
                 mock.patch.object(history, "render"):
                self.assertEqual(run_benchmark.main(), 0)
                self.assertIsNone(record_call.call_args.kwargs["context"])


if __name__ == "__main__":
    unittest.main()
