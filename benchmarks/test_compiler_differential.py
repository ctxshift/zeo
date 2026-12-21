"""Regression tests for the differential oracle, with actual child processes."""

from hashlib import sha256
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest.mock import patch

import compiler_differential as differential
from compiler_differential import capture, compare, observe, proof_payload


class DifferentialTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def run_case(self, name, *, stdout=b"", stderr=b"", status=0, stream="program", files=None):
        cwd = self.root / name
        cwd.mkdir()
        code = f"import sys; sys.stdout.buffer.write({stdout!r}); sys.stderr.buffer.write({stderr!r}); sys.exit({status})"
        result, out, err = capture((sys.executable, "-c", code), cwd, cwd / "evidence", 10)
        self.assertEqual(status, result["exit"])
        self.assertEqual(stdout, (cwd / "evidence/stdout").read_bytes())
        self.assertEqual(stderr, (cwd / "evidence/stderr").read_bytes())
        return observe(result, out, err, files or {}, [(cwd, "<fixture>")], stream)

    def check_difference(self, left, right, fields, kind=None):
        result = compare({"step": left}, {"step": right}, {"step": kind})
        self.assertEqual(fields, result["mismatches"].get("step", []))
        return result

    def test_program_output_changes_fail_even_with_unchanged_exit(self):
        reference = self.run_case("reference", stdout=b"42\x00\xff\r\n")
        for name, stdout in (("changed", b"43\x00\xff\r\n"), ("line-ending", b"42\x00\xff\n"),
                             ("invalid-byte", b"42\x00\xfe\r\n")):
            self.check_difference(reference, self.run_case(name, stdout=stdout), ["stdout"])
        self.check_difference(reference, self.run_case("status", stdout=b"42\x00\xff\r\n", status=1), ["exit"])

    def test_diagnostic_code_span_notes_and_order_are_observable(self):
        primary = {"path": "src/app.zeo", "start": 8, "end": 11, "line": 2, "column": 4}
        other = {**primary, "start": 17, "end": 20, "column": 12}
        error = {"severity": "error", "code": "E0302", "primary": primary,
                 "related": [{"span": other, "message": "called here"}], "notes": ["required type i32"]}
        second = {**error, "primary": other}

        def rejection(name, *diagnostics):
            return self.run_case(name, status=1, stream="diagnostic",
                                 stderr=json.dumps({"diagnostics": diagnostics}).encode())

        reference = rejection("reference", error, second)
        self.check_difference(reference, rejection("same", error, second), [])
        for name, change in (("code", {"code": "E0001"}), ("span", {"primary": {**primary, "end": 12}}),
                             ("note", {"notes": ["required type u32"]}), ("related", {"related": []}),
                             ("source", {"primary": {**primary, "path": "other/app.zeo"}}),
                             ("severity", {"severity": "warning"})):
            self.check_difference(reference, rejection(name, {**error, **change}, second), ["stderr"])
        self.check_difference(reference, rejection("reordered", second, error), ["stderr"])
        self.check_difference(reference, rejection("missing", error), ["stderr"])

    def test_compiler_display_normalization_keeps_relative_identity(self):
        def diagnostic(name, source, ending):
            message = f"\x1b[31merror\x1b[0m: {self.root / name / source}:2:4".encode() + ending
            return self.run_case(name, status=1, stream="compiler", stderr=message)

        left = diagnostic("left", "src/app.zeo", b"\r\n")
        self.check_difference(left, diagnostic("right", "src/app.zeo", b"\n"), [])
        self.check_difference(left, diagnostic("changed", "other/app.zeo", b"\n"), ["stderr"])

    def test_emitted_bytes_and_publication_are_observable(self):
        left = self.run_case("left", files={"main.c": {"sha256": "a", "bytes": 100}})
        changed = self.run_case("changed", files={"main.c": {"sha256": "b", "bytes": 100}})
        diff = self.check_difference(left, changed, ["files"], "c")
        self.assertEqual(["step"], diff["c_layout_differences"])
        result = compare({"step": left}, {}, {"step": "native"})
        self.assertEqual({"step": ["missing observation"]}, result["mismatches"])
        self.check_difference(left, changed, [], "native")
        other_files = self.run_case("other-files", files={"extra.exe": {"sha256": "a"}})
        self.check_difference(left, other_files, ["files"], "native")

    def test_proof_export_keeps_semantics_and_validates_provenance(self):
        def export(name, binary, model, manifest_hash=None):
            directory = self.root / name
            (directory / "proof").mkdir(parents=True)
            manifest = {"zeo_executable_sha256": binary, "model_sha256": model}
            raw = json.dumps(manifest).encode()
            (directory / "proof/manifest.json").write_bytes(raw)
            (directory / "proof/report.json").write_text(json.dumps({
                "inputs": manifest, "manifest_sha256": manifest_hash or sha256(raw).hexdigest(),
                "state": "exported",
            }), encoding="utf-8")
            return directory

        reference = export("reference", "seed", "model")
        payload = proof_payload(reference, {}, "seed")
        self.assertEqual(payload, proof_payload(export("candidate", "candidate", "model"), {}, "candidate"))
        self.assertNotEqual(payload, proof_payload(export("changed", "candidate", "other-model"), {}, "candidate"))
        with self.assertRaisesRegex(ValueError, "provenance"):
            proof_payload(reference, {}, "candidate")
        with self.assertRaisesRegex(ValueError, "provenance"):
            proof_payload(export("stale", "seed", "model", "stale-manifest"), {}, "seed")

    def test_default_comparison_rejects_invalid_c(self):
        good, bad = b"int main(void) { return 0; }\n", b"#error deliberately invalid C\n"
        reference = self.run_case("reference", files={"main.c": {"sha256": sha256(good).hexdigest()}})
        candidate = self.run_case("candidate", files={"main.c": {"sha256": sha256(bad).hexdigest()}})
        result = compare({"emit": reference}, {"emit": candidate}, {"emit": "c"})
        self.assertEqual({"emit": ["files"]}, result["mismatches"])

    def test_duplicate_json_members_are_rejected_at_every_depth(self):
        for name, stderr in (
            ("code", b'{"diagnostics":[{"code":"E9999","code":"E0301"}]}'),
            ("span", b'{"diagnostics":[{"primary":{"line":1,"line":2}}]}'),
            ("root", b'{"diagnostics":[],"diagnostics":[]}'),
        ):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "duplicate JSON member"):
                self.run_case(name, status=1, stream="diagnostic", stderr=stderr)

    def test_windows_presentation_normalizes_paths_only(self):
        root = r"C:\repo\active\valid"
        list_line = rb"case with literal \\ (C:\repo\active\valid\src\tests/api\main.zeo:3:6)"
        export_line = rb"exported (unchecked): ../outputs/verify-laws/proof\report.json"
        for stream, line, original, replacement in (
            ("test-list", list_line, root.encode() + rb"\src\tests/api\main.zeo",
             b"C:/repo/active/valid/src/tests/api/main.zeo"),
            ("verification-export", export_line, rb"proof\report.json", b"proof/report.json"),
        ):
            def captured(text):
                return observe({"exit": 0}, text, b"", {}, ((root, "<fixture:valid>"),), stream)

            with self.subTest(stream=stream):
                self.check_difference(captured(line), captured(line.replace(original, replacement)), [])
                self.check_difference(captured(line), captured(line.replace(b".zeo" if stream == "test-list" else b"report.json", b".other")), ["stdout"])
        self.check_difference(captured(export_line), captured(b"unrelated \\ payload"), ["stdout"])
        self.assertNotEqual(
            observe({"exit": 0}, list_line, b"", {}, (), "test-list").stdout,
            observe({"exit": 0}, list_line.replace(rb"literal \\ ", b"literal // "), b"", {}, (), "test-list").stdout,
        )

    def test_late_fixture_and_output_mutations_fail_independently(self):
        for mutation in ("fixture", "template", "failed-output", "missing-output", "extra-output"):
            with self.subTest(mutation=mutation):
                base = self.root / mutation
                fixture = base / "fixtures" / "valid"
                fixture.mkdir(parents=True)
                (fixture / "package.toml").write_bytes(b"immutable")
                last_fixture = fixture.parent / "other"
                last_fixture.mkdir()
                packages = base / "packages"
                packages.mkdir()
                lane = base / "lane"
                steps = [differential.Step("reject", "valid", ("check", "package.toml"), exit=1),
                         differential.Step("emit", "valid", ("emit-c", "package.toml"), artifact="c"),
                         differential.Step("last", "other", ("check", "package.toml"))]

                def invoke(command, cwd, receipt, timeout, *, env=None):
                    receipt.mkdir(parents=True)
                    output = lane / "outputs"
                    if receipt.name == "emit":
                        (output / "emit/unit.c").write_bytes(b"int unit;\n")
                    if receipt.name == "last":
                        if mutation == "fixture":
                            (lane / "valid/package.toml").write_bytes(b"BROKEN")
                        elif mutation == "template":
                            (fixture / "package.toml").write_bytes(b"BROKEN")
                        elif mutation == "failed-output":
                            (output / "reject/app.exe").write_bytes(b"published late")
                        elif mutation == "missing-output":
                            (output / "emit/unit.c").unlink()
                        else:
                            (output / "unknown").mkdir()
                    return {"exit": int(receipt.name == "reject")}, b"", b""

                with patch.object(differential, "corpus", return_value=steps), patch.object(differential, "capture", invoke):
                    _, failures, _ = differential.run_corpus(Path(sys.executable), lane, fixture.parent,
                                                             {"valid": differential.inventory(fixture), "other": {}}, packages, 10)
                self.assertTrue(failures)

    def test_measured_build_requires_fresh_image_and_timing(self):
        for mutation in ("skip-edit", "no-timing", "stale-image", "none"):
            with self.subTest(mutation=mutation):
                base = self.root / mutation
                fixture = base / "fixture"
                fixture.mkdir(parents=True)
                shutil.copytree(differential.ROOT / "tests/fixtures/compiler-prerequisites/src", fixture / "src")
                packages = base / "packages"
                packages.mkdir()

                def invoke(command, cwd, receipt, timeout, *, measure):
                    receipt.mkdir()
                    image = cwd / command[command.index("-o") + 1]
                    edited = receipt.name.endswith("private-edit")
                    if not edited or mutation != "skip-edit":
                        image.write_bytes(b"edited" if edited and mutation != "stale-image" else b"clean")
                    timings = {"kind": "zeo.timings.v1", "success": True, "total_seconds": 0.1,
                               "counts": {"final_image_publications": 1}, "phases_seconds": {"native_link": 0.1}}
                    stderr = b"" if edited and mutation == "no-timing" else json.dumps(timings).encode()
                    return {"exit": 0, "wall_seconds": 0.1, "compiler_peak_bytes": 100,
                            "cwd": str(differential.ROOT)}, b"", stderr

                def run_image(binary, cwd, *args, folded=42, **kwargs):
                    output = cwd / "output"
                    output.mkdir(parents=True)
                    (output / "module.c").write_bytes(f"int folded(void) {{ return {folded}; }}\n".encode())
                    runtime = differential.observe({"exit": 0}, b"", b"", differential.inventory(output))
                    return runtime, binary.read_bytes() == (b"edited" if folded == 43 else b"clean")

                with patch.object(differential, "capture", invoke), patch.object(differential, "program", run_image):
                    error = {"skip-edit": "fresh executable", "no-timing": "timing evidence", "stale-image": "runtime oracle"}
                    if mutation in error:
                        with self.assertRaisesRegex(ValueError, error[mutation]):
                            differential.measure_probe(Path(sys.executable), base / "bench", fixture, packages, 1, 10)
                    else:
                        differential.measure_probe(Path(sys.executable), base / "bench", fixture, packages, 1, 10)
                        samples = json.loads((base / "bench/samples.json").read_bytes())
                        self.assertEqual(["<repo>", "<repo>"], [sample["cwd"] for sample in samples])

    def test_timing_record_accepts_json_indentation(self):
        timing = {"kind": "zeo.timings.v1", "success": True, "total_seconds": 0.1,
                  "phases_seconds": {"native_link": 0.1}}
        stderr = b"linking\r\n \t" + json.dumps(timing).encode() + b" \t\r\n"
        self.assertEqual([timing], differential.measured_timings(stderr, self.root))

    def test_indented_second_timing_record_is_rejected(self):
        timing = {"kind": "zeo.timings.v1", "success": True, "total_seconds": 0.1,
                  "phases_seconds": {"native_link": 0.1}}
        for second_success in (True, False):
            with self.subTest(second_success=second_success):
                stderr = (json.dumps(timing) + "\n \t" + json.dumps({**timing, "success": second_success})).encode()
                with self.assertRaisesRegex(ValueError, "timing evidence"):
                    differential.measured_timings(stderr, self.root)

    def test_measurements_reject_late_artifact_mutation(self):
        timing = {"kind": "zeo.timings.v1", "success": True, "total_seconds": 0.1,
                  "phases_seconds": {"native_link": 0.1}}
        for when in ("private-edit", "next-sample", "next-compiler"):
            artifacts = ["executable", "C output"]
            if when == "next-compiler":
                artifacts.append("sample records")
            if when == "next-sample":
                artifacts.append("future executable")
            for artifact in artifacts:
                with self.subTest(when=when, artifact=artifact):
                    base = self.root / f"{when}-{artifact}"
                    fixture = base / "fixtures/probe"
                    fixture.mkdir(parents=True)
                    shutil.copytree(differential.ROOT / "tests/fixtures/compiler-prerequisites/src", fixture / "src")
                    packages = base / "packages"
                    packages.mkdir()
                    first_bench = base / "out/bench-rust" if when == "next-compiler" else base / "bench"
                    first_clean = first_bench / "sample-1-clean"
                    earlier = (first_clean / f"sample-1-{differential.EXE}" if artifact == "executable" else
                               first_clean / "runtime/output/module.c")
                    if when == "next-sample" and artifact == "executable":
                        earlier = first_bench / f"sample-1-{differential.EXE}"
                    if artifact == "sample records":
                        earlier = first_bench / "samples.json"

                    def invoke(command, cwd, receipt, timeout, *, measure=False):
                        if not measure:
                            return {"exit": 0}, b"", b""
                        receipt.mkdir()
                        edits_first_sample = receipt.name == "sample-1-private-edit"
                        builds_second_sample = receipt.name == "sample-2-clean"
                        builds_candidate = receipt.parent.name == "bench-candidate"
                        if artifact == "future executable" and edits_first_sample:
                            (first_bench / f"sample-2-{differential.EXE}").write_bytes(b"native image")
                        if ((when == "private-edit" and edits_first_sample)
                                or (when == "next-sample" and builds_second_sample and artifact != "future executable")
                                or (when == "next-compiler" and builds_candidate)):
                            earlier.write_bytes(b"corrupted")
                        (cwd / command[command.index("-o") + 1]).write_bytes(b"native image")
                        return {"exit": 0, "wall_seconds": 0.1, "compiler_peak_bytes": 100}, b"", json.dumps(timing).encode()

                    def run_image(binary, cwd, *args, folded=42, **kwargs):
                        output = cwd / "output"
                        output.mkdir(parents=True)
                        (output / "module.c").write_bytes(f"int folded(void) {{ return {folded}; }}\n".encode())
                        return differential.observe({"exit": 0}, b"", b"", differential.inventory(output)), True

                    with patch.object(differential, "capture", invoke), patch.object(differential, "program", run_image):
                        if when == "next-compiler":
                            output = base / "out"
                            argv = ["differential", "--seed", sys.executable, "--candidate", sys.executable,
                                    "--package-cache", str(packages), "--output", str(output), "--samples", "1",
                                    "--notes", "mock"]
                            def prepare(out):
                                return {"probe": differential.copy_fixture(fixture, out / "probe")}

                            with (
                                patch.object(sys, "argv", argv),
                                patch.object(differential, "prepare_fixtures", prepare),
                                patch.object(differential, "replay", return_value=({}, [], {})),
                                patch.object(differential.benchmark, "environment", return_value={}),
                                patch("builtins.print"),
                            ):
                                self.assertEqual(1, differential.main())
                            report = json.loads((output / "report.json").read_bytes())
                            self.assertIn(f"retained {artifact}", report["error"])
                        else:
                            samples = 1 if when == "private-edit" else 2
                            expected = "preexisting" if artifact == "future executable" else f"retained {artifact}"
                            with self.assertRaisesRegex(ValueError, expected):
                                differential.measure_probe(Path(sys.executable), first_bench, fixture, packages, samples, 10)

    def test_report_paths_and_source_provenance(self):
        for name, revision in (("implicit", None), ("declared", "1" * 40)):
            output = self.root / name
            argv = ["differential", "--seed", sys.executable, "--output", str(output)]
            if revision:
                argv.extend(("--seed-source-revision", revision, "--strict-c"))
            with patch.object(sys, "argv", argv), patch.object(
                    differential, "prepare_fixtures", side_effect=ValueError(str(differential.ROOT))), patch("builtins.print"):
                self.assertEqual(1, differential.main())
            report = json.loads((output / "report.json").read_bytes())
            self.assertEqual("<repo>", report["error"])
            self.assertEqual(revision, report["seed_source"]["operator_declared_revision"])
            self.assertEqual(sha256(Path(sys.executable).read_bytes()).hexdigest(), report["compiler_sha256"]["rust"])
            self.assertTrue(report["strict_c"])


if __name__ == "__main__":
    unittest.main()
