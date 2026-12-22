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
    def __init__(self, frontend, transcript, mode, target=None, initialize=True, native_server=None):
        options = [] if target is None else ["--target", target]
        if native_server:
            self.runtime = tempfile.TemporaryDirectory(prefix="zeo-lsp-installed-")
            system = os.environ.get("SystemRoot", "")
            env = {"PATH": str(Path(system) / "System32") if os.name == "nt" else self.runtime.name}
            if os.name == "nt":
                env.update(SystemRoot=system, WINDIR=system)
            command = [native_server, "--mode", mode, *options]
            process_options = {"cwd": self.runtime.name, "env": env}
        else:
            self.runtime = None
            command = [sys.executable, "-B", TOOLS / "lsp.py", "--frontend", frontend, "--mode", mode, *options]
            process_options = {}
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, **process_options)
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
            if self.process.poll() is None:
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
            if self.runtime:
                self.runtime.cleanup()


class SourceTools(unittest.TestCase):
    frontend = None
    output = None
    oracle = None
    native_server = None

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
        client = Client(self.frontend, self.transcript, mode, target, initialize, self.native_server)
        self.addCleanup(client.close)
        return client

    def cli(self, *args, status=0):
        command = [self.frontend, *args]
        result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=60)
        self.transcript.append({"args": list(map(str, args)), "exit": result.returncode,
                                "stdout": result.stdout, "stderr": result.stderr})
        self.assertEqual(result.returncode, status, result.stderr)
        return result

    def test_native_lifecycle_aliases_and_shutdown_order(self):
        if not self.native_server:
            self.skipTest("native server lifecycle controls")
        client = self.client(initialize=False)
        path = self.root / "sample.zeo"
        uri = path.as_uri()
        alias = uri.replace("sample.zeo", "s%61mple.zeo")
        params = {"textDocument": {"uri": alias}}
        client.send("initialize", 42, 2)
        self.assertEqual(client.receive(lambda msg: msg.get("id") == 2)["error"]["code"], -32602)
        client.request(1, "initialize", {"capabilities": {}})
        client.send("shutdown", 42, 3)
        self.assertEqual(client.receive(lambda msg: msg.get("id") == 3)["error"]["code"], -32602)
        client.open(path, "fn before() -> i32 { return 1; }\n")
        self.assertEqual(client.issues(path, 1), [])
        client.send("textDocument/didChange", {
            "textDocument": {"uri": alias, "version": 2}, "contentChanges": None,
        })
        client.send("textDocument/didChange", {
            "textDocument": {"uri": alias, "version": 2},
            "contentChanges": [{"text": "fn after() -> i32 { return 2; }\n"}],
        })
        self.assertEqual(client.issues(path, 2), [])
        symbols = client.request(4, "textDocument/documentSymbol", params)
        self.assertEqual([symbol["name"] for symbol in symbols], ["after"])
        client.send("textDocument/didClose", params)
        cleared = client.receive(lambda msg: msg.get("method") == "textDocument/publishDiagnostics")
        self.assertEqual(cleared["params"], {"uri": uri, "diagnostics": []})
        self.assertIsNone(client.request(5, "textDocument/documentSymbol", {"textDocument": {"uri": uri}}))
        client.open(path, "fn pending() -> i32 { return 3; }\n")
        self.assertEqual(client.issues(path, 1), [])
        identifiers = set(range(100, 140))
        client.batch(*[("textDocument/documentSymbol", params, i) for i in sorted(identifiers)],
                     ("shutdown", None, 99), ("exit", None, None))
        seen = set()
        try:
            while True:
                message = client.receive(lambda msg: "id" in msg)
                if message["id"] == 99:
                    self.assertIsNone(message["result"])
                    break
                self.assertIn(message["id"], identifiers - seen)
                seen.add(message["id"])
                if "error" in message:
                    self.assertEqual(message["error"]["code"], -32800)
                else:
                    self.assertEqual(message["result"][0]["name"], "pending")
            self.assertEqual(seen, identifiers)
            self.assertEqual(client.process.wait(timeout=10), 0)
        finally:
            if client.process.poll() is None:
                client.process.kill()
                client.process.wait(timeout=10)

    def test_native_cancellation_across_notification_burst(self):
        if not self.native_server:
            self.skipTest("native request queue control")
        client = self.client()
        path = self.root / "busy.zeo"
        client.open(path, "".join(f"fn f{i}() -> i32 {{ return {i}; }}\n" for i in range(800)))
        self.assertEqual(client.issues(path, 1), [])
        params = {"textDocument": {"uri": path.as_uri()}}
        client.batch(("textDocument/documentSymbol", params, 2),
                     *[("$/setTrace", {"value": "off"}, None)] * 260,
                     ("$/cancelRequest", {"id": 2}, None))
        self.assertEqual(client.receive(lambda msg: msg.get("id") == 2)["error"]["code"], -32800)
        symbols = client.request(3, "textDocument/documentSymbol", params)
        self.assertEqual(len(symbols), 800)
        self.assertEqual(symbols[-1]["selectionRange"]["start"], {"line": 799, "character": 3})

    def test_overlay_in_virtual_module_with_normalized_source_root(self):
        for source_root, qualifier in (("./src", "data"), ("src/", "demo.data")):
            with self.subTest(source_root=source_root):
                workspace = self.root / qualifier
                main = workspace / "src/app/main.zeo"
                closed = main.with_name("helper.zeo")
                virtual = workspace / "src/data/value.zeo"
                main.parent.mkdir(parents=True)
                namespace = 'namespace = "demo"\n' if qualifier == "demo.data" else ""
                (workspace / "package.toml").write_text(
                    f'manifest-version = 1\n[package]\nname = "overlay"\nversion = "0.1.0"\n'
                    f'source-root = "{source_root}"\n{namespace}[targets.app]\nkind = "executable"\nroot-module = "app"\n',
                    encoding="utf-8",
                )
                imported = qualifier.split(".")[0]
                line = f"fn main() -> i32 {{ return helper() + {qualifier}.answer(); }}"
                main.write_text(f"use {imported};\n{line}\n", encoding="utf-8")
                closed.write_text("fn helper() -> i32 { return 1; }\n", encoding="utf-8")
                client = self.client()
                client.open(main)
                client.issues(main, 1)
                client.open(virtual, "pub fn answer() -> i32 { return 42; }\n")
                self.assertEqual(client.issues(main, 1), [])
                client.change(virtual, 2, {"text": "pub fn answer() -> i32 { return true; }\n"})
                issue, = client.issues(virtual, 2)
                self.assertEqual(issue["range"]["start"], {"line": 0, "character": 32})
                target = client.request(2, "textDocument/definition", {
                    "textDocument": {"uri": main.as_uri()},
                    "position": {"line": 1, "character": line.index("answer")},
                })
                self.assertEqual(target["uri"], virtual.as_uri())
                self.assertFalse(virtual.parent.exists())
                self.assertFalse((workspace / ".zeo-cache").exists())

    def test_virtual_namespace_discovers_descendants_without_prefix_siblings(self):
        (self.root / "package.toml").write_text(
            'manifest-version = 1\n[package]\nname = "overlay"\nversion = "0.1.0"\n'
            'source-root = "src"\nnamespace = "demo"\n'
            '[targets.app]\nkind = "executable"\nroot-module = "app"\n',
            encoding="utf-8",
        )
        main = self.root / "src/app/main.zeo"
        virtual = self.root / "src/layer/data/value.zeo"
        sibling = self.root / "src-shadow/layer/data/value.zeo"
        text = "use demo;\nfn main() -> i32 { return demo.layer.data.answer(); }\n"
        body = "pub fn answer() -> i32 { return 42; }\n"
        client = self.client()
        client.open(sibling, body)
        client.issues(sibling, 1)
        client.open(main, text)
        client.issues(main, 1)
        params = {"textDocument": {"uri": main.as_uri()},
                  "position": {"line": 1, "character": text.splitlines()[1].index("answer")}}
        self.assertIsNone(client.request(2, "textDocument/definition", params))

        client.open(virtual, body)
        self.assertEqual(client.issues(main, 1), [])
        target = client.request(3, "textDocument/definition", params)
        self.assertIsNotNone(target, "the unsaved namespace should resolve the descendant")
        self.assertEqual(target["uri"], virtual.as_uri())
        client.change(virtual, 2, {"text": body.replace("42", "true")})
        issue, = client.issues(virtual, 2)
        self.assertEqual(issue["code"], "E0301")
        self.assertIn("bool", issue["message"])

        direct = text.replace(".layer.data", "")
        client.change(main, 2, {"text": direct})
        self.assertTrue(client.issues(main, 2))
        params["position"]["character"] = direct.splitlines()[1].index("answer")
        self.assertIsNone(client.request(4, "textDocument/definition", params))
        self.assertFalse((self.root / "src").exists())
        self.assertFalse((self.root / "src-shadow").exists())

    def test_native_rejected_initialize_keeps_settings_uncommitted(self):
        if not self.native_server:
            self.skipTest("native initialize settings control")
        failures = [
            {"rootUri": None, "initializationOptions": {"manifest": "missing.toml", "pointerBits": 17}},
            {"rootUri": "untitled:invalid-root",
             "initializationOptions": {"manifest": "missing.toml", "pointerBits": 16}},
        ]
        for index, params in enumerate(failures):
            with self.subTest(params=params):
                client = self.client(initialize=False)
                client.send("initialize", params, 2)
                self.assertEqual(client.receive(lambda msg: msg.get("id") == 2)["error"]["code"], -32602)
                if index == 0:
                    client.raw(b'{"jsonrpc":"2.0","method":"initialize","params":null,"id":1}')
                    initialized = client.receive(lambda msg: msg.get("id") == 1)["result"]
                else:
                    initialized = client.request(1, "initialize", {"initializationOptions": None})
                self.assertIn("capabilities", initialized)
                path = self.root / f"retry-{index}.zeo"
                client.open(path, "fn main() -> i32 { const wide: usize = 65536; return false; }\n")
                issue, = client.issues(path, 1)
                self.assertEqual(issue["code"], "E0301")
                self.assertIn("bool", issue["message"])

    def test_virtual_workspace_analyzes_loose_and_untitled_documents(self):
        workspaces = [
            {"rootUri": "memfs:/project"},
            {"rootUri": None, "workspaceFolders": [{"uri": "memfs:/project", "name": "project"}]},
        ]
        for workspace in workspaces:
            with self.subTest(workspace=workspace):
                client = self.client(initialize=False)
                client.send("initialize", {**workspace, "capabilities": {}}, 1)
                initialized = client.receive(lambda msg: msg.get("id") == 1)
                if "error" in initialized:
                    client.request(2, "initialize", {"capabilities": {}})
                self.assertIn("result", initialized)

                loose = self.root / "loose.zeo"
                text = "fn main() -> i32 { return false; }\n"
                client.open(loose, text)
                issue, = client.issues(loose, 1)
                self.assertEqual(issue["code"], "E0301")

                if self.native_server:
                    untitled = "untitled:sample.zeo"
                    client.send("textDocument/didOpen", {"textDocument": {
                        "uri": untitled, "languageId": "zeo", "version": 1, "text": text,
                    }})
                    published = client.receive(lambda msg: msg.get("method") == "textDocument/publishDiagnostics"
                                               and msg["params"]["uri"] == untitled)
                    issue, = published["params"]["diagnostics"]
                    self.assertEqual(issue["code"], "E0301")

    def test_native_virtual_workspace_manifest_requires_root_only_for_relative_paths(self):
        if not self.native_server:
            self.skipTest("native workspace manifest options control")
        manifest = self.root / "package.toml"
        manifest.write_text(
            'manifest-version = 1\n[package]\nname = "project"\nversion = "0.1.0"\n'
            'source-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
            encoding="utf-8",
        )
        main = self.root / "src/app/main.zeo"
        main.parent.mkdir(parents=True)
        sibling = main.with_name("answer.zeo")
        sibling.write_text("fn answer() -> i32 { return 42; }\n", encoding="utf-8")
        text = "fn main() -> i32 { return answer(); }\n"
        main.write_text(text, encoding="utf-8")
        workspaces = [
            {"rootUri": "memfs:/project"},
            {"rootUri": None, "workspaceFolders": [{"uri": "memfs:/project", "name": "project"}]},
        ]
        for workspace in workspaces:
            with self.subTest(workspace=workspace):
                client = self.client(initialize=False)
                path = str(manifest) if "workspaceFolders" in workspace else manifest.as_posix()
                for identifier, options in (
                    (1, {"manifest": "package.toml", "target": "missing", "pointerBits": 16}),
                    (2, {"manifest": path, "pointerBits": 17}),
                ):
                    client.send("initialize", {**workspace, "initializationOptions": options}, identifier)
                    reply = client.receive(lambda msg: msg.get("id") == identifier)
                    self.assertEqual(reply["error"]["code"], -32602)

                client.send("initialize", {**workspace, "initializationOptions": {
                    "manifest": path, "target": "app",
                }}, 3)
                initialized = client.receive(lambda msg: msg.get("id") == 3)
                if "error" in initialized:
                    client.request(4, "initialize", {"capabilities": {}})
                self.assertIn("result", initialized)
                client.open(main)
                self.assertEqual(client.issues(main, 1), [])
                result = client.request(5, "textDocument/definition", {
                    "textDocument": {"uri": main.as_uri()},
                    "position": {"line": 0, "character": text.index("answer")},
                })
                self.assertIsNotNone(result)
                self.assertEqual(result["uri"], sibling.as_uri())
                client.change(main, 2, {"text": "fn main() -> i32 { const wide: usize = 65536; return false; }\n"})
                issue, = client.issues(main, 2)
                self.assertEqual(issue["code"], "E0301")
                self.assertIn("bool", issue["message"])

    def test_native_virtual_workspace_manifest_qualification(self):
        if not self.native_server:
            self.skipTest("native manifest path controls")
        workspaces = [
            {"rootUri": "memfs:/project"},
            {"rootUri": None, "workspaceFolders": [{"uri": "memfs:/project", "name": "project"}]},
        ]
        if os.name == "nt":
            rejected = (
                "C:package.toml", "C:", "/package.toml", r"\package.toml",
                "1:/package.toml", "//server", "//server/", r"\\server",
                r"\\server\\package.toml", r"\\?\UNC\server", r"\\?\C:package.toml",
            )
            accepted = (
                "C:/project/package.toml", r"C:\project\package.toml",
                "//server/share/package.toml", r"\\server\share\package.toml",
                r"\\?\C:\project\package.toml", r"\\?\UNC\server\share\package.toml",
            )
        else:
            rejected = ("C:package.toml", r"\package.toml")
            accepted = ("/project/package.toml",)
        for workspace in workspaces:
            for path in rejected:
                with self.subTest(workspace=workspace, rejected=path):
                    client = self.client(initialize=False)
                    client.send("initialize", {**workspace, "initializationOptions": {
                        "manifest": path, "target": "missing", "pointerBits": 16,
                    }}, 1)
                    reply = client.receive(lambda msg: msg.get("id") == 1)
                    self.assertEqual(reply.get("error", {}).get("code"), -32602)
                    client.request(2, "initialize", workspace)
                    loose = self.root / "loose.zeo"
                    client.open(loose, "fn main() -> i32 { const wide: usize = 65536; return false; }\n")
                    issue, = client.issues(loose, 1)
                    self.assertEqual(issue["code"], "E0301")
                    self.assertIn("bool", issue["message"])
            for path in accepted:
                with self.subTest(workspace=workspace, accepted=path):
                    client = self.client(initialize=False)
                    # Initialization only validates path shape. No UNC filesystem access is needed.
                    client.request(1, "initialize", {**workspace, "initializationOptions": {"manifest": path}})

    def test_native_workspace_relative_package_cache(self):
        if not self.native_server:
            self.skipTest("native workspace settings control")
        compiler = REPO / "compiler"
        fixture = REPO / "target/selfhost-inputs/packages/zeo"
        if not (fixture / "zeo-core/0.2.7/package.toml").is_file() or not (
            fixture / "zeo-std/0.2.11/package.toml"
        ).is_file():
            self.skipTest("pinned core and std cache fixtures are unavailable")
        workspace = self.root / "workspace"
        package = workspace / "nested"
        source = package / "src/driver"
        source.mkdir(parents=True)
        for name in ("package.toml", "package.lock"):
            shutil.copyfile(compiler / name, package / name)
        shutil.copytree(fixture, package / "store/zeo")
        main = source / "main.zeo"
        sibling = source / "answer.zeo"
        text = "fn main() -> i32 { return answer(); }\n"
        main.write_text(text, encoding="utf-8")
        sibling.write_text("fn answer() -> i32 { return 42; }\n", encoding="utf-8")
        params = {"textDocument": {"uri": main.as_uri()},
                  "position": {"line": 0, "character": text.index("answer")}}
        for manifest in ("", "nested/package.toml"):
            with self.subTest(manifest=manifest):
                client = self.client(initialize=False)
                client.request(1, "initialize", {
                    "capabilities": {}, "rootUri": None,
                    "workspaceFolders": [{"uri": workspace.as_uri(), "name": "workspace"}],
                    "initializationOptions": {"manifest": manifest, "packageCache": "store", "target": "zeo-dev"},
                })
                client.open(main)
                self.assertEqual(client.issues(main, 1), [])
                target = client.request(2, "textDocument/definition", params)
                self.assertIsNotNone(target, "the registry cache should resolve from the manifest directory")
                self.assertEqual(target["uri"], sibling.as_uri())
        self.assertFalse((package / ".zeo-cache").exists())

    def test_native_manifest_creation_removal_and_workspace_options(self):
        if not self.native_server:
            self.skipTest("native workspace settings and watcher controls")
        project = self.root / "nested"
        main = project / "src/app/main.zeo"
        main.parent.mkdir(parents=True)
        sibling = main.with_name("answer.zeo")
        sibling.write_text("fn answer() -> i32 { return 42; }\n", encoding="utf-8")
        text = "fn main() -> i32 { return answer(); }\n"
        main.write_text(text, encoding="utf-8")
        manifest = project / "package.toml"
        config = ('manifest-version = 1\n[package]\nname = "nested"\nversion = "0.1.0"\n'
                  'source-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n')
        params = {"textDocument": {"uri": main.as_uri()},
                  "position": {"line": 0, "character": text.index("answer")}}
        client = self.client()
        client.open(main)
        self.assertTrue(client.issues(main, 1))
        manifest.write_text(config, encoding="utf-8")
        client.send("workspace/didChangeWatchedFiles", {"changes": [{"uri": manifest.as_uri(), "type": 1}]})
        self.assertEqual(client.issues(main, 1), [])
        target = client.request(2, "textDocument/definition", params)
        self.assertEqual(target["uri"], sibling.as_uri())
        manifest.unlink()
        client.send("workspace/didChangeWatchedFiles", {"changes": [{"uri": manifest.as_uri(), "type": 3}]})
        self.assertTrue(client.issues(main, 1))
        self.assertIsNone(client.request(3, "textDocument/definition", params))
        manifest.write_text(config, encoding="utf-8")
        configured = self.client(initialize=False)
        configured.request(1, "initialize", {
            "capabilities": {}, "rootUri": None,
            "workspaceFolders": [{"uri": self.root.as_uri(), "name": "workspace"}],
            "initializationOptions": {"manifest": "nested/package.toml", "pointerBits": 16},
        })
        configured.open(main)
        self.assertEqual(configured.issues(main, 1), [])
        self.assertEqual(configured.request(2, "textDocument/definition", params)["uri"], sibling.as_uri())
        configured.change(main, 2, {"text": "fn main() -> i32 { const value: usize = 65536; return 0; }\n"})
        issue, = configured.issues(main, 2)
        self.assertIn("usize", issue["message"])
        self.assertEqual(main.read_text(encoding="utf-8"), text)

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
            original = (f"/* \U0001f600 */{newline}pub fn utility() -> i32 {{ return 2; }}{newline}"
                        f'test "named case" {{}}{newline}')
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
            symbol, test = client.request(index + 10, "textDocument/documentSymbol", params)
            self.assertEqual(symbol["selectionRange"]["start"], {"line": 1, "character": 7})
            self.assertEqual(test["name"], '"named case"')
            self.assertEqual(test["selectionRange"]["start"], {"line": 2, "character": 5})
            self.assertEqual(path.read_bytes(), original.encode("utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontend", required=True, type=Path)
    parser.add_argument("--oracle", type=Path)
    parser.add_argument("--native-server", type=Path, help="exercise the installed native zeo-lsp")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--examples", action="store_true",
                        help="also record the checked-in example corpus and its parity failures")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    SourceTools.frontend = args.frontend.resolve(strict=True)
    SourceTools.oracle = args.oracle.resolve(strict=True) if args.oracle else None
    SourceTools.output = args.out
    SourceTools.native_server = args.native_server.resolve(strict=True) if args.native_server else None
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(SourceTools)
    passed = unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful()
    if args.examples:
        examples_stable = examples(SourceTools.frontend, args.out, SourceTools.oracle, SourceTools.native_server)
        passed = passed and examples_stable
    return not passed


def examples(frontend, output, oracle, native_server=None):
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
    client = Client(frontend, transcript, "build", native_server=native_server)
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
