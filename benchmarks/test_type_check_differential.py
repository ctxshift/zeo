"""Mutation tests for the development checker differential oracle."""

import json
from collections import Counter
from pathlib import Path
import unittest

from type_check_differential import (
    FIXTURES,
    accepted_witness,
    corpus_witnesses,
    diagnostics,
    records,
    require_corpus_coverage,
    selected_calls,
)


class TypeCheckOracleTests(unittest.TestCase):
    def test_accepted_fixture_requires_entry_field_and_call(self):
        inventory, rows = records((FIXTURES / "accepted-types.tsv").read_bytes())
        accepted_witness(inventory, rows)
        source = (FIXTURES / "accepted.zeo").read_bytes()
        main_decl = ("checked", "Function", source.index(b"fn main("))
        with self.assertRaisesRegex(AssertionError, "declaration coverage"):
            accepted_witness(inventory - Counter({main_decl: 1}), rows)
        main = next(row for row in rows if row[0] == "return" and row[2] == "main")
        boxed = next(row for row in rows if row[0] == "local" and row[1] == source.index(b"boxed_value"))
        read = next(row for row in rows if row[0] == "call" and row[2] == "read")
        for row in (main, boxed, read):
            with self.subTest(row=row), self.assertRaisesRegex(AssertionError, "typed rows"):
                accepted_witness(inventory, [other for other in rows if other != row])

    def test_signature_corresponds_to_call_at_shared_start(self):
        graph = {"calls": [{"span": {"line": 1, "column": 1},
                            "target": {"name": "read", "span": {"line": 1, "column": 3}}}]}
        rows = [
            ("call", 0, "Box", 4, "Box<u8>"),
            ("call", 0, "read", 2, "u8"),
            ("signature", 0, "read", 2, "fn() -> u8"),
        ]
        self.assertEqual(selected_calls(b"abcde", graph, rows), Counter({(0, "read", 2): 1}))
        rows[1] = ("call", 0, "read", 4, "u8")
        with self.assertRaisesRegex(AssertionError, "call and signature differ"):
            selected_calls(b"abcde", graph, rows)

    def test_corpus_requires_checked_declaration_and_rows(self):
        content = b"fn f() -> i32 { return 0; }"
        parsed = [("Function", "0", str(len(content)), "0"), ("Root", "0", str(len(content)), "0")]
        inventory = Counter({("checked", "Function", 0): 1})
        rows = [("return", 3, "f", 3, "i32")]
        witnesses = corpus_witnesses(content, parsed, rows)
        expected = {"declarations": [["Function", "fn f() -> i32"]], "witnesses": list(witnesses.elements())}
        require_corpus_coverage("checker/types.zeo", content, inventory, witnesses, expected)
        with self.assertRaisesRegex(AssertionError, "missing typed witnesses"):
            require_corpus_coverage("checker/types.zeo", content, inventory, Counter(), expected)
        with self.assertRaisesRegex(AssertionError, "unexpected typed witnesses"):
            require_corpus_coverage("checker/types.zeo", content, inventory, witnesses + witnesses, expected)
        with self.assertRaisesRegex(AssertionError, "lost checked declarations"):
            downgraded = Counter({("unsupported", "Function", 0): 1})
            require_corpus_coverage("checker/types.zeo", content, downgraded, witnesses, expected)

    def test_every_existing_corpus_witness_is_required(self):
        coverage = json.loads((FIXTURES / "corpus-coverage.json").read_bytes())
        self.assert_witness_mutations(coverage, 1574)

    def test_model_span_witnesses_are_required(self):
        coverage = json.loads((FIXTURES / "corpus-coverage.json").read_bytes())
        model = json.loads((FIXTURES / "model-span-coverage.json").read_bytes())
        self.assertEqual(len(model["recovered_witnesses"]), 18)
        rows = (coverage["checker/model.zeo"]["witnesses"]
                + model["recovered_witnesses"] + model["additional_witnesses"])
        self.assert_witness_mutations({"model-span": {"witnesses": rows}}, 483)

    def assert_witness_mutations(self, coverage, expected_count):
        mutations = 0
        for name, expected in coverage.items():
            witnesses = Counter(tuple(row) for row in expected["witnesses"])
            requirement = {"witnesses": expected["witnesses"]}
            require_corpus_coverage(name, b"", Counter(), witnesses, requirement)
            for row in witnesses:
                missing = witnesses - Counter({row: 1})
                duplicate = witnesses + Counter({row: 1})
                for changed, reason in ((missing, "missing"), (duplicate, "unexpected")):
                    with self.subTest(file=name, row=row, reason=reason), self.assertRaisesRegex(
                        AssertionError, f"{reason} typed witnesses"
                    ):
                        require_corpus_coverage(name, b"", Counter(), changed, requirement)
                other = next((candidate for candidate in witnesses if candidate != row), None)
                if other is not None:
                    replacement = missing + Counter({other: 1})
                    with self.subTest(file=name, row=row, reason="replacement"), self.assertRaisesRegex(
                        AssertionError, "missing typed witnesses"
                    ):
                        require_corpus_coverage(name, b"", Counter(), replacement, requirement)
                mutations += witnesses[row]
        self.assertEqual(mutations, expected_count)

    def test_corpus_rejects_a_new_distinct_witness(self):
        row = ("return", "fn f() -> i32", "f", 1, "f", "fn f() -> i32", "f", 1, "i32")
        new = ("local", "fn f() -> i32", "x", 1, "f", "fn f() -> i32", "f", 1, "u8")
        expected = {"witnesses": [row]}
        with self.assertRaisesRegex(AssertionError, "unexpected typed witnesses"):
            require_corpus_coverage("checker/sample.zeo", b"", Counter(), Counter([row, new]), expected)

    def test_source_witness_survives_a_preceding_edit_without_accepting_replacement(self):
        old = b"fn f() -> i32 { return 0; }"
        new = b"// prefix\n" + old
        shift = len(new) - len(old)
        previous = [("Function", "0", str(len(old)), "0"), ("Root", "0", str(len(old)), "0")]
        current = [("Function", str(shift), str(len(new)), "0"), ("Root", "0", str(len(new)), "0")]
        expected = corpus_witnesses(old, previous, [("return", 3, "f", 3, "i32")])
        self.assertEqual(corpus_witnesses(new, current, [("return", shift + 3, "f", shift + 3, "i32")]), expected)
        self.assertNotEqual(corpus_witnesses(new, current, [("return", shift + 3, "f", shift + 3, "u8")]), expected)

    def test_diagnostics_preserve_logical_module_paths(self):
        root = Path.cwd()

        def report(path):
            value = {"primary": {"path": path}, "related": [{"path": path}], "suggestions": [{"path": path}]}
            return diagnostics(json.dumps({"diagnostics": [value]}).encode(), root)

        relative = report(r"src\resolver\storage.zeo")
        self.assertEqual(report((root / "src/resolver/storage.zeo").as_posix()), relative)
        self.assertNotEqual(report(r"src\other\storage.zeo"), relative)


if __name__ == "__main__":
    unittest.main()
