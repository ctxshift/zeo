import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import build_equivalence as build


class BuildEquivalenceTests(unittest.TestCase):
    @staticmethod
    def fake_tools(root, compiler):
        return {"zeo": compiler, "rustc": root / "rustc.exe",
                "cargo": root / "cargo.exe", "go": root / "go.exe",
                "native": root / "cl.exe"}

    def test_generator_has_one_hashed_graph_and_equal_semantic_nodes(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "first"
            second = Path(directory) / "second"
            one = build.generate(first)
            two = build.generate(second)
            self.assertEqual(one, two)
            self.assertEqual(one["graph_sha256"], build.stable_hash(one["graph"]))
            self.assertEqual(len(one["graph"]["nodes"]), 128)
            self.assertEqual(one["graph"]["root"]["id"], "app")
            self.assertEqual(
                {details["semantic_source_nodes"] for details in one["languages"].values()},
                {129},
            )
            for node in one["graph"]["nodes"]:
                self.assertEqual(len(node["dependencies"]), 0 if node["layer"] == 0 else 2)
            self.assertIn("Cargo.lock", one["languages"]["rust"]["representational_files"])

    def test_private_and_public_edits_have_declared_hashes_and_fanout(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / "fixture"
            manifest = build.generate(fixture)
            self.assertEqual(manifest["edit_node_direct_consumers"],
                             ["node_l4_n00", "node_l4_n11"])
            for language in build.LANGUAGES:
                build.apply_scenario(fixture, language, "private-body", manifest)
                self.assertEqual(len(manifest["changed_semantic_sources"]["private-body"][language]), 1)
            fixture_public = Path(directory) / "fixture-public"
            manifest = build.generate(fixture_public)
            for language in build.LANGUAGES:
                build.apply_scenario(fixture_public, language, "public-signature", manifest)
                self.assertEqual(len(manifest["changed_semantic_sources"]["public-signature"][language]), 3)

    def test_emitted_sources_follow_graph_edges_and_public_api_shape(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / "fixture"
            manifest = build.generate(fixture)
            markers = {
                "zeo": lambda dependency: (f"use {dependency};", f"{dependency}.run(value)"),
                "rust": lambda dependency: (f"use {dependency};", f"{dependency}::run(value)"),
                "go": lambda dependency: (f"/{dependency}\"", f"{dependency}.Run(value)"),
            }
            for language in build.LANGUAGES:
                for node in manifest["graph"]["nodes"]:
                    path = manifest["languages"][language]["semantic_paths"][node["id"]]
                    source = (fixture / language / path).read_text(encoding="utf-8")
                    for dependency in node["dependencies"]:
                        for marker in markers[language](dependency):
                            self.assertIn(marker, source)
                build.apply_scenario(fixture, language, "public-signature", manifest)
            signatures = {
                "zeo": "run(value: u32, adjustment: u32)",
                "rust": "run(value: u32, adjustment: u32)",
                "go": "Run(value uint32, adjustment uint32)",
            }
            for language, signature in signatures.items():
                target = manifest["languages"][language]["semantic_paths"][manifest["edit_node"]]
                self.assertIn(signature, (fixture / language / target).read_text(encoding="utf-8"))
            self.assertEqual(build.oracle(manifest["graph"]), manifest["expected_u32"])

    def test_rotation_is_per_sample_and_repeats_after_three(self):
        self.assertEqual(build.ROTATIONS[0], ("zeo", "rust", "go"))
        self.assertEqual(build.ROTATIONS[1], ("rust", "go", "zeo"))
        self.assertEqual(build.ROTATIONS[2], ("go", "zeo", "rust"))
        self.assertEqual(build.ROTATIONS[3 % len(build.ROTATIONS)], build.ROTATIONS[0])

    def test_cache_paths_are_isolated_and_warm_build_is_primed_then_restarted(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            calls = []

            def fake_execute(args, timeout, env=None, cwd=None):
                calls.append((list(args), cwd))
                command = list(args)
                if len(command) == 1:
                    return {"command": command, "exit": 42, "seconds": 0.01,
                            "stdout": "", "stderr": ""}
                if command[0] == str(compiler):
                    output = Path(command[command.index("-o") + 1])
                else:
                    raise AssertionError(command)
                output.parent.mkdir(parents=True, exist_ok=True)
                output.write_bytes(b"image")
                return {"command": command, "exit": 0, "seconds": 0.1,
                        "stdout": "", "stderr": ""}

            with patch.object(build, "execute", side_effect=fake_execute):
                record = build.measure_one("zeo", "private-body", 0, build.ROTATIONS[0],
                                           self.fake_tools(root, compiler), root / "sample", 1, 1)
            self.assertNotIn("failure", record)
            self.assertEqual(len(calls), 3)
            self.assertEqual(calls[0][0], calls[1][0])
            self.assertEqual(
                calls[2][0],
                [str(root / f"sample/artifacts/zeo{build.host_config()['exe_suffix']}")],
            )
            self.assertEqual(record["build"]["seconds"], 0.1)
            self.assertEqual(record["oracle"]["seconds"], 0.01)
            cache_path = Path(record["command"][record["command"].index("--cache-dir") + 1])
            self.assertEqual(cache_path, root / "sample/cache/zeo")

    def test_each_language_has_a_distinct_explicit_cache(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            fixture = root / "fixture"
            build.generate(fixture)
            tools = self.fake_tools(root, compiler)
            specs = {language: build.build_spec(language, tools, fixture, root / "sample")
                     for language in build.LANGUAGES}
            self.assertEqual(len({spec["cache"] for spec in specs.values()}), 3)
            self.assertIn("--cache-dir", specs["zeo"]["command"])
            self.assertEqual(specs["rust"]["env"]["CARGO_TARGET_DIR"],
                             str(root / "sample/cache/rust/target"))
            self.assertEqual(specs["go"]["env"]["GOCACHE"],
                             str(root / "sample/cache/go"))

    def test_linux_host_config_selects_gnu_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo"
            compiler.write_bytes(b"compiler")
            with patch.object(build.os, "name", "posix"), patch.object(build.sys, "platform", "linux"):
                cfg = build.host_config()
                self.assertEqual(cfg["platform"], "linux")
                self.assertEqual(cfg["rust_target"], "x86_64-unknown-linux-gnu")
                self.assertEqual(cfg["go_os"], "linux")
                self.assertEqual(cfg["exe_suffix"], "")
                fixture = root / "fixture"
                manifest = build.generate(fixture)
                self.assertEqual(manifest["settings"]["rust"]["target"], "x86_64-unknown-linux-gnu")
                self.assertEqual(manifest["settings"]["go"]["GOOS"], "linux")
                tools = {"zeo": compiler, "rustc": root / "rustc", "cargo": root / "cargo",
                         "go": root / "go", "native": root / "cc"}
                specs = {language: build.build_spec(language, tools, fixture, root / "sample")
                         for language in build.LANGUAGES}
                self.assertTrue(str(specs["zeo"]["artifact"]).endswith("zeo"))
                self.assertIn("x86_64-unknown-linux-gnu", specs["rust"]["command"])
                self.assertEqual(specs["go"]["env"]["GOOS"], "linux")

    def test_controlled_commands_neutralize_hostile_build_environment(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            fixture = root / "fixture"
            build.generate(fixture)
            tools = self.fake_tools(root, compiler)
            hostile = {"RUSTFLAGS": "-C opt-level=0", "RUSTC_WRAPPER": "wrapper",
                       "RUSTC_BOOTSTRAP": "1",
                       "CARGO_BUILD_TARGET": "wasm32-unknown-unknown",
                       "CARGO_PROFILE_DEV_OPT_LEVEL": "0", "CARGO_TARGET_DIR": "shared-target",
                       "CARGO_HOME": "shared-home", "GOFLAGS": "-gcflags=all=-N",
                       "GOENV": "hostile", "GOCACHEPROG": "remote-cache",
                       "GOTOOLCHAIN": "auto", "GOEXPERIMENT": "fieldtrack",
                       "GOCACHE": "shared-go-cache", "CC": "hostile-cc",
                       "CL": "/Od", "_CL_": "/DREVIEW_INJECTED", "CFLAGS": "-O0",
                       "LINK": "/review_nonexistent_option",
                       "_LINK_": "/review_second_option"}
            with patch.dict(os.environ, hostile):
                zeo = build.build_spec("zeo", tools, fixture, root / "sample")
                rust = build.build_spec("rust", tools, fixture, root / "sample")
                go = build.build_spec("go", tools, fixture, root / "sample")
            self.assertEqual(zeo["env"]["CC"], str(tools["native"]))
            for name in build.NATIVE_BUILD_OVERRIDE_NAMES:
                self.assertEqual(zeo["recorded_environment"]["neutralized_ambient"][name],
                                 hostile[name])
            self.assertEqual(Path(rust["command"][0]), tools["cargo"])
            self.assertEqual(rust["env"]["RUSTC"], str(tools["rustc"]))
            self.assertIn(build.host_config()["rust_target"], rust["command"])
            self.assertNotIn("RUSTFLAGS", rust["env"])
            self.assertNotIn("RUSTC_WRAPPER", rust["env"])
            self.assertNotIn("RUSTC_BOOTSTRAP", rust["env"])
            self.assertNotEqual(rust["env"]["CARGO_TARGET_DIR"], "shared-target")
            self.assertNotEqual(rust["env"]["CARGO_HOME"], "shared-home")
            for name in build.NATIVE_BUILD_OVERRIDE_NAMES:
                self.assertNotIn(name, rust["env"])
                self.assertEqual(rust["recorded_environment"]["neutralized_ambient"][name],
                                 hostile[name])
            self.assertEqual(Path(go["command"][0]), tools["go"])
            self.assertEqual(go["env"]["GOENV"], "off")
            self.assertEqual(go["env"]["GOTOOLCHAIN"], "local")
            self.assertEqual(go["env"]["GOFLAGS"], "")
            self.assertEqual(go["env"]["GOCACHEPROG"], "")
            self.assertNotEqual(go["env"]["GOCACHE"], "shared-go-cache")

    def test_go_trimpath_command_matches_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            fixture = root / "fixture"
            manifest = build.generate(fixture)
            tools = self.fake_tools(root, compiler)
            spec = build.build_spec("go", tools, fixture, root / "sample")
            self.assertTrue(manifest["settings"]["go"]["trimpath"])
            self.assertIn("-trimpath", spec["command"])
            self.assertNotIn("-trimpath=false", spec["command"])

    def test_cargo_config_in_project_ancestry_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = root / "fixture"
            build.generate(fixture)
            config = root / ".cargo/config.toml"
            config.parent.mkdir()
            config.write_text("[build]\nrustflags = ['-Copt-level=0']\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Cargo config"):
                build.reject_cargo_ancestry_config(fixture / "rust")

    def test_interruption_is_a_drained_raw_process_record(self):
        process = unittest.mock.Mock()
        process.pid = 99
        process.communicate.side_effect = [KeyboardInterrupt(), (b"partial out", b"partial err")]
        process.returncode = 1
        with patch.object(build.subprocess, "Popen", return_value=process), \
             patch.object(build, "terminate_process_tree") as terminate:
            result = build.execute(["compiler"], 10)
        terminate.assert_called_once_with(process)
        self.assertTrue(result["interrupted"])
        self.assertEqual(result["stdout"], "partial out")
        self.assertEqual(result["stderr"], "partial err")

    def test_launch_failure_and_timeout_are_raw_records(self):
        launch = build.execute(["zeo-build-equivalence-missing-command"], 1)
        self.assertIsNone(launch["exit"])
        self.assertIn("launch_error", launch)
        process = unittest.mock.Mock()
        process.pid = 100
        process.communicate.side_effect = [subprocess.TimeoutExpired("compiler", 1),
                                           (b"timeout out", b"timeout err")]
        with patch.object(build.subprocess, "Popen", return_value=process), \
             patch.object(build, "terminate_process_tree") as terminate:
            timed = build.execute(["compiler"], 1)
        terminate.assert_called_once_with(process)
        self.assertTrue(timed["timeout"])
        self.assertEqual(timed["stdout"], "timeout out")

    def test_first_interrupted_sample_is_atomically_checkpointed_and_stops(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            interrupted = {"language": "zeo", "case": "cold", "sample": 0,
                           "failure": "interrupted", "interrupted": True}
            paths = {name: str(path) for name, path in self.fake_tools(root, compiler).items()}
            with patch.object(build, "host_environment", return_value={}), \
                 patch.object(build, "exact_tools", return_value={"paths": paths}), \
                 patch.object(build, "checkout_identity", return_value={}), \
                 patch.object(build, "measure_one", return_value=interrupted) as measure:
                report = build.run_measurement(compiler, root / "output", 3, 10, 2,
                                               "notes", cases=("cold",))
            self.assertEqual(measure.call_count, 1)
            self.assertEqual(report["status"], "partial")
            checkpoint = json.loads((root / "output/report.json").read_text(encoding="utf-8"))
            self.assertEqual(checkpoint["records"], [interrupted])
            self.assertEqual(checkpoint["method"]["build_timeout_seconds"], 10)
            self.assertEqual(checkpoint["method"]["oracle_timeout_seconds"], 2)
            self.assertFalse((root / "output/.report.json.tmp").exists())

    def test_interrupted_checkpoint_preserves_earlier_records(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            paths = {name: str(path) for name, path in self.fake_tools(root, compiler).items()}
            first = {"language": "zeo", "case": "cold", "sample": 0,
                     "build": {"seconds": 1.0}}
            second = {"language": "rust", "case": "cold", "sample": 0,
                      "failure": "interrupted", "interrupted": True}
            with patch.object(build, "host_environment", return_value={}), \
                 patch.object(build, "exact_tools", return_value={"paths": paths}), \
                 patch.object(build, "checkout_identity", return_value={}), \
                 patch.object(build, "measure_one", side_effect=[first, second]) as measure:
                report = build.run_measurement(compiler, root / "output", 3, 10, 2,
                                               "notes", cases=("cold",))
            self.assertEqual(measure.call_count, 2)
            self.assertEqual(report["records"], [first, second])
            checkpoint = json.loads((root / "output/report.json").read_text(encoding="utf-8"))
            self.assertEqual(checkpoint["records"], [first, second])

    @unittest.skipUnless(os.environ.get("ZEO_BUILD_EQ_SMOKE_COMPILER"),
                         "set ZEO_BUILD_EQ_SMOKE_COMPILER for the controlled-tool smoke")
    def test_real_controlled_tool_smoke(self):
        compiler = Path(os.environ["ZEO_BUILD_EQ_SMOKE_COMPILER"]).resolve()
        details = build.exact_tools(compiler)
        tools = {name: Path(path) for name, path in details["paths"].items()}
        injected = {"LINK": "/review_nonexistent_option",
                    "_LINK_": "/review_second_option"}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for language in build.LANGUAGES:
                overrides = injected if language in ("zeo", "rust") else {}
                with patch.dict(os.environ, overrides):
                    record = build.measure_one(language, "cold", 0, build.ROTATIONS[0], tools,
                                               root / language, 300, 30)
                self.assertNotIn("failure", record, record)
                self.assertEqual(record["oracle"]["exit"], 42)
                if overrides:
                    for name, value in injected.items():
                        self.assertEqual(
                            record["environment"]["neutralized_ambient"].get(name), value)
                    self.assertNotIn("review_nonexistent_option", record["build"]["stderr"])
                    self.assertNotIn("review_second_option", record["build"]["stderr"])

    def test_compiler_identity_does_not_infer_checkout_provenance(self):
        with tempfile.TemporaryDirectory() as directory:
            compiler = Path(directory) / "foreign.exe"
            compiler.write_bytes(b"foreign compiler")
            identity = build.compiler_identity(compiler)
            self.assertEqual(identity["sha256"], build.sha256_file(compiler))
            self.assertIsNone(identity["source_version"])
            self.assertIsNone(identity["source_revision"])
            self.assertEqual(identity["provenance"], "unknown")

    def test_checkout_identity_is_separate_and_records_dirty_status(self):
        responses = [
            {"exit": 0, "stdout": "revision\n", "stderr": ""},
            {"exit": 0, "stdout": "tree\n", "stderr": ""},
            {"exit": 0, "stdout": " M benchmark.py\n?? local/\n", "stderr": ""},
        ]
        with patch.object(build, "capture_command", side_effect=responses):
            identity = build.checkout_identity()
        self.assertEqual(identity["revision"], "revision")
        self.assertEqual(identity["tree"], "tree")
        self.assertTrue(identity["dirty"])
        self.assertEqual(identity["status"], [" M benchmark.py", "?? local/"])
        self.assertEqual(identity["status_sha256"],
                         build.sha256_bytes(b" M benchmark.py\n?? local/\n"))

    def test_build_duration_excludes_oracle_and_failures_are_preserved(self):
        records = [
            {"language": "zeo", "case": "cold", "build": {"seconds": 2.0}},
            {"language": "zeo", "case": "cold", "build": {"seconds": 99.0},
             "failure": "oracle failed", "oracle": {"seconds": 50.0}},
        ]
        summary = build.summarize(records)
        self.assertEqual(summary["cold/zeo"]["raw_seconds"], [2.0])
        self.assertEqual(summary["cold/zeo"]["failures"], 1)
        self.assertEqual(summary["cold/zeo"]["median_seconds"], 2.0)

    def test_priming_failure_remains_a_raw_observation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "zeo.exe"
            compiler.write_bytes(b"compiler")
            failed = {"exit": 1, "seconds": 0.2, "stdout": "out", "stderr": "failure"}
            with patch.object(build, "execute", return_value=failed):
                record = build.measure_one("zeo", "unchanged", 0, build.ROTATIONS[0],
                                           self.fake_tools(root, compiler), root / "sample", 1, 1)
            self.assertEqual(record["prime"], failed)
            self.assertEqual(record["failure"], "cache priming failed or timed out")
            self.assertNotIn("build", record)

    def test_manifest_is_json_and_oracle_is_stable(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / "fixture"
            generated = build.generate(fixture)
            loaded = json.loads((fixture / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(loaded, generated)
            self.assertEqual(build.oracle(generated["graph"]), generated["expected_u32"])


if __name__ == "__main__":
    unittest.main()
