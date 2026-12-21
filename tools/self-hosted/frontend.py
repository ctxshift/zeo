"""Host access to the Zeo development driver's source-tool records."""

import json
import re
import subprocess
import time
import tomllib
from bisect import bisect_right
from dataclasses import dataclass
from functools import cached_property
from pathlib import Path, PureWindowsPath


class FrontendError(Exception):
    pass


class Cancelled(Exception):
    pass


def position_fields(position):
    if not isinstance(position, dict):
        raise ValueError("expected a position object")
    line, units = position["line"], position["character"]
    if type(line) is not int or type(units) is not int or line < 0 or units < 0:
        raise ValueError("invalid document position")
    return line, units


def package_source_root(manifest):
    package = tomllib.loads(manifest.read_text(encoding="utf-8")).get("package")
    if not isinstance(package, dict):
        raise FrontendError("expected a [package] table")
    root = package.get("source-root")
    if not isinstance(root, str) or not root or "\x00" in root:
        raise FrontendError("package source-root must be a relative directory")
    portable = PureWindowsPath(root)
    if portable.anchor or ".." in portable.parts or any(":" in part for part in portable.parts):
        raise FrontendError("package source-root must stay inside the package")
    path = manifest.absolute().parent
    for part in portable.parts:
        path /= part
        if path.is_symlink() or path.is_junction():
            raise FrontendError("package source-root must not traverse links")
    if not path.resolve().is_relative_to(manifest.parent.resolve()):
        raise FrontendError("package source-root must stay inside the package")
    return path


@dataclass(frozen=True)
class Source:
    data: bytes

    @cached_property
    def line_bounds(self):
        start = 0
        bounds = []
        for match in re.finditer(rb"\r\n|\r|\n", self.data):
            bounds.append((start, match.start()))
            start = match.end()
        bounds.append((start, len(self.data)))
        return bounds

    def position(self, offset):
        line = bisect_right(self.line_bounds, offset, key=lambda bounds: bounds[0]) - 1
        start, end = self.line_bounds[line]
        tail = self.data[start:min(offset, end)]
        return {"line": line,
                "character": len(tail.decode("utf-8").encode("utf-16-le")) // 2}

    def range(self, start, end):
        return {"start": self.position(start), "end": self.position(end)}

    def offset(self, position):
        line, units = position_fields(position)
        if line >= len(self.line_bounds):
            raise ValueError("invalid document position")
        start, end = self.line_bounds[line]
        text = self.data[start:end].decode("utf-8")
        encoded = text.encode("utf-16-le")
        return start + len(encoded[:units * 2].decode("utf-16-le").encode("utf-8"))

    def scalar_offset(self, line, column):
        lines = self.data.split(b"\n")
        return (sum(len(item) + 1 for item in lines[:line - 1])
                + len(lines[line - 1].decode("utf-8")[:column - 1].encode("utf-8")))


@dataclass(frozen=True)
class Record:
    kind: str
    start: int
    end: int
    first: int = 0

    def spelling(self, source):
        return source.data[self.start:self.end]


KINDS = {"Function": 12, "Struct": 23, "Enum": 10, "Interface": 11,
         "Constant": 14, "Static": 13, "Law": 12, "Test": 12}


def file_children(nodes):
    if not nodes or nodes[-1].kind != "File":
        return
    index = len(nodes) - 1
    roots = []
    while index:
        index -= 1
        roots.append(index)
        index = nodes[index].first
    yield from reversed(roots)


def declarations(nodes):
    for index in file_children(nodes):
        node = nodes[index]
        if node.kind in KINDS:
            # Walk direct children. Modifier subtrees can contain names first.
            child = index
            direct = []
            while child > node.first:
                child -= 1
                direct.append(nodes[child])
                child = nodes[child].first
            for name in reversed(direct):
                if name.kind == "Name" or (node.kind == "Test" and name.kind == "Literal"):
                    yield node, name
                    break


def records(output, *, syntax=False):
    for row in output.split("\n"):
        if not row:
            continue
        fields = row.split("\t")
        yield Record(fields[0], int(fields[1]), int(fields[2]),
                     int(fields[3]) if syntax else 0)


ESCAPES = {"t": "\t", "r": "\r", "n": "\n", "\\": "\\"}


def index_records(output):
    for row in output.split("\n"):
        if row:
            yield [re.sub(r"\\([trn\\])", lambda match: ESCAPES[match[1]], field)
                   for field in row.split("\t")]


class Frontend:
    def __init__(self, executable):
        self.executable = Path(executable).resolve(strict=True)

    def run(self, command, path, *options, cancel=None):
        if cancel is not None and cancel.is_set():
            raise Cancelled()
        args = [self.executable, command, path, *options, "--diagnostic-format=json"]
        with subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE) as child:
            deadline = time.monotonic() + 45
            try:
                while True:
                    if cancel is not None and cancel.is_set():
                        raise Cancelled()
                    if time.monotonic() >= deadline:
                        raise FrontendError(f"{command}: frontend timed out")
                    try:
                        output, stderr = child.communicate(timeout=0.1)
                        break
                    except subprocess.TimeoutExpired:
                        continue
            finally:
                if child.poll() is None:
                    child.kill()
                    child.communicate()
        if child.returncode not in (0, 1):
            raise FrontendError(f"{command}: frontend exited {child.returncode}")
        diagnostics = []
        try:
            for line in stderr.split(b"\n"):
                if line.strip():
                    diagnostics.extend(json.loads(line)["diagnostics"])
        except (ValueError, KeyError) as error:
            raise FrontendError(f"{command}: invalid frontend diagnostic stream") from error
        if child.returncode and not diagnostics:
            raise FrontendError(f"{command}: frontend failed without diagnostics")
        return output.decode("utf-8").replace("\r\n", "\n"), diagnostics

    def syntax(self, path, cancel=None):
        output, diagnostics = self.run("parse", path, cancel=cancel)
        return list(records(output, syntax=True)), diagnostics

    def tokens(self, path, cancel=None):
        output, diagnostics = self.run("lex", path, cancel=cancel)
        return [token for token in records(output) if token.kind != "eof"], diagnostics
