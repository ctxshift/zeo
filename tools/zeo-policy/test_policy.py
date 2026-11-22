"""Run the policy integration checks against a linked example Wasm module."""

import os
from pathlib import Path
import sys
import tempfile
import unittest

import wasmtime as wt

from zeo_policy import compile_module, prepare, run


class PolicyTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.assets = self.root / "assets"
        self.assets.mkdir()
        (self.assets / "asset").write_bytes(b"Zeo")
        (self.root / "outside").write_bytes(b"private")
        self.manifest = self.root / "request.toml"
        self.manifest.write_text('assets = "optional"')

    def test_mixed_guest(self):
        policy = prepare(GUEST, self.manifest)
        self.assertLess(run(*policy, None, "read_asset"), 0)
        self.assertEqual(run(*policy, self.assets, "read_asset"), ord("Z"))
        for name in ("request_write", "truncate_asset", "read_parent"):
            with self.subTest(name=name):
                self.assertLess(run(*policy, self.assets, name), 0)
        self.assertEqual((self.assets / "asset").read_bytes(), b"Zeo")
        outside = self.root / "private"
        outside.mkdir()
        (outside / "asset").write_bytes(b"private")
        link = self.assets / "link"
        if os.name == "nt":
            import _winapi
            _winapi.CreateJunction(str(outside), str(link))
        else:
            link.symlink_to(outside, target_is_directory=True)
        self.assertLess(run(*policy, self.assets, "read_link"), 0)

    def test_required_before_guest_start(self):
        guest = self.root / "start.wasm"
        guest.write_bytes(wt.wat2wasm('(module (func $start unreachable) (start $start)'
                                      ' (func (export "_start")))'))
        self.manifest.write_text('assets = "required"')
        policy = prepare(guest, self.manifest)
        with self.assertRaisesRegex(ValueError, "missing required"):
            run(*policy, None, "_start")
        with self.assertRaises(wt.Trap):
            run(*policy, self.assets, "_start")

    def test_preflight(self):
        guest = self.root / "foreign.wasm"
        for namespace, name in (("custom", "callback"), ("wasi_snapshot_preview1", "fd_read")):
            guest.write_bytes(wt.wat2wasm(f'(module (import "{namespace}" "{name}" (func)))'))
            with self.assertRaisesRegex(ValueError, "unsupported import"):
                prepare(guest, self.manifest)
        self.manifest.write_text('assets = "optional"\nnetwork = true')
        with self.assertRaisesRegex(ValueError, "manifest"):
            prepare(GUEST, self.manifest)

    def test_runtime_linker_enforces_host_allowlist(self):
        guest = self.root / "clock.wasm"
        guest.write_bytes(wt.wat2wasm(
            '(module (import "wasi_snapshot_preview1" "clock_time_get"'
            ' (func (param i32 i64 i32) (result i32))) (func (export "_start")))'))
        engine, module = compile_module(guest)
        with self.assertRaisesRegex(wt.WasmtimeError, "clock_time_get"):
            run("required", engine, module, self.assets, "_start")


if __name__ == "__main__":
    GUEST = Path(sys.argv.pop(1))
    unittest.main()
