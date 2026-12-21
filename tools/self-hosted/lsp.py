"""Stdio LSP adapter for the self-hosted Zeo frontend."""

import argparse
import json
import shutil
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import url2pathname

from frontend import (
    Cancelled, Frontend, FrontendError, KINDS, Source, declarations, index_records,
    package_source_root, position_fields,
)
from source_tools import formatted


def document_path(uri):
    if not isinstance(uri, str) or urlsplit(uri).scheme != "file":
        raise ValueError("expected a file URI")
    return Path(url2pathname(uri.removeprefix("file:"))).resolve()


def project(path):
    for parent in path.parents:
        if (parent / "package.toml").is_file():
            return parent
    return path


@dataclass(frozen=True)
class Document:
    uri: str
    version: int
    source: Source


def exclude_workspace_outputs(root, source_root, directory, names):
    ignored = {".git", ".bees", ".zeo-cache", ".zeo-packages"}
    folder = Path(directory)
    excluded = []
    for name in names:
        path = folder / name
        output = folder == root and name in {"build", "target", "node_modules"}
        source = source_root.is_relative_to(path) or path.is_relative_to(source_root)
        if name in ignored or (output and not source) or path.is_symlink() or path.is_junction():
            excluded.append(name)
    return excluded


@dataclass(frozen=True)
class Snapshot:
    root: Path
    work: Path
    packaged: bool

    def original(self, path):
        if self.packaged:
            return self.root / path.relative_to(self.work) if path.is_relative_to(self.work) else path
        return self.root

    def staged(self, path):
        return self.work / path.relative_to(self.root) if self.packaged else self.work

    def options(self, mode, target, cache):
        options = ["--mode", mode, "--package-cache", cache or self.root / ".zeo-packages"]
        if target is not None:
            options.extend(("--target", target))
        return options


@contextmanager
def snapshot(root, documents, cancel):
    packaged = root.is_dir()
    with tempfile.TemporaryDirectory(prefix="zeo-lsp-") as temporary:
        work = Path(temporary).resolve()
        if cancel.is_set():
            raise Cancelled()
        if packaged:
            # Keep the user's package/cache read-only. Capture every open buffer
            # in the same source tree so imports observe the same editor state.
            source_root = package_source_root(root / "package.toml")

            def ignore(directory, names):
                if cancel.is_set():
                    raise Cancelled()
                return exclude_workspace_outputs(root, source_root, directory, names)

            shutil.copytree(root, work, dirs_exist_ok=True, ignore=ignore)
        else:
            work = work / root.name
        view = Snapshot(root, work, packaged)
        for path, document in documents.items():
            if cancel.is_set():
                raise Cancelled()
            dest = view.staged(path)
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(document.source.data)
        yield view


def diagnostics_for(frontend, view, documents, options, cancel):
    result = {path: [] for path in documents}
    errors = []
    workspace = []
    for path in documents:
        _, issues = frontend.syntax(view.staged(path), cancel)
        errors.extend(issues)
    if not errors:
        if view.packaged:
            _, errors = frontend.run("analyze", view.work / "package.toml",
                                     *options, cancel=cancel)
        else:
            _, errors = frontend.run("analyze", view.work, cancel=cancel)
    for issue in errors:
        primary = issue.get("primary")
        if primary is None:
            workspace.append(issue["message"])
            continue
        path = view.original(Path(primary["path"]).resolve())
        if path in documents:
            source = documents[path].source
            record = lsp_diagnostic(issue, source.range(primary["byte_start"], primary["byte_end"]))
            related = []
            for item in issue.get("related", []):
                staged = Path(item["path"]).resolve()
                original = view.original(staged)
                if not staged.is_file():
                    continue
                sibling = Source(staged.read_bytes())
                related.append({"location": {"uri": original.as_uri(),
                                             "range": sibling.range(item["byte_start"], item["byte_end"])},
                                "message": item["label"]})
            if related:
                record["relatedInformation"] = related
            result[path].append(record)
    return result, workspace


def lsp_diagnostic(issue, location):
    return {"range": location, "severity": 1, "source": "zeo",
            "message": issue["message"], "code": issue["code"]}


TOKEN_TYPES = ("keyword", "string", "number", "variable")
TOKEN_KIND = {"keyword": 0, "text": 1, "byte-string": 1, "byte-character": 1,
              "number": 2, "identifier": 3, "lifetime": 3}


def semantic_tokens(tokens, source):
    data = []
    last_line = last_column = 0
    for token in tokens:
        if token.kind not in TOKEN_KIND:
            continue
        start = source.position(token.start)
        line, column = start["line"], start["character"]
        end = source.position(token.end)
        data.extend((line - last_line, column - last_column if line == last_line else column,
                     end["character"] - column, TOKEN_KIND[token.kind], 0))
        last_line, last_column = line, column
    return {"data": data}


def definition(frontend, view, path, offset, options, cancel):
    if not view.packaged:
        return None
    output, problems = frontend.run("index", view.work / "package.toml",
                                    *options, cancel=cancel)
    if problems:
        return None
    rows = list(index_records(output))
    paths = {tuple(row[1:4]): Path(row[4]).resolve() for row in rows
             if row[0] == "source-path" and row[4]}
    source = Source(view.staged(path).read_bytes())
    for row in rows:
        if row[0] != "binding" or paths.get(tuple(row[1:4])) != view.staged(path):
            continue
        start, end = row[6].split("-")
        start = source.scalar_offset(*map(int, start.split(":")))
        end = source.scalar_offset(*map(int, end.split(":")))
        if not start <= offset < end:
            continue
        target = paths.get(tuple(row[7:10]))
        if target is None:
            continue
        target_source = Source(target.read_bytes())
        nodes, _ = frontend.syntax(target, cancel)
        names = [name for _, name in declarations(nodes)
                 if name.spelling(target_source).decode("utf-8") == row[10]]
        if len(names) == 1:
            name = names[0]
            return {"uri": view.original(target).as_uri(),
                    "range": target_source.range(name.start, name.end)}
    return None


def read_message(stream):
    headers = {}
    while True:
        line = stream.readline()
        if not line:
            raise EOFError()
        if line in {b"\r\n", b"\n"}:
            break
        key, _, value = line.partition(b":")
        headers[key.lower()] = value.strip()
    length = int(headers.get(b"content-length", b""))
    if length < 0:
        raise ValueError("invalid Content-Length")
    body = stream.read(length)
    if len(body) != length:
        raise ValueError("incomplete LSP message")
    return json.loads(body)


@dataclass
class Pending:
    dependency: Path
    cancel: threading.Event
    stale: bool = False
    cancelled: bool = False

    def stop(self):
        self.cancelled = True
        self.cancel.set()


class Server:
    def __init__(self, frontend, stream, mode, target, package_cache):
        self.frontend = frontend
        self.stream = stream
        self.mode = mode
        self.target = target
        self.package_cache = package_cache
        self.lock = threading.Lock()
        self.pool = ThreadPoolExecutor(max_workers=4)
        self.documents = {}
        self.diagnostics = {}
        self.requests = {}
        self.initialized = False
        self.shutdown = False

    def send(self, **message):
        body = json.dumps({"jsonrpc": "2.0", **message}, ensure_ascii=True).encode("utf-8")
        self.stream.write(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body)
        self.stream.flush()

    def cancel_all(self):
        for request in self.requests.values():
            request.stop()
        for event in self.diagnostics.values():
            event.set()

    def group(self, root):
        return {path: document for path, document in self.documents.items() if project(path) == root}

    def edit(self, method, params):
        item = params["textDocument"]
        path = document_path(item["uri"])
        root = project(path)
        if method == "textDocument/didClose":
            self.documents.pop(path, None)
            self.send(method="textDocument/publishDiagnostics", params={"uri": item["uri"], "diagnostics": []})
        else:
            version = item["version"]
            if type(version) is not int:
                raise ValueError("expected an integer document version")
            previous = self.documents.get(path)
            if method == "textDocument/didChange":
                if previous is None or version <= previous.version:
                    return
                data = previous.source.data
                for change in params["contentChanges"]:
                    text = change["text"].encode("utf-8")
                    if "range" in change:
                        source = Source(data)
                        start = source.offset(change["range"]["start"])
                        end = source.offset(change["range"]["end"])
                        if end < start:
                            raise ValueError("reversed change range")
                        data = data[:start] + text + data[end:]
                    else:
                        data = text
            else:
                data = item["text"].encode("utf-8")
            self.documents[path] = Document(item["uri"], version, Source(data))
        for request in self.requests.values():
            if request.dependency in {path, root}:
                request.stale = True
                request.cancel.set()
        prior = self.diagnostics.pop(root, None)
        if prior is not None:
            prior.set()
        group = self.group(root)
        if group:
            cancel = threading.Event()
            self.diagnostics[root] = cancel
            self.pool.submit(self.publish, root, group, cancel)

    def publish(self, root, documents, cancel):
        try:
            with snapshot(root, documents, cancel) as view:
                options = view.options(self.mode, self.target, self.package_cache)
                result, workspace = diagnostics_for(self.frontend, view, documents, options, cancel)
        except Cancelled:
            return
        except Exception as error:
            result, workspace = {path: [] for path in documents}, [str(error)]
        with self.lock:
            if self.diagnostics.get(root) is not cancel or cancel.is_set():
                return
            del self.diagnostics[root]
            for message in workspace:
                self.send(method="window/logMessage", params={"type": 1, "message": message})
            for path, document in documents.items():
                self.send(method="textDocument/publishDiagnostics", params={
                    "uri": document.uri, "version": document.version, "diagnostics": result[path]})

    def source_request(self, method, offset, path, root, documents, cancel):
        source = documents[path].source
        if method != "textDocument/definition":
            root, documents = path, {path: documents[path]}
        with snapshot(root, documents, cancel) as view:
            staged = view.staged(path)
            if method == "textDocument/documentSymbol":
                nodes, _ = self.frontend.syntax(staged, cancel)
                return [{"name": name.spelling(source).decode("utf-8"), "kind": KINDS[node.kind],
                         "range": source.range(node.start, node.end),
                         "selectionRange": source.range(name.start, name.end)}
                        for node, name in declarations(nodes)]
            if method == "textDocument/formatting":
                update, _ = formatted(self.frontend, staged, source, cancel)
                return [] if update == source.data else [
                    {"range": source.range(0, len(source.data)), "newText": update.decode("utf-8")}]
            if method == "textDocument/semanticTokens/full":
                tokens, _ = self.frontend.tokens(staged, cancel)
                return semantic_tokens(tokens, source)
            options = view.options(self.mode, self.target, self.package_cache)
            return definition(self.frontend, view, path, offset, options, cancel)

    def respond(self, identifier, method, offset, path, root, documents, request):
        try:
            response = {"result": self.source_request(method, offset, path, root, documents, request.cancel)}
        except Cancelled:
            response = {"error": {"code": -32800, "message": "Request cancelled"}}
        except Exception as error:
            response = {"error": {"code": -32603, "message": str(error)}}
        with self.lock:
            if request.cancelled:
                response = {"error": {"code": -32800, "message": "Request cancelled"}}
            elif request.stale:
                response = {"error": {"code": -32801, "message": "Content modified"}}
            self.requests.pop(identifier, None)
            self.send(id=identifier, **response)

    def dispatch(self, message):
        if (not isinstance(message, dict) or message.get("jsonrpc") != "2.0"
                or not isinstance(message.get("method"), str)
                or ("id" in message and type(message["id"]) not in {str, int, type(None)})):
            self.send(id=None, error={"code": -32600, "message": "Invalid request"})
            return True
        method = message.get("method")
        identifier = message.get("id")
        params = message.get("params")
        if params is None:
            params = {}
        is_request = "id" in message
        if method == "exit":
            return False
        if not self.initialized and method != "initialize":
            if is_request:
                self.send(id=identifier, error={"code": -32002, "message": "Server not initialized"})
            return True
        if self.shutdown or (method == "initialize" and self.initialized) or (is_request and identifier in self.requests):
            if is_request:
                self.send(id=None if identifier in self.requests else identifier,
                          error={"code": -32600, "message": "Invalid request for current server state"})
            return True
        if is_request and method.startswith("$/"):
            self.send(id=identifier, error={"code": -32601, "message": "Unknown method"})
            return True
        if not isinstance(params, dict):
            raise ValueError("expected a params object")
        if method == "initialize" and is_request:
            self.initialized = True
            self.send(id=identifier, result={"capabilities": {
                "positionEncoding": "utf-16", "textDocumentSync": {"openClose": True, "change": 2},
                "documentSymbolProvider": True, "definitionProvider": True,
                "documentFormattingProvider": True,
                "semanticTokensProvider": {"full": True, "legend": {
                    "tokenTypes": TOKEN_TYPES, "tokenModifiers": []}},
            }})
        elif method == "shutdown" and is_request:
            self.shutdown = True
            self.cancel_all()
            self.send(id=identifier, result=None)
        elif method == "$/cancelRequest":
            if type(params.get("id")) not in (int, str):
                return True
            request = self.requests.get(params["id"])
            if request is not None:
                request.stop()
        elif method in {
            "textDocument/didOpen", "textDocument/didChange", "textDocument/didClose"
        }:
            self.edit(method, params)
        elif is_request and method in {
            "textDocument/documentSymbol", "textDocument/definition",
            "textDocument/formatting", "textDocument/semanticTokens/full",
        }:
            path = document_path(params["textDocument"]["uri"])
            if method == "textDocument/definition":
                position_fields(params["position"])
            if path not in self.documents:
                self.send(id=identifier, result=None)
                return True
            root = project(path)
            offset = None
            if method == "textDocument/definition":
                offset = self.documents[path].source.offset(params["position"])
            request = Pending(root if method == "textDocument/definition" else path, threading.Event())
            group = self.group(root)
            self.requests[identifier] = request
            self.pool.submit(self.respond, identifier, method, offset, path, root, group, request)
        elif is_request:
            self.send(id=identifier, error={"code": -32601, "message": "Unknown method"})
        return True

    def serve(self, stream):
        try:
            while True:
                try:
                    message = read_message(stream)
                except EOFError:
                    break
                except ValueError:
                    with self.lock:
                        self.send(id=None, error={"code": -32700, "message": "Parse error"})
                    continue
                with self.lock:
                    try:
                        if not self.dispatch(message):
                            break
                    except (KeyError, ValueError, OSError, TypeError, AttributeError) as error:
                        if "id" in message:
                            self.send(id=message["id"], error={"code": -32602, "message": str(error)})
        finally:
            with self.lock:
                self.cancel_all()
            self.pool.shutdown(wait=True)
        return 0 if self.shutdown else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontend", required=True, type=Path)
    parser.add_argument("--mode", choices=("build", "test", "law"), default="build")
    parser.add_argument("--target")
    parser.add_argument("--package-cache", type=Path)
    args = parser.parse_args()
    server = Server(Frontend(args.frontend), sys.stdout.buffer, args.mode, args.target,
                    args.package_cache.resolve() if args.package_cache else None)
    return server.serve(sys.stdin.buffer)


if __name__ == "__main__":
    sys.exit(main())
