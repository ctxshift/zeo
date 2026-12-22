"""Regression checks for deterministic archive metadata and input verification."""

from importlib import import_module
import json
import os
from pathlib import Path
import tarfile
import tempfile
import tomllib
import unittest

snapshot = import_module("bootstrap-snapshot")


class SnapshotTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.directory = Path(scratch.name)
        self.root = self.directory / "snapshot"
        self.root.mkdir()
        (self.root / "c").mkdir()
        self.unit = self.root / "c/zeo_entry.c"
        self.source = b"int main(void) { return 0; }\n"
        self.unit.write_bytes(self.source)
        manifest = self.root / snapshot.MANIFEST
        manifest.write_text(json.dumps({"format": 1, "payload": snapshot.inventory(self.root)}), encoding="utf-8")
        self.checksum = snapshot.digest(manifest)

    def test_current_lean_sources_do_not_change_the_frozen_source_scope(self):
        current = import_module("package-self-hosted-release")
        self.assertEqual(snapshot.SOURCE_PATHS, ("compiler", "src/codegen/runtime"))
        for path in ("verification/lean/lean-toolchain", "verification/lean/Zeo.lean",
                     "verification/lean/Zeo"):
            self.assertIn(path, current.SOURCE)

    def test_rejects_missing_altered_and_added_inputs(self):
        snapshot.verified(self.root, self.checksum)
        self.unit.unlink()
        with self.assertRaisesRegex(SystemExit, "Missing required input: c/zeo_entry.c"):
            snapshot.verified(self.root, self.checksum)
        self.unit.write_bytes(self.source + b"\n")
        with self.assertRaisesRegex(SystemExit, "Altered required input: c/zeo_entry.c"):
            snapshot.verified(self.root, self.checksum)
        self.unit.write_bytes(self.source)
        (self.root / "c/undeclared.h").touch()
        with self.assertRaisesRegex(SystemExit, "Unexpected input: c/undeclared.h"):
            snapshot.verified(self.root, self.checksum)

    def test_rejects_a_modified_manifest(self):
        (self.root / snapshot.MANIFEST).write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(SystemExit, "Altered required input: snapshot.json"):
            snapshot.verified(self.root, self.checksum)

    def test_audits_binary_inputs_and_machine_paths_even_when_manifested(self):
        for name, content, message in (
            ("input.lib", b"text", "Native binary"),
            ("input.c", b"!<arch>\n", "Binary input"),
            ("input.c", b'const char *path = "C:/Users/bob/src/main.zeo";', "Machine-specific path"),
            ("input.c", b'const char *path = "' + snapshot.octal("/home/bob/main.zeo") + b'";', "Machine-specific path"),
        ):
            with self.subTest(name=name, message=message):
                path = self.root / name
                path.write_bytes(content)
                with self.assertRaisesRegex(SystemExit, message):
                    snapshot.audit_sources(self.root, snapshot.inventory(self.root))
                path.unlink()

    def test_requires_a_qualified_host_manifest(self):
        bundle = self.directory / "bundle"
        bundle.mkdir()
        manifest = bundle / "inputs.json"
        manifest.write_text(json.dumps({"format": 2, "host": "windows-x64", "revision": "0" * 40}), encoding="utf-8")
        qualification = {"hosts": {"windows-x64": {"host_io_manifest_sha256": "0" * 64}}}
        with self.assertRaisesRegex(SystemExit, "Unqualified host I/O manifest"):
            snapshot.stage_source(bundle, snapshot.digest(manifest), qualification)

    def test_copies_only_qualified_native_files(self):
        stage = self.directory / "staged"
        path = "zeo-std/src/native/file.c"
        (stage / path).parent.mkdir(parents=True)
        (stage / path).write_bytes(self.source)
        (stage / path).with_name("undeclared").mkdir()
        package = self.root / "packages/zeo-std"
        (package / "src/native").mkdir(parents=True)
        (package / "src/native/file.c").write_bytes(self.source)
        snapshot.native_shims(stage, self.root, "zeo-std", package, {path: snapshot.digest(stage / path)})
        contents = snapshot.inventory(self.root / "native/zeo-std/src/native")
        self.assertEqual(contents, {"file.c": snapshot.digest(stage / path)})

    def test_relocates_only_std_diagnostic_locations(self):
        original = self.root / "c"
        (original / "zeo_program.h").touch()
        entry = original / "zeo_unit_0.c"
        std = {"published_id": "zeo-std@old", "id": "zeo-std@derived"}
        old = snapshot.octal("zeo-std@old/src/file.zeo")
        new = snapshot.octal("zeo-std@derived/src/file.zeo")
        entry.write_bytes(b'zdev_require(ok, "bounds", "' + old + b'", 1);\n')
        out = self.directory / "projected"
        result = snapshot.project_emission(original, out, std)
        self.assertEqual(result["std_diagnostic_locations_updated"], {"zeo_unit_0.c": 1})
        self.assertEqual((out / entry.name).read_bytes(), entry.read_bytes().replace(old, new))
        entry.write_bytes(b'const char *id = "' + old + b'";\n')
        with self.assertRaisesRegex(SystemExit, "Unexpected published Std identity reference"):
            snapshot.project_emission(original, self.directory / "invalid-projection", std)

    def test_authenticates_published_assets_before_projecting_std(self):
        original = self.directory / "published"
        manifest = b'[package]\nname = "zeo-std"\nsource-root = "src"\n'
        assets = []
        for host in snapshot.HOSTS:
            filename = "libuv.lib" if host.startswith("windows-") else "libuv.a"
            name = f"src/native/assets/{host}/{filename}"
            manifest += f'\n[native-assets.{host}]\nlink-inputs = ["{name}"]\n'.encode()
            path = original / name
            path.parent.mkdir(parents=True)
            path.write_bytes(b"!<arch>\n")
            assets.append(name)
        (original / "src/native/assets.sha256").write_text("published checksums", encoding="utf-8")
        (original / "src/native/file.c").write_bytes(self.source)
        (original / "package.toml").write_bytes(manifest)
        lock = {"name": "zeo-std", "content-hash": snapshot.content_hash(snapshot.inventory(original))}
        data, payload = snapshot.published_package(original, lock)
        projected, removed = snapshot.project_std(manifest, data, payload)
        self.assertEqual(tomllib.loads(projected.decode()), {"package": data["package"]})
        self.assertEqual({name for name, value in removed.items() if value != "directory"},
                         {*assets, "src/native/assets.sha256"})
        self.assertEqual((original / "package.toml").read_bytes(), manifest)
        (original / assets[0]).write_bytes(b"tampered original asset")
        with self.assertRaisesRegex(SystemExit, "Locked package integrity mismatch: zeo-std"):
            snapshot.published_package(original, lock)

    def test_archive_is_canonical_and_verifies_after_unpack(self):
        first, second = (self.directory / f"{name}.tar" for name in ("first", "second"))
        snapshot.archive(self.root, first)
        os.utime(self.unit, (12345, 12345))
        if os.name != "nt":
            self.unit.chmod(0o755)
        snapshot.archive(self.root, second)
        self.assertEqual(first.read_bytes(), second.read_bytes())
        unpacked = self.directory / "other root"
        with tarfile.open(first) as tar:
            self.assertEqual(tar.getnames(), ["c", "c/zeo_entry.c", "snapshot.json"])
            for member in tar.getmembers():
                self.assertEqual((member.uid, member.gid, member.mtime), (0, 0, 0))
                self.assertEqual(member.mode, 0o755 if member.isdir() else 0o644)
            tar.extractall(unpacked, filter="data")
        snapshot.verified(unpacked, self.checksum)


if __name__ == "__main__":
    unittest.main()
