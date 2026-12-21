"""Exercise proof publication when inputs change between export and revalidation."""

import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import types
import unittest
from unittest.mock import patch

import zeo_verify as verify


class ProofInputs(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.output = self.root / "output"
        self.output.mkdir()
        self.manifest = self.root / "package.toml"
        self.manifest.write_bytes(b"package manifest")
        self.lock = self.root / "package.lock"
        self.exe = self.root / "zeo-dev"
        self.exe.write_bytes(b"frontend")
        self.source = self.root / "input.zeo"
        self.source.write_bytes(b"law truth() ensures(true);")
        self.checked = (f"proof-program\t2\nproof-input\t0\t{verify.hash_file(self.source)}\t"
                        f"{self.source}\ttest:input.zeo\nchecked-program\t7\t64\n"
                        "source\t0\tinput.zeo\nlaw\t1\t0\t0\t26\ttruth\t-\t-\t0\n"
                        "node\t0\t0\t20\t24\t-\tbool\t-\tboolean\ttrue\n")
        self.args = types.SimpleNamespace(action="export", input=self.manifest, output=self.output,
                                          frontend=self.exe, laws=None, contracts=False, total=False,
                                          target=None, locked=False)
        self.semantics = self.root / "semantics"
        self.semantics.mkdir()
        (self.semantics / "lean-toolchain").write_bytes(b"leanprover/lean4:v4.24.0\n")
        self.module = self.semantics / "Zeo.lean"
        self.module.write_bytes(b"original")

    def reject_mutation(self, mutate, message):
        report_path = self.output / "report.json"
        report_path.write_text('{"state":"verified","theorem_axioms":{"old":[]}}', encoding="utf-8")
        manifest = self.output / "manifest.json"
        manifest.write_bytes(b"previous artifact")

        with (patch.object(verify, "LEAN", self.semantics),
              patch.object(verify, "MODULES", []),
              patch.object(verify, "frontend") as frontend,
              contextlib.redirect_stderr(io.StringIO())):
            def read(_):
                if frontend.call_count == 2:
                    mutate()
                return self.checked

            frontend.side_effect = read
            self.assertEqual(verify.run_attempt(self.args), 1)
        report = json.loads(report_path.read_bytes())
        self.assertEqual(report["state"], "failed")
        self.assertIsNone(report["used_axioms"])
        self.assertNotIn("theorem_axioms", report)
        self.assertIn(message, report["failure"]["message"])
        self.assertEqual(manifest.read_bytes(), b"previous artifact")

    def test_lock_added_during_export(self):
        self.reject_mutation(lambda: self.lock.write_bytes(b"lock"), "package lock changed")

    def test_lock_comment_added_during_export(self):
        self.lock.write_bytes(b"lock")
        self.reject_mutation(lambda: self.lock.write_bytes(b"lock\n# comment"), "package lock changed")

    def test_lock_removed_during_export(self):
        self.lock.write_bytes(b"lock")
        self.reject_mutation(self.lock.unlink, "package lock changed")

    def test_semantic_module_changed_during_export(self):
        self.reject_mutation(lambda: self.module.write_bytes(b"changed"), "Lean semantic modules changed")

    def test_installation_revalidation_detects_modified_library(self):
        install = self.root / "lean"
        library = install / "lib" / "lean"
        library.mkdir(parents=True)
        (install / "bin").mkdir()
        (library / "Init.olean").write_bytes(b"init")
        module = library / "Probe.OLEAN"
        module.write_bytes(b"first")
        lean = object.__new__(verify.Lean)
        lean.root = install
        lean.installed = verify.installation_files(install)
        lean.revalidate()
        module.write_bytes(b"other")
        with self.assertRaisesRegex(verify.VerificationError, "installation files changed"):
            lean.revalidate()

    def test_unreadable_manifest_clears_previous_audit(self):
        report = self.output / "report.json"
        report.write_text(json.dumps(dict(state="suggested", manifest_sha256="old",
                                          candidate_theorem_axioms={"old": []})))
        (self.output / "manifest.json").mkdir()
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(verify.run_attempt(types.SimpleNamespace(output=self.output, action="suggest")), 1)
        failed = json.loads(report.read_bytes())
        self.assertEqual(failed["state"], "failed")
        self.assertNotIn("candidate_theorem_axioms", failed)

    def test_installation_rejects_a_different_library_root(self):
        install = self.root / "lean"
        library = install / "lib" / "lean"
        library.mkdir(parents=True)
        (library / "Init.olean").write_bytes(b"library")
        exe = install / "bin" / ("lean.exe" if os.name == "nt" else "lean")
        exe.parent.mkdir()
        exe.write_bytes(b"executable")
        version = f"Lean (version 4.24.0, test, commit {verify.LEAN_COMMIT}, Release)"
        with patch.object(verify.Lean, "run", side_effect=[version, str(self.root)]):
            with self.assertRaisesRegex(verify.VerificationError, "outside the selected installation"):
                verify.Lean(self.output, exe, {})

    def test_candidate_lookalike_in_term_or_prose_is_ignored(self):
        verify.current_candidate('by\n  let text := "-- zeo-candidate-v1 xxx"\n  trivial\n'
                                 '-- explain -- zeo-candidate-v1 here', "a" * 64)


if __name__ == "__main__":
    unittest.main()
