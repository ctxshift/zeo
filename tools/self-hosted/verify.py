"""Exercise the host adapters over real CLI and LSP stdio."""

import argparse
import json
import os
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
import unittest
from pathlib import Path

from lsp import read_message

TOOLS = Path(__file__).resolve().parent
REPO = TOOLS.parent.parent


class Client:
    def __init__(self, frontend, transcript, mode, target=None, initialize=True):
        options = [] if target is None else ["--target", target]
        self.process = subprocess.Popen(
            [sys.executable, "-B", TOOLS / "lsp.py", "--frontend", frontend, "--mode", mode, *options],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        )
        self.transcript = transcript
        self.inbox = queue.Queue()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()
        if initialize:
            response = self.request(1, "initialize", {"capabilities": {}})
            assert response["capabilities"]["positionEncoding"] == "utf-16", response

    def read(self):
        try:
            while True:
                self.inbox.put(read_message(self.process.stdout))
        except EOFError:
            self.inbox.put(None)

    def send(self, method, params=None, identifier=None):
        self.batch((method, params, identifier))

    def batch(self, *requests):
        frames = []
        for method, params, identifier in requests:
            message = {"jsonrpc": "2.0", "method": method, "params": params}
            if identifier is not None:
                message["id"] = identifier
            self.transcript.append({"from": "client", "message": message})
            frames.append(json.dumps(message).encode("utf-8"))
        self.process.stdin.write(b"".join(self.frame(body) for body in frames))
        self.process.stdin.flush()

    @staticmethod
    def frame(body):
        return f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body

    def raw(self, body):
        self.transcript.append({"from": "client", "raw": body.decode("utf-8")})
        self.process.stdin.write(self.frame(body))
        self.process.stdin.flush()

    def receive(self, predicate):
        deadline = time.monotonic() + 60
        while True:
            message = self.inbox.get(timeout=max(0, deadline - time.monotonic()))
            assert message is not None, "LSP process closed its output"
            self.transcript.append({"from": "server", "message": message})
            if predicate(message):
                return message

    def request(self, identifier, method, params=None):
        self.send(method, params, identifier)
        return self.receive(lambda message: message.get("id") == identifier)["result"]

    def open(self, path, text=None, version=1):
        if text is None:
            text = path.read_bytes().decode("utf-8")
        self.send("textDocument/didOpen", {"textDocument": {
            "uri": path.as_uri(), "text": text, "version": version, "languageId": "zeo"}})

    def change(self, path, version, *changes):
        self.send("textDocument/didChange", {"textDocument": {
            "uri": path.as_uri(), "version": version}, "contentChanges": changes})

    def issues(self, path, version):
        def matches(message):
            params = message.get("params", {})
            return (message.get("method") == "textDocument/publishDiagnostics"
                    and params.get("uri") == path.as_uri() and params.get("version") == version)

        return self.receive(matches)["params"]["diagnostics"]

    def close(self):
        try:
            self.request(9999, "shutdown")
            self.send("exit")
            assert self.process.wait(timeout=10) == 0
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait(timeout=10)
            self.reader.join(timeout=10)
            self.process.stdin.close()
            self.process.stdout.close()


class SourceTools(unittest.TestCase):
    frontend = None
    output = None
    oracle = None

    def setUp(self):
        self.workspace = tempfile.TemporaryDirectory(prefix="zeo-tools-test-")
        self.addCleanup(self.workspace.cleanup)
        self.root = Path(self.workspace.name).resolve()
        self.transcript = []
        self.addCleanup(self.save)

    def save(self):
        (self.output / f"{self._testMethodName}.json").write_text(
            json.dumps(self.transcript, indent=2), encoding="utf-8")

    def client(self, mode="build", target=None, initialize=True):
        client = Client(self.frontend, self.transcript, mode, target, initialize)
        self.addCleanup(client.close)
        return client

    def cli(self, *args, status=0):
        command = [self.frontend, *args]
        result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=60)
        self.transcript.append({"args": list(map(str, args)), "exit": result.returncode,
                                "stdout": result.stdout, "stderr": result.stderr})
        self.assertEqual(result.returncode, status, result.stderr)
        return result

    def fixture(self):
        shutil.copytree(REPO / "examples/verified-parity", self.root, dirs_exist_ok=True)
        return self.root / "src/encode/flag.zeo", self.root / "src/encode/flag_law.zeo"

    def test_law_formatter_lint_and_graph(self):
        inline, paired = self.fixture()
        source = b'// preserve "format"\r\nlaw paired_true_bit()ensures(bit(true)==1);  \r\n'
        paired.write_bytes(source)
        self.cli("fmt", "--check", paired, status=1)
        self.assertEqual(paired.read_bytes(), source)
        self.cli("fmt", paired)
        after = b'// preserve "format"\r\nlaw paired_true_bit() ensures(bit(true) == 1);\r\n'
        self.assertEqual(paired.read_bytes(), after)
        self.cli("fmt", "--check", self.root / "package.toml")
        if self.oracle:
            reference = self.root / "oracle.zeo"
            reference.write_bytes(source)
            result = subprocess.run([self.oracle, "fmt", reference], capture_output=True, timeout=45)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.transcript.append({"oracle_input": source.decode(), "oracle_output": reference.read_text()})
        inline.write_bytes(inline.read_bytes() + b"  \n")
        args = ("lint", self.root / "package.toml", "--mode", "law", "--diagnostic-format=json")
        warning = json.loads(self.cli(*args).stderr)["diagnostics"]
        self.assertEqual([issue["code"] for issue in warning], ["W0001"])
        self.cli(*args, "--deny-warnings", status=1)
        graph = self.cli("graph", self.root / "package.toml", "--mode", "law").stdout
        self.assertIn("\tlaw\tinline_bit_is_binary\t", graph)
        self.assertIn("\tlaw\tpaired_true_bit\t", graph)

    def test_law_symbols_definition_and_malformed_recovery(self):
        inline, paired = self.fixture()
        client = self.client("law")
        client.open(inline)
        client.issues(inline, 1)
        client.open(paired)
        self.assertEqual(client.issues(paired, 1), [])
        params = {"textDocument": {"uri": paired.as_uri()}}
        symbols = client.request(2, "textDocument/documentSymbol", params)
        self.assertEqual([symbol["name"] for symbol in symbols], ["paired_true_bit"])
        target = client.request(3, "textDocument/definition", {
            **params, "position": {"line": 0, "character": 31}})
        self.assertEqual(target["uri"], inline.as_uri())
        self.assertEqual(target["range"]["start"], {"line": 0, "character": 11})
        broken = '/* 😀 */ law broken() ensures(;\nlaw recovered() ensures(true);\n'
        client.change(paired, 2, {"text": broken})
        diagnostic, = client.issues(paired, 2)
        self.assertEqual(diagnostic["range"]["start"], {"line": 0, "character": broken.index(";") + 1})
        symbols = client.request(4, "textDocument/documentSymbol", params)
        self.assertEqual([symbol["name"] for symbol in symbols], ["recovered"])
        self.assertEqual(client.request(5, "textDocument/formatting", params), [])
        self.assertEqual(paired.read_text().strip(), "law paired_true_bit() ensures(bit(true) == 1);")
        client.change(paired, 3, {"text": paired.read_text()})
        self.assertEqual(client.issues(paired, 3), [])
        wrong_type = "law paired_true_bit() ensures(1);\n"
        client.change(paired, 4, {"text": wrong_type})
        issue, = client.issues(paired, 4)
        self.assertEqual(issue["range"]["start"], {"line": 0, "character": wrong_type.index("1")})
        self.assertIn("bool", issue["message"])
        client.change(paired, 5, {"text": paired.read_text()})
        self.assertEqual(client.issues(paired, 5), [])

    def test_multifile_incremental_overlay(self):
        (self.root / "package.toml").write_text(
            'manifest-version = 1\n[package]\nname = "overlay"\nversion = "0.1.0"\n'
            'source-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
            encoding="utf-8")
        caller, callee = (self.root / "src" / module / "main.zeo" for module in ("app", "data"))
        for file in (caller, callee):
            file.parent.mkdir(parents=True)
        call = b"use data;\nfn main() -> i32 { return data.answer(); }\n"
        body = b"pub fn answer() -> i32 { return 42; }\n"
        caller.write_bytes(call)
        callee.write_bytes(body)
        client = self.client(target="app")
        client.open(caller)
        self.assertEqual(client.issues(caller, 1), [])
        client.open(callee, "pub fn answer() -> i32 { return true; }\n")
        issues = client.issues(callee, 1)
        self.assertEqual(len(issues), 1, issues)
        self.assertEqual(issues[0]["range"]["start"]["character"], 32)
        client.change(callee, 2, {"text": body.decode().replace("answer", "updated")})
        line = call.splitlines()[1]
        start = line.index(b"answer")
        missing, = client.issues(caller, 1)
        self.assertEqual(missing["code"], "E0201")
        self.assertEqual(missing["range"], {
            "start": {"line": 1, "character": line.index(b"data.")},
            "end": {"line": 1, "character": start + len(b"answer")},
        })
        self.assertEqual(client.issues(callee, 2), [])
        client.change(caller, 2, {"range": {"start": {"line": 1, "character": start},
                                             "end": {"line": 1, "character": start + 6}},
                                  "text": "updated"})
        self.assertEqual(client.issues(caller, 2), [])
        params = {"textDocument": {"uri": caller.as_uri()},
                  "position": {"line": 1, "character": start}}
        self.assertEqual(client.request(2, "textDocument/definition", params)["uri"], callee.as_uri())
        client.batch(
            ("textDocument/definition", params, 1),
            ("$/cancelRequest", {"id": True}, None),
            ("$/cancelRequest", {"id": 1}, 16),
        )
        replies = [client.receive(lambda message: message.get("id") in (1, 16)) for _ in range(2)]
        responses = {reply["id"]: reply for reply in replies}
        self.assertEqual(responses[16]["error"]["code"], -32601)
        self.assertEqual(responses[1]["result"]["uri"], callee.as_uri())
        client.send("textDocument/definition", params, 3)
        client.send("$/cancelRequest", {"id": 3})
        self.assertEqual(client.receive(lambda message: message.get("id") == 3)["error"]["code"], -32800)
        self.assertTrue(client.request(4, "textDocument/semanticTokens/full", params)["data"])
        client.batch(
            ("textDocument/definition", params, 7),
            ("textDocument/formatting", params, 8),
            ("textDocument/didChange", {"textDocument": {"uri": caller.as_uri(), "version": 3},
                                        "contentChanges": [{"text": call.decode().replace("answer", "updated")}]}, None),
        )
        first = client.receive(lambda message: message.get("id") in {7, 8})
        self.assertEqual(first["error"]["code"], -32801)
        other = client.receive(lambda message: message.get("id") == (8 if first["id"] == 7 else 7))
        self.assertEqual(other["error"]["code"], -32801)
        self.assertEqual(client.issues(caller, 3), [])
        client.batch(
            ("textDocument/definition", params, 9),
            ("textDocument/formatting", params, 10),
            ("textDocument/didChange", {"textDocument": {"uri": callee.as_uri(), "version": 3},
                                        "contentChanges": [{"text": "// shifted\n" + body.decode().replace("answer", "updated")}]},
             None),
        )
        replies = {}
        for _ in range(2):
            message = client.receive(lambda item: item.get("id") in {9, 10})
            replies[message["id"]] = message
        self.assertEqual(replies[9]["error"]["code"], -32801)
        self.assertIsInstance(replies[10]["result"], list)
        self.assertEqual(client.issues(caller, 3), [])
        self.assertEqual(client.issues(callee, 3), [])
        client.change(caller, 1, {"text": "const stale: i32 = ;"})
        shifted = client.request(5, "textDocument/definition", params)
        self.assertEqual(shifted["uri"], callee.as_uri())
        self.assertEqual(shifted["range"]["start"]["line"], 1)
        private = body.decode().replace("pub fn answer", "private fn updated")
        client.change(callee, 4, {"text": private})
        issue, = client.issues(caller, 3)
        self.assertEqual(issue["relatedInformation"][0]["location"]["uri"], callee.as_uri())
        self.assertIsNone(client.request(6, "textDocument/definition", params))
        self.assertEqual(caller.read_bytes(), call)
        self.assertEqual(callee.read_bytes(), body)
        self.assertFalse((self.root / ".zeo-cache").exists())

    def test_loose_library_and_rejected_format(self):
        path = self.root / "library.zeo"
        path.write_bytes(b"pub fn utility() -> i32 { return 2; }\n")
        self.cli("analyze", path)
        for option in (("--target", "app"), ("--locked",)):
            failure = self.cli("lint", path, *option, "--diagnostic-format=json", status=1)
            self.assertIn("package manifest", json.loads(failure.stderr)["diagnostics"][0]["message"])
        broken = b"const broken: i32 = ;\nfn recovered()->i32 {return 1;}\n"
        path.write_bytes(broken)
        result = self.cli("fmt", path, "--diagnostic-format=json", status=1)
        diagnostics = json.loads(result.stderr)["diagnostics"]
        self.assertEqual(diagnostics[0]["primary"]["byte_start"], broken.index(b";"))
        self.assertEqual(path.read_bytes(), broken)

    def test_native_formatter_preserves_spelling_and_validates_batch(self):
        first = self.root / "a.zeo"
        last = self.root / "z.zeo"
        source = b'// leading  \r\nfn main()->i32{/* inside */ _ = b"\\x41"; return 0;}\r\n'
        malformed = b'const bad: Text = "bad\\q";\n'
        first.write_bytes(source)
        last.write_bytes(malformed)
        result = self.cli("fmt", self.root, "--diagnostic-format=json", status=1)
        issue, = json.loads(result.stderr)["diagnostics"]
        self.assertEqual(issue["code"], "E0001")
        self.assertEqual(Path(issue["primary"]["path"]).resolve(), last)
        self.assertEqual(first.read_bytes(), source)
        self.assertEqual(last.read_bytes(), malformed)
        last.write_bytes(b"const good: i32 = 1;\n")
        self.cli("fmt", self.root, "--check", status=1)
        self.assertEqual(first.read_bytes(), source)
        self.cli("fmt", self.root)
        formatted = first.read_bytes()
        for spelling in (b"// leading  \r\n", b"/* inside */", b'b"\\x41"'):
            self.assertIn(spelling, formatted)
        self.cli("fmt", self.root, "--check")
        self.assertEqual(first.read_bytes(), formatted)

    def test_formatter_aggregates_errors_and_stabilizes_comment_endings(self):
        first = self.root / "a.zeo"
        last = self.root / "z.zeo"
        first.write_bytes(b'const a: Text = "a\\q"; const b: Text = "b\\z";\n')
        last.write_bytes(b'const broken: i32 = ;\n')
        before = {path: path.read_bytes() for path in (first, last)}
        result = self.cli("fmt", self.root, "--diagnostic-format=json", status=1)
        issues = json.loads(result.stderr)["diagnostics"]
        self.assertEqual([issue["code"] for issue in issues], ["E0001"] * 3)
        self.assertCountEqual([(Path(issue["primary"]["path"]).name, issue["primary"]["byte_start"])
                               for issue in issues], [
                              (first.name, before[first].index(b"\\q")),
                              (first.name, before[first].index(b"\\z")),
                              (last.name, before[last].index(b";")),
                          ])
        self.assertEqual({path: path.read_bytes() for path in before}, before)
        first.write_bytes(
            b'derive(Eq) struct Empty {}\n'
            b'fn main()->i32{if (Empty {\n} == Empty {}){return 0;}return 1;}\n'
        )
        last.write_bytes(b'fn main()->i32{return 0;} //hi\r')
        comment = self.root / "comment.zeo"
        comment.write_bytes(b"// retain comment\r")
        self.cli("fmt", self.root)
        self.assertIn(b"//hi\n", last.read_bytes())
        self.assertEqual(comment.read_bytes(), b"// retain comment\n")
        normalized = {path: path.read_bytes() for path in (first, last, comment)}
        self.cli("fmt", self.root, "--check")
        self.assertEqual({path: path.read_bytes() for path in normalized}, normalized)

    def test_formatter_refuses_readonly_and_hardlinked_sources(self):
        first = self.root / "a.zeo"
        last = self.root / "z.zeo"
        alias = self.root / "alias.txt"
        text = b"fn main()->i32{return 0;}\n"
        first.write_bytes(text)
        last.write_bytes(text)
        first_identity = first.stat().st_ino
        last.chmod(0o444)
        try:
            self.cli("fmt", self.root, "--diagnostic-format=json", status=1)
            self.assertEqual(first.read_bytes(), text)
            self.assertEqual(first.stat().st_ino, first_identity)
            self.assertEqual(last.read_bytes(), text)
        finally:
            last.chmod(0o644)
        os.link(last, alias)
        self.cli("fmt", self.root, status=1)
        self.assertEqual(first.read_bytes(), text)
        self.assertEqual(first.stat().st_ino, first_identity)
        self.assertEqual(last.stat().st_ino, alias.stat().st_ino)
        self.assertEqual(last.read_bytes(), text)
        self.assertEqual(sorted(path.name for path in self.root.iterdir()),
                         [first.name, alias.name, last.name])

    @unittest.skipUnless(sys.platform == "win32", "Windows path and sharing semantics")
    def test_formatter_windows_extended_paths_and_locked_batch(self):
        import ctypes
        from ctypes import wintypes

        text = b"fn main()->i32{return 0;}\n"
        first = self.root / "a.zeo"
        last = self.root / "z.zeo"
        first.write_bytes(text)
        last.write_bytes(text)
        stream = Path(f"{first}:formatter-proof")
        stream.write_bytes(b"preserved stream")
        before = first.stat()
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        open_file = kernel.CreateFileW
        open_file.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                              wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
        open_file.restype = wintypes.HANDLE
        close_file = kernel.CloseHandle
        close_file.argtypes = [wintypes.HANDLE]
        generic_read, share_read, open_existing = 0x80000000, 1, 3
        locked = open_file(str(last), generic_read, share_read, None, open_existing, 0, None)
        self.assertNotEqual(locked, ctypes.c_void_p(-1).value)
        try:
            self.cli("fmt", self.root, status=1)
            after = first.stat()
            self.assertEqual((after.st_ino, after.st_mtime_ns), (before.st_ino, before.st_mtime_ns))
            self.assertEqual(first.read_bytes(), text)
            self.assertEqual(last.read_bytes(), text)
            self.assertEqual(stream.read_bytes(), b"preserved stream")
        finally:
            close_file(locked)
        self.cli("fmt", first)
        self.assertEqual(stream.read_bytes(), b"preserved stream")
        directory = self.root / ("x" * (244 - len(str(self.root / "a.zeo")) - 1))
        directory.mkdir()
        long_file = directory / "a.zeo"
        self.assertEqual(len(str(long_file)), 244)
        long_file.write_bytes(text)
        self.cli("fmt", long_file)
        self.cli("fmt", "\\\\?\\" + str(directory), "--check")
        long_file.write_bytes(text)
        self.cli("fmt", "\\\\?\\" + str(directory))
        self.cli("fmt", long_file, "--check")

        extended = Path("\\\\?\\" + str(self.root / ("y" * (272 - len(str(self.root / "a.zeo")) - 1))))
        extended.mkdir()
        extended_file = extended / "a.zeo"
        self.assertGreater(len(str(extended_file)), 260)
        extended_file.write_bytes(text)
        self.cli("fmt", extended)
        self.cli("fmt", extended_file, "--check")

    @unittest.skipUnless(sys.platform == "win32", "Windows path and sharing semantics")
    def test_formatter_windows_ordinary_paths_across_length_boundary(self):
        text = b"fn main()->i32{return 0;}\n"
        formatted = b"fn main() -> i32 {\n    return 0;\n}\n"
        for length in (253, 256, 259, 263, 307):
            with self.subTest(length=length):
                base = self.root / str(length)
                padding = length - len(str(base / "a.zeo")) - 2
                directory = base / ("x" * (padding // 2)) / ("y" * (padding - padding // 2))
                first = directory / "a.zeo"
                self.assertEqual(len(str(first)), length)
                disk = Path("\\\\?\\" + str(directory))
                disk.mkdir(parents=True)
                target = disk / first.name
                readonly = disk / "z.zeo"
                target.write_bytes(text)
                readonly.write_bytes(text)
                dry = self.cli("fmt", first, "--check", status=1)
                self.assertEqual(dry.stdout.strip(), str(first))
                self.assertEqual(target.read_bytes(), text)
                readonly.chmod(0o444)
                try:
                    self.cli("fmt", directory, "--diagnostic-format=json", status=1)
                    self.assertEqual(target.read_bytes(), text)
                    self.assertEqual(readonly.read_bytes(), text)
                    self.assertEqual(target.stat().st_nlink, 1)
                    self.assertEqual(readonly.stat().st_nlink, 1)
                    self.assertCountEqual([entry.name for entry in disk.iterdir()], ["a.zeo", "z.zeo"])
                finally:
                    readonly.chmod(0o644)
                self.cli("fmt", first)
                self.cli("fmt", directory)
                self.cli("fmt", directory, "--check")
                self.assertEqual(target.read_bytes(), formatted)
                self.assertEqual(readonly.read_bytes(), formatted)
                self.assertEqual(target.stat().st_nlink, 1)
                self.assertEqual(readonly.stat().st_nlink, 1)
                self.assertCountEqual([entry.name for entry in disk.iterdir()], ["a.zeo", "z.zeo"])

    def test_package_test_filter_accepts_literal_output_flag(self):
        fixture = self.root / "filter.zeo"
        fixture.write_bytes(b'test "read-only" {}\ntest "other" {}\n')
        result = self.cli("test", fixture, "--list", "--filter", "-o", "--diagnostic-format=json")
        self.assertEqual([line.partition(" (")[0] for line in result.stdout.splitlines() if line],
                         ["read-only"])

    def test_diagnostic_options_and_package_analysis_order(self):
        self.fixture()
        manifest = self.root / "package.toml"
        for command in ("check", "analyze", "resolve", "index", "lint", "graph"):
            for tail in (("--diagnostic-format",), ("--diagnostic-format", "--locked"),
                         ("--diagnostic-format=invalid",),
                         ("--diagnostic-format=json", "--diagnostic-format=human"),
                         ("--package-cache", "--locked"), ("--target", "--locked")):
                with self.subTest(command=command, tail=tail):
                    self.cli(command, manifest, *tail, status=1)
            bad_target = self.cli(command, manifest, "--diagnostic-format", "json",
                                  "--target", "missing", status=1)
            self.assertEqual(len(json.loads(bad_target.stderr)["diagnostics"]), 1)
        self.cli("lint", manifest, "--package-cache", "--deny-warnings", status=1)
        missing_cache = self.cli("build", manifest, "--package-cache", "-o", self.root / "app.exe",
                                 "--diagnostic-format=json", status=1)
        self.assertIn("missing option value", json.loads(missing_cache.stderr)["diagnostics"][0]["message"])
        self.assertFalse((self.root / "app.exe").exists())
        self.cli("lint", manifest, "--package-cache", "-o", status=1)
        self.cli("analyze", "--target", "app", manifest)
        loose = self.root / "library.zeo"
        loose.write_bytes(b"pub fn helper() -> i32 { return 0; }\n")
        self.cli("analyze", "--target-pointer-bits", "64", loose, "--diagnostic-format=json")

    def test_lint_checks_every_build_target_and_its_tests(self):
        manifest = self.root / "package.toml"
        manifest.write_text(
            'manifest-version = 1\n[package]\nname = "lint-fixture"\nversion = "0.1.0"\n'
            'source-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n'
            '[targets.lib]\nkind = "static-library"\nroot-module = "lib"\n'
            '[targets.integration]\nkind = "executable"\nroot-module = "integration"\n'
            'integration-test = true\n', encoding="utf-8",
        )
        for path in ("app", "lib", "integration"):
            (self.root / "src" / path).mkdir(parents=True)
        app = self.root / "src/app/main.zeo"
        app.write_text("fn main() -> i32 { return 0; }\n", encoding="utf-8")
        lib = self.root / "src/lib/lib.zeo"
        lib.write_text("export C fn helper() -> i32 { return 0; }  \n", encoding="utf-8")
        integration = self.root / "src/integration/main.zeo"
        integration.write_text("fn main() -> i32 { return 0; }\n", encoding="utf-8")
        args = ("lint", manifest, "--diagnostic-format=json")
        warnings = json.loads(self.cli(*args, "--deny-warnings", status=1).stderr)["diagnostics"]
        self.assertEqual([warning["code"] for warning in warnings], ["W0001"])
        self.assertEqual(Path(warnings[0]["primary"]["path"]).resolve(), lib)
        self.cli(*args, "--target", "app", "--deny-warnings")
        app.write_text("fn helper() -> i32 { return 0; }\n", encoding="utf-8")
        self.cli(*args, "--target", "app", status=1)
        app.write_text("fn main() -> i32 { return 0; }\n", encoding="utf-8")
        paired = app.with_name("main_test.zeo")
        paired.write_text('test "bad" { const invalid: i32 = true; }\n', encoding="utf-8")
        self.cli(*args, "--target", "app", status=1)
        paired.unlink()
        integration.write_text("fn main() -> i32 { return true; }\n", encoding="utf-8")
        self.cli(*args, status=1)
        self.cli(*args, "--target", "app", "--deny-warnings")

    def test_manifest_format_roots_and_empty_declaration(self):
        package = self.root / "package"
        inside = package / "src" / "sibling.zeo"
        outside = self.root / "outside" / "nested" / "outside.zeo"
        unformatted = b"struct Empty {\n}\nfn main()->i32{return 0;}\n"
        for path in (inside, outside):
            path.parent.mkdir(parents=True)
            path.write_bytes(unformatted)
        link = package / "link"
        if sys.platform == "win32":
            subprocess.run(["cmd.exe", "/c", "mklink", "/J", str(link), str(outside.parent.parent)],
                           check=True, capture_output=True)
        else:
            link.symlink_to(outside.parent.parent, target_is_directory=True)
        manifest = package / "package.toml"
        invalid_roots = (json.dumps("../outside/nested"), json.dumps(str(outside.parent)),
                         '"link/nested"', "false", '"unterminated')
        for field in ("", 'source_root = "other"', *(f"source-root = {root}" for root in invalid_roots)):
            with self.subTest(field=field):
                manifest.write_text(f"[package]\n{field}\n", encoding="utf-8")
                response = self.cli("fmt", manifest, "--diagnostic-format=json", status=1)
                self.assertEqual(json.loads(response.stderr)["diagnostics"][0]["code"], "ETOOL")
                self.assertEqual(inside.read_bytes(), unformatted)
                self.assertEqual(outside.read_bytes(), unformatted)
        for collision in ('[[package]]\nsource-root = "src"\n', 'source-root.dir = "nested"\n'):
            manifest.write_text('[package]\nsource-root = "src"\n' + collision, encoding="utf-8")
            self.cli("fmt", manifest, "--diagnostic-format=json", status=1)
            self.assertEqual(inside.read_bytes(), unformatted)
            self.assertEqual(outside.read_bytes(), unformatted)
        for parent in ('package = {source-root = "other"}', "package = 1", 'package.name = "other"'):
            with self.subTest(parent=parent):
                manifest.write_text(parent + '\n[package]\nsource-root = "src"\n', encoding="utf-8")
                response = self.cli("fmt", manifest, "--diagnostic-format=json", status=1)
                self.assertEqual(json.loads(response.stderr)["diagnostics"][0]["code"], "ETOOL")
                self.assertEqual(inside.read_bytes(), unformatted)
                self.assertEqual(outside.read_bytes(), unformatted)
        manifest.write_text('[package]\nsource-root = "src"\n', encoding="utf-8")
        self.cli("fmt", manifest)
        self.assertEqual(inside.read_bytes(), b"struct Empty {}\nfn main() -> i32 {\n    return 0;\n}\n")
        self.cli("fmt", manifest, "--check")
        inside.write_bytes(unformatted)
        nested_link = inside.parent / "zlinked"
        if sys.platform == "win32":
            subprocess.run(["cmd.exe", "/c", "mklink", "/J", str(nested_link), str(outside.parent)],
                           check=True, capture_output=True)
        else:
            nested_link.symlink_to(outside.parent, target_is_directory=True)
        self.cli("fmt", manifest, "--diagnostic-format=json", status=1)
        self.cli("fmt", nested_link / outside.name, "--diagnostic-format=json", status=1)
        self.assertEqual(inside.read_bytes(), unformatted)
        self.assertEqual(outside.read_bytes(), unformatted)

    def test_missing_specialized_import(self):
        self.fixture()
        app = self.root / "src/app/main.zeo"
        app.write_bytes(b"use encode;\nfn main() -> i32 { return encode.missing::<i32>(3); }\n")
        for command in ("analyze", "graph"):
            response = self.cli(command, self.root / "package.toml", "--diagnostic-format=json", status=1)
            item, = json.loads(response.stderr)["diagnostics"]
            self.assertIn("specialization", item["message"])
            self.assertEqual(item["code"], "E0302")
            self.assertEqual(Path(item["primary"]["path"]).resolve(), app)
            self.assertEqual((item["primary"]["byte_start"], item["primary"]["byte_end"]), (38, 52))
        client = self.client("build")
        client.open(app)
        item, = client.issues(app, 1)
        self.assertEqual(item["range"], {"start": {"line": 1, "character": 26},
                                         "end": {"line": 1, "character": 40}})

    def test_closed_sibling_syntax(self):
        inline, paired = self.fixture()
        paired.write_bytes(b"law bad() ensures(;")
        for command in ("analyze", "graph"):
            response = self.cli(command, self.root / "package.toml", "--mode", "law",
                                "--diagnostic-format=json", status=1)
            item, = json.loads(response.stderr)["diagnostics"]
            self.assertEqual(item["code"], "E0001")
            primary = item["primary"]
            self.assertEqual(Path(primary["path"]).resolve(), paired)
            self.assertEqual((primary["byte_start"], primary["byte_end"]), (18, 19))
        client = self.client("law")
        client.open(inline)
        self.assertEqual(client.issues(inline, 1), [])
        client.open(paired)
        item, = client.issues(paired, 1)
        self.assertEqual(item["code"], "E0001")
        self.assertEqual(item["range"], {"start": {"line": 0, "character": 18},
                                         "end": {"line": 0, "character": 19}})

    def test_snapshot_preserves_source_directories(self):
        client = self.client()
        for name in ("src", "target/custom"):
            package = self.root / name.replace("/", "-")
            source = package / name
            app = source / "app" / "main.zeo"
            app.parent.mkdir(parents=True)
            (package / "package.toml").write_text(
                f'manifest-version = 1\n[package]\nname = "example"\nversion = "0.1.0"\n'
                f'source-root = "{name}"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
                encoding="utf-8")
            modules = ("build", "target", "node_modules")
            for index, module in enumerate(modules):
                path = source / module / "value.zeo"
                path.parent.mkdir()
                path.write_text(f"pub fn value() -> i32 {{ return {index}; }}\n", encoding="utf-8")
            app.write_text("".join(f"use {module};\n" for module in modules)
                           + "fn main() -> i32 { return build.value() + target.value() + node_modules.value(); }\n",
                           encoding="utf-8")
            begin = app.read_bytes().splitlines()[3].index(b"build.value")
            client.open(app)
            self.assertEqual(client.issues(app, 1), [])
            target = client.request(10 + len(name), "textDocument/definition",
                                    {"textDocument": {"uri": app.as_uri()},
                                     "position": {"line": 3, "character": begin}})
            self.assertEqual(target["uri"], (source / "build" / "value.zeo").as_uri())

    def test_protocol_and_line_endings(self):
        client = self.client(initialize=False)
        client.raw(b'{"jsonrpc":')
        self.assertEqual(client.receive(lambda item: "error" in item)["error"]["code"], -32700)
        client.raw(b"null")
        self.assertEqual(client.receive(lambda item: "error" in item)["error"]["code"], -32600)
        client.send("textDocument/formatting", {}, 10)
        self.assertEqual(client.receive(lambda item: item.get("id") == 10)["error"]["code"], -32002)
        client.request(1, "initialize", {"capabilities": {}})
        for index, newline in enumerate(("\r", "\r\n"), 20):
            path = self.root / f"lines{index}.zeo"
            original = f"/* \U0001f600 */{newline}pub fn utility() -> i32 {{ return 2; }}{newline}"
            path.write_bytes(original.encode("utf-8"))
            client.open(path)
            self.assertEqual(client.issues(path, 1), [])
            params = {"textDocument": {"uri": path.as_uri()}}
            client.send("textDocument/definition", {**params, "position": None}, index)
            self.assertEqual(client.receive(lambda item: item.get("id") == index)["error"]["code"], -32602)
            client.change(path, 2, {"range": {"start": {"line": 0, "character": 0},
                                             "end": {"line": 0, "character": 9999}},
                                    "text": "/* replaced */"})
            self.assertEqual(client.issues(path, 2), [])
            symbol, = client.request(index + 10, "textDocument/documentSymbol", params)
            self.assertEqual(symbol["selectionRange"]["start"], {"line": 1, "character": 7})
            self.assertEqual(path.read_bytes(), original.encode("utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontend", required=True, type=Path)
    parser.add_argument("--oracle", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--examples", action="store_true",
                        help="also record the checked-in example corpus and its parity failures")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    SourceTools.frontend = args.frontend.resolve(strict=True)
    SourceTools.oracle = args.oracle.resolve(strict=True) if args.oracle else None
    SourceTools.output = args.out
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(SourceTools)
    passed = unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful()
    if args.examples:
        examples_stable = examples(SourceTools.frontend, args.out, SourceTools.oracle)
        passed = passed and examples_stable
    return not passed


def examples(frontend, output, oracle):
    """Replay the Rust LSP example corpus shape and retain candidate differences."""
    root = REPO / "examples"
    jobs = [(path, False) for path in sorted(root.glob("*.zeo"))]
    exclusions = {"vendor", "build", "target", ".zeo-packages", ".zeo-cache"}
    for manifest in sorted(root.glob("*/package.toml")):
        package = manifest.parent
        if (package / "vendor.json").is_file() and not (package / "src/vendor").is_dir():
            continue
        # Proof-only roots have a separate law-mode test in the focused corpus.
        config = tomllib.loads(manifest.read_text(encoding="utf-8"))
        source_root = package / config["package"].get("source-root", "src")
        law_roots = [source_root.joinpath(*target["root-module"].split("."))
                     for target in config.get("law-targets", {}).values()]
        jobs.extend((path, True) for path in sorted(package.rglob("*.zeo"))
                    if not exclusions.intersection(path.relative_to(package).parts)
                    and not any(path.is_relative_to(law) for law in law_roots))
    report = []
    transcript = []
    client = Client(frontend, transcript, "build")
    try:
        for index, (path, packaged) in enumerate(jobs, 2):
            first_message = len(transcript)
            client.open(path)
            issues = client.issues(path, 1)
            if packaged:
                client.change(path, 2, {"text": path.read_bytes().decode("utf-8")})
                warm = client.issues(path, 2)
                passed = not issues and not warm
            else:
                tokens = client.request(index, "textDocument/semanticTokens/full",
                                        {"textDocument": {"uri": path.as_uri()}})
                passed = not issues and bool(tokens["data"])
            workspace = [entry["message"]["params"]["message"] for entry in transcript[first_message:]
                         if entry["from"] == "server"
                         and entry["message"].get("method") == "window/logMessage"]
            client.send("textDocument/didClose", {"textDocument": {"uri": path.as_uri()}})
            layout = format_example(frontend, path, oracle)
            report.append({"path": path.relative_to(REPO).as_posix(), "passed": passed and not workspace,
                           "format": layout, "diagnostics": issues, "workspace_errors": workspace,
                           **({"warm_diagnostics": warm} if packaged else {})})
    finally:
        client.close()
        (output / "examples-summary.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        (output / "examples-stdio.json").write_text(json.dumps(transcript, indent=2), encoding="utf-8")
    print(f"Self-hosted LSP examples: {sum(item['passed'] for item in report)}/{len(jobs)} clean")
    stable = sum(item["format"]["passed"] for item in report)
    print(f"Self-hosted formatter examples: {stable}/{len(jobs)} stable")
    if oracle:
        same = sum(item["format"].get("oracle_matches") is True for item in report)
        print(f"Rust formatter layout matches: {same}/{len(jobs)}")
    return bool(jobs) and stable == len(jobs)


def format_example(frontend, path, oracle):
    with tempfile.TemporaryDirectory(prefix="zeo-format-example-") as directory:
        fixture = Path(directory) / path.name
        original = path.read_bytes()
        fixture.write_bytes(original)
        fmt = [frontend, "fmt", fixture, "--diagnostic-format=json"]
        result = subprocess.run(fmt, capture_output=True, timeout=45)
        if result.returncode != 0:
            return {"passed": False, "exit": result.returncode,
                    "diagnostics": result.stderr.decode("utf-8", errors="replace")}
        after = fixture.read_bytes()
        check = subprocess.run([*fmt[:-1], "--check", fmt[-1]], capture_output=True, timeout=45)
        record = {"passed": check.returncode == 0 and fixture.read_bytes() == after,
                  "changed": original != after,
                  "diagnostics": check.stderr.decode("utf-8", errors="replace")}
        if oracle:
            fixture.write_bytes(original)
            result = subprocess.run([oracle, "fmt", fixture], capture_output=True, timeout=45)
            if result.returncode == 0:
                record["oracle_matches"] = fixture.read_bytes() == after
            else:
                record["oracle_exit"] = result.returncode
                record["oracle_diagnostics"] = result.stderr.decode("utf-8", errors="replace")
        return record


if __name__ == "__main__":
    sys.exit(main())
