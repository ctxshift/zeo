"""Measure a prebuilt server over stdio; preserve each run as a new JSON file."""

import argparse
import ctypes
import hashlib
import json
import report_paths
import os
from pathlib import Path
import platform
import queue
import statistics
import subprocess
import threading
import time
from datetime import datetime, timezone


def digest(data):
    return hashlib.sha256(data).hexdigest()


def resident_bytes(process):
    if os.name == "nt":
        from ctypes import wintypes

        class Counters(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
                (name, ctypes.c_size_t) for name in (
                    "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage",
                    "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage",
                    "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage")]

        counters = Counters()
        counters.cb = ctypes.sizeof(counters)
        query = ctypes.WinDLL("psapi").GetProcessMemoryInfo
        query.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
        query.restype = wintypes.BOOL
        if query(int(process._handle), ctypes.byref(counters), counters.cb):
            return counters.WorkingSetSize
    elif platform.system() == "Linux":
        for line in Path(f"/proc/{process.pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) * 1024
    return None


class Client:
    def __init__(self, server):
        self.messages = queue.Queue()
        self.process = subprocess.Popen(
            [str(server)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL)
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        try:
            while True:
                headers = {}
                while True:
                    line = self.process.stdout.readline()
                    if not line:
                        raise EOFError("server closed stdout")
                    if line == b"\r\n":
                        break
                    key, value = line.decode().split(":", 1)
                    headers[key.lower()] = value.strip()
                body = self.process.stdout.read(int(headers["content-length"]))
                self.messages.put(json.loads(body))
        except Exception as error:
            self.messages.put(error)

    def send(self, method, params, request_id=None):
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if request_id is not None:
            message["id"] = request_id
        body = json.dumps(message).encode()
        self.process.stdin.write(f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
        self.process.stdin.flush()

    def receive(self, predicate):
        deadline = time.monotonic() + 30
        while True:
            message = self.messages.get(timeout=max(0, deadline - time.monotonic()))
            if isinstance(message, Exception):
                raise message
            if predicate(message):
                return message

    def diagnostics(self, version):
        return self.receive(lambda m: m.get("method") == "textDocument/publishDiagnostics"
                            and m["params"].get("version") == version)["params"]["diagnostics"]

    def close(self):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait()
        self.process.stdin.close()
        self.process.stdout.close()


def sample(server, source, functions, result):
    start = time.perf_counter()
    client = Client(server)
    try:
        client.send("initialize", {"capabilities": {}}, 1)
        response = client.receive(lambda m: m.get("id") == 1)
        if "error" in response:
            raise RuntimeError(response)
        result["startup_ms"] = (time.perf_counter() - start) * 1000
        client.send("initialized", {})
        uri = "untitled:lsp-benchmark.zeo"
        client.send("textDocument/didOpen", {"textDocument": {
            "uri": uri, "languageId": "zeo", "version": 1, "text": source}})
        if client.diagnostics(1):
            raise RuntimeError("valid corpus produced diagnostics")
        result["resident_bytes"] = resident_bytes(client.process)
        start = time.perf_counter()
        client.send("textDocument/didChange", {"textDocument": {"uri": uri, "version": 2},
                    "contentChanges": [{"text": source.replace("return value;", "return missing;")}]})
        diagnostics = client.diagnostics(2)
        if not diagnostics:
            raise RuntimeError("invalid edit produced no diagnostic")
        result["edit_diagnostic_ms"] = (time.perf_counter() - start) * 1000
        client.send("textDocument/completion", {"textDocument": {"uri": uri},
                    "position": {"line": functions + 1, "character": 43}}, 2)
        start = time.perf_counter()
        client.send("$/cancelRequest", {"id": 2})
        response = client.receive(lambda m: m.get("id") == 2)
        if response.get("error", {}).get("code") != -32800:
            raise RuntimeError(f"completion was not cancelled: {response}")
        result["cancel_ack_ms"] = (time.perf_counter() - start) * 1000
        client.send("shutdown", None, 3)
        client.receive(lambda m: m.get("id") == 3)
        client.send("exit", None)
        if client.process.wait(timeout=30) != 0:
            raise RuntimeError("server shutdown failed")
    finally:
        client.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--notes", required=True)
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--functions", type=int, default=1000)
    parser.add_argument("--output", type=Path, default=Path("benchmarks/lsp-history"))
    args = parser.parse_args()
    if args.samples < 1 or args.functions < 1:
        parser.error("samples and functions must be positive")
    server = args.server.resolve()
    source = "// Unicode: λ 😀\r\n" + "".join(
        f"fn function_{i}(value:i32)->i32 {{ return value + {i}; }}\r\n"
        for i in range(args.functions)) + "fn main()->i32 { const value=42; return value; }\r\n"
    root = Path(__file__).resolve().parents[1]
    report = {
        "schema": "zeo.lsp-benchmark.v1", "timestamp": datetime.now(timezone.utc).isoformat(),
        "host": {"system": platform.platform(), "machine": platform.machine(),
                 "processor": platform.processor() or None, "cpu_count": os.cpu_count(),
                 "python": platform.python_version()},
        "notes": args.notes, "server_sha256": None, "server_version": None,
        "harness_sha256": digest(Path(__file__).read_bytes()),
        "checkout_revision": None, "checkout_dirty": None,
        "corpus": {"functions": args.functions, "files": 1, "bytes": len(source.encode()),
                   "sha256": digest(source.encode()), "line_endings": "CRLF"},
        "definitions": {
            "startup_ms": "process creation through initialize response; fresh process, warm OS caches allowed",
            "edit_diagnostic_ms": "full invalid edit send through versioned diagnostic; includes debounce",
            "cancel_ack_ms": "immediate cancellation send through -32800 response; queued/active timing not distinguished",
            "resident_bytes": "current working set (Windows) or VmRSS (Linux) after initial valid diagnostics"},
        "samples": [], "success": False}
    try:
        report["server_sha256"] = digest(server.read_bytes())
        report["server_version"] = subprocess.check_output(
            [str(server), "--version"], text=True, timeout=10).strip()
        report["checkout_revision"] = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True, timeout=10).strip()
        report["checkout_dirty"] = bool(subprocess.check_output(
            ["git", "status", "--porcelain", "--untracked-files=no"], cwd=root, timeout=10))
        for _ in range(args.samples):
            result = {}
            report["samples"].append(result)
            sample(server, source, args.functions, result)
        report["success"] = True
    except (Exception, KeyboardInterrupt) as error:
        report["error"] = f"{type(error).__name__}: {error}"
    report["medians"] = {
        key: statistics.median(values) for key in report["definitions"]
        if (values := [s[key] for s in report["samples"] if s.get(key) is not None])}
    data = report_paths.dumps(report) + "\n"
    args.output.mkdir(parents=True, exist_ok=True)
    destination = args.output / (report["timestamp"].replace(":", "-") + "-" + digest(data.encode())[:12] + ".json")
    with destination.open("x", encoding="utf-8", newline="\n") as output:
        output.write(data)
    print(destination)
    print(json.dumps(report["medians"]))
    if not report["success"]:
        raise SystemExit(report["error"])


if __name__ == "__main__":
    main()
