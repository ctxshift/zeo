"""Formatter and lint presentation over Zeo frontend results."""

import re
import tempfile
from pathlib import Path

from frontend import FrontendError, Source, file_children


def formatted(frontend, path, source, cancel=None):
    nodes, diagnostics = frontend.syntax(path, cancel)
    if diagnostics:
        return source.data, diagnostics
    tokens, diagnostics = frontend.tokens(path, cancel)
    if diagnostics or not tokens:
        return source.data, diagnostics
    # Braces in function bodies and braces in record literals have different
    # layout. Use parser nodes to choose which groups introduce indentation.
    blocks = {node.start for node in nodes if node.kind == "Block"}
    boundaries = {nodes[index].start for index in file_children(nodes)}
    openings, closings = set(), set()
    stack = []
    pairs = {b"}": b"{", b")": b"(", b"]": b"["}
    for index, token in enumerate(tokens):
        spelling = token.spelling(source)
        if spelling in pairs.values():
            stack.append((spelling, index))
        elif spelling in pairs:
            if not stack or stack[-1][0] != pairs[spelling]:
                return source.data, []
            _, start = stack.pop()
            opening = tokens[start]
            if opening.start in blocks or b"\n" in source.data[opening.end:tokens[start + 1].start]:
                openings.add(opening.start)
                closings.add(token.end)
    if stack:
        return source.data, []
    operators = {node.start for node in nodes if node.kind == "Operator"}
    newline = b"\r\n" if b"\r\n" in source.data else b"\n"
    out = bytearray(source.data[:tokens[0].start])
    level = 0
    delimiters = []
    previous = None
    last = b""
    for token in tokens:
        current = token.spelling(source)
        close_group = token.end in closings
        open_group = token.start in openings
        if current in pairs:
            delimiters.pop()
        if close_group:
            level -= 1
        if previous:
            gap = source.data[previous.end:token.start]
            opened_group = previous.start in openings
            ended_block = last == b"}" and previous.end in closings
            if gap.strip():
                out.extend(gap)
            elif last == b"{" and current == b"}":
                pass
            elif (token.start in boundaries or opened_group or close_group or
                  (last == b";" and (not delimiters or delimiters[-1] in blocks)) or
                  (last == b"," and delimiters and delimiters[-1] in openings) or
                  (ended_block and current not in {b"else", b",", b";", b")", b"]", b"."})):
                out.extend(newline * (2 if gap.count(b"\n") > 1 else 1))
                out.extend(b" " * level * 4)
            elif current not in {b";", b",", b")", b"]", b".", b":"} and last not in {b"(", b"[", b"."}:
                needs_space = (current == b"{" or last in {b",", b":", b"=", b"->"}
                               or current in {b"=", b"->", b"requires", b"ensures", b"else"}
                               or token.start in operators or previous.start in operators)
                if current == b"(" and last not in {b"if", b"while", b"match", b"return", b"=", b"=>"}:
                    needs_space = False
                    gap = b""
                if needs_space or gap:
                    out.extend(b" ")
        out.extend(current)
        if current in {b"{", b"(", b"["}:
            delimiters.append(token.start)
        if open_group:
            level += 1
        last, previous = current, token
    suffix = source.data[tokens[-1].end:]
    out.extend(suffix if suffix.strip() else newline)
    if not out.endswith(b"\n"):
        out.extend(newline)
    result = bytes(out)
    if result == source.data:
        return result, []
    with tempfile.TemporaryDirectory(prefix="zeo-format-") as workspace:
        candidate = Path(workspace, "format.zeo")
        candidate.write_bytes(result)
        new_tokens, errors = frontend.tokens(candidate, cancel)
    if errors or [(token.kind, token.spelling(source)) for token in tokens] != [
        (token.kind, token.spelling(Source(result))) for token in new_tokens
    ]:
        raise FrontendError("formatting would change Zeo tokens")
    return result, []


def warnings(path, source):
    base = 0
    for row in source.data.split(b"\n"):
        line = row.removesuffix(b"\r")
        for match, code, message in (
            (re.search(rb"[ \t]+$", line), "W0001", "trailing whitespace"),
            (re.match(rb" *\t", line), "W0002", "tab in indentation; use spaces"),
        ):
            if match:
                start = match.end() - 1 if code == "W0002" else match.start()
                yield {"severity": "warning", "code": code, "message": message,
                       "primary": {"path": str(path), "byte_start": base + start,
                                   "byte_end": base + match.end()}}
        base += len(row) + 1
