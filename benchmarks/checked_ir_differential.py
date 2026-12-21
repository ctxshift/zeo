#!/usr/bin/env python3
"""Compare supported checked bodies with the final pinned Rust program."""

import argparse
from contextlib import contextmanager
from copy import deepcopy
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import tomllib

from resolver_differential import SEED, require

ROOT = Path(__file__).resolve().parent.parent
CHECKED_BINARY = {"+", "-", "*", "/", "%", "<<", ">>"}


def variant(value):
    if isinstance(value, str):
        return value, None
    require(len(value) == 1, f"invalid variant: {value}")
    return next(iter(value.items()))


def reference_value(value):
    while "Reference" in value["kind"]:
        (child,) = value["kind"]["Reference"]
        require(child["ty"] == value["ty"], "seed reference wrapper changes representation")
        value = child
    return value


def optional(value):
    return None if value == "-" else int(value)


@contextmanager
def local_scope(program):
    enclosing = program.locals
    program.locals = enclosing.copy()
    try:
        yield
    finally:
        program.locals = enclosing


def statement_expression(expression):
    operation, ty, _, *payload = expression
    if ty in ("void", "diverges"):
        if operation == "match":
            return ["match", *payload, ty == "diverges"]
        if operation == "if":
            condition, yes, no = payload
            return ["if", condition, statement_branch(yes), statement_branch(no)]
    return ["evaluate", expression]


def statement_branch(branch):
    statements, tail, cleanup = branch
    if tail is not None:
        return [*statements, statement_expression(tail), *cleanup]
    return statements if exits(statements) else [*statements, *cleanup]


def match_arm(selector, tag, bindings, guard, statements, tail, cleanup):
    if tail is not None and tail[1] in ("void", "diverges"):
        statements = [*statements, statement_expression(tail)]
        tail = None
    if tail is None:
        statements, cleanup = [*statements, *cleanup], []
    return [selector, tag, bindings, guard, statements, tail, cleanup]


class LockedSources:
    def __init__(self, manifest):
        self.root = manifest.parent
        self.local = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"].get("source-root", "src")
        self.packages = {}
        lock = manifest.with_name("package.lock")
        if lock.exists():
            for package in tomllib.loads(lock.read_text(encoding="utf-8"))["packages"]:
                origin = package["source"]
                if origin.startswith("registry:"):
                    registry = origin.removeprefix("registry:")
                    directory = self.root / ".zeo-packages" / registry / package["name"] / package["version"]
                else:
                    require(origin == "path", f"unknown locked package source: {origin}")
                    directory = self.root / package["path"]
                self.packages[package["id"]] = directory.resolve()

    def read(self, logical):
        package, _, relative = logical.partition("/")
        directory = self.packages.get(package, self.root)
        path = (directory / (relative if package in self.packages else logical)).resolve()
        require(path.is_relative_to(directory), f"source leaves package: {logical}")
        return path.read_bytes()

    def logical(self, relative, dependency):
        if dependency is None:
            return f"{self.local}/{relative}"
        require(dependency in self.packages, f"unknown locked dependency: {dependency}")
        manifest = self.packages[dependency] / "package.toml"
        root = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"].get("source-root", "src")
        return f"{dependency}/{root}/{relative}"


class Candidate:
    def __init__(self, data, source, extents):
        self.functions = {}
        self.statics = {}
        self.nodes = {}
        self.sources = {"-": source.name}
        self.source_bytes = {"-": source.read_bytes()}
        self.extents = extents
        self.visited = set()
        self.layouts = []
        self.layout_sites = set()
        rows = [line.split("\t") for line in data.decode().rstrip("\r\n").splitlines()]
        require(rows and rows[0][:2] == ["checked-program", "7"], "missing checked program header")
        self.bits = int(rows[0][2])
        require(rows[1][:1] == ["entry"] and len(rows[1]) == 2, "missing checked entry")
        self.entry = (rows[1][1], "")
        for tag, identifier, *fields in rows[2:]:
            if tag in ("layout", "layout-variant", "layout-field"):
                count = {"layout": 0, "layout-variant": 1, "layout-field": 2}[tag]
                key = (tag, identifier, *fields[:count])
                require(key not in self.layout_sites, f"duplicate checked layout row: {key}")
                self.layout_sites.add(key)
                self.layouts.append([tag, identifier, *fields])
                continue
            entries = {"function": self.functions, "static": self.statics, "node": self.nodes, "source": self.sources}[tag]
            key = (identifier, fields[5]) if tag == "function" else identifier
            require(key not in entries, f"duplicate {tag} {key}")
            entries[key] = fields[0] if tag == "source" else fields
            if tag == "source":
                if not hasattr(self, "locked_sources"):
                    self.locked_sources = LockedSources(source)
                self.source_bytes[key] = self.locked_sources.read(fields[0])

    def identity(self, key):
        return (*self.declaration(self.functions[key]), key[1])

    def declaration(self, fields):
        file, start, end, name_delta, name, *_ = fields
        offset = int(start) + int(name_delta)
        source = self.source_bytes[file]
        require(0 <= int(start) <= offset < int(end) <= len(source), f"invalid declaration location: {name}")
        require(source[offset:offset + len(name.encode())] == name.encode(), f"wrong declaration name: {name}")
        logical = self.sources[file]
        require(self.extents.get((logical, offset)) == [int(start), int(end)],
                f"declaration extent differs from the seed parser: {logical}:{offset} {name}")
        return logical, offset, name

    def node(self, key):
        row = self.nodes[key]
        file, start, end, check, ty, sibling, op, *values = row
        extent = int(start), int(end)
        require(file == self.function_file, f"node belongs to a different source: {row}")
        require(self.function_start <= extent[0] <= extent[1] <= self.function_end, f"invalid node location: {row}")
        if check != "-":
            require(extent[0] <= int(check) < extent[1], f"invalid check location: {row}")
        self.visited.add(key)
        return op, ty, values, optional(check), int(start)

    def sequence(self, root):
        seen = set()
        while root != "-":
            require(root not in seen, "cycle in checked sequence")
            seen.add(root)
            yield root
            root = self.nodes[root][5]

    def cleanup(self, head, stop, error=False):
        seen = set()
        steps = []
        while head != stop:
            require(head not in seen and head != "-", "invalid cleanup chain")
            seen.add(head)
            op, _, (action, previous, condition), _, _ = self.node(head)
            require(op == "cleanup", "cleanup chain reached another operation")
            require(condition in ("always", "on-error"), "invalid cleanup condition")
            if error or condition == "always":
                enclosing = self.active_cleanup
                self.active_cleanup = previous
                with local_scope(self):
                    if self.nodes[action][6] == "block":
                        steps.extend(self.body(action))
                    else:
                        steps.append(["evaluate", self.expr(action)])
                self.active_cleanup = enclosing
            head = previous
        return steps

    def block(self, key, expression=False):
        with local_scope(self):
            return self.scoped_block(key, expression)

    def scoped_block(self, key, expression):
        if key == "-":
            return [], None, []
        op, _, values, _, _ = self.node(key)
        if op == "if":
            if expression:
                return [], self.expr(key), []
            return self.stmt(key), None, []
        require(op == "block", f"expected block: {op}")
        first, head, stop = values
        require(stop == self.active_cleanup, "wrong cleanup at block entry")
        statements = []
        tail = None
        for child in self.sequence(first):
            if self.nodes[child][6] == "tail":
                require(self.nodes[child][5] == "-", "tail must be terminal")
                _, _, (value,), _, _ = self.node(child)
                tail = self.expr(value)
            else:
                statements.extend(self.stmt(child))
        require(head == self.active_cleanup, "block cleanup differs from its registrations")
        cleanup = self.cleanup(head, stop)
        self.active_cleanup = stop
        return statements, tail, [] if exits(statements) else cleanup

    def stmt(self, key):
        op, ty, values, check, start = self.node(key)
        if op == "declare":
            binding, init = values
            value = self.expr(init)
            return [[op, self.bind(binding), ty, value]]
        if op == "return":
            value, head, stop, outcome = values
            require(head == self.active_cleanup and stop == "-", "wrong cleanup on return")
            require(outcome in ("normal", "error", "branch"), "invalid return outcome")
            return [[op, self.expr(value), self.cleanup(head, stop) if outcome != "error" else [],
                     self.cleanup(head, stop, error=True) if outcome != "normal" else []]]
        if op == "if":
            condition, yes, no = values
            return [[op, self.expr(condition), self.body(yes), self.body(no)]]
        if op == "match":
            value, first = values
            scrutinee = self.expr(value)
            arms = self.arms(first)
            return [[op, scrutinee, arms, match_exits(arms)]]
        if op == "while":
            condition, body = values
            test = self.expr(condition)
            enclosing = self.loop_cleanup
            self.loop_cleanup = self.active_cleanup
            statements = self.body(body)
            self.loop_cleanup = enclosing
            return [[op, test, statements]]
        if op == "for":
            binding, first, last, body, end = values
            start = self.expr(first)
            stop = self.expr(last)
            require(end in ("exclusive", "inclusive"), "invalid range end")
            enclosing = self.loop_cleanup
            self.loop_cleanup = self.active_cleanup
            with local_scope(self):
                local = self.bind(binding)
                statements = self.body(body)
            self.loop_cleanup = enclosing
            return [[op, local, start, stop, end == "inclusive", statements]]
        if op == "unsafe":
            return [[op, self.body(values[0])]]
        if op in ("break", "continue"):
            require(values == [self.active_cleanup, self.loop_cleanup], "wrong cleanup on loop jump")
            return [["barrier", "LoopControl", start], *self.cleanup(*values), [op]]
        if op == "defer":
            link, = values
            require(self.nodes[link][:3] == self.nodes[key][:3], "cleanup registered at a different site")
            require(self.nodes[link][8] == self.active_cleanup, "cleanup registration order differs")
            require(link not in self.registrations, "cleanup link registered twice")
            self.registrations.add(link)
            self.cleanup(link, self.active_cleanup, error=True)
            self.active_cleanup = link
            return [["barrier", "Defer", start]]
        if op == "evaluate":
            return [statement_expression(self.expr(values[0]))]
        if op == "block":
            return [["block", self.body(key)]]
        raise AssertionError(f"unhandled candidate statement: {op}")

    def body(self, key, function=False):
        statements, tail, cleanup = self.block(key)
        if tail is not None:
            if tail[1] in ("void", "diverges"):
                return statement_branch((statements, tail, cleanup))
            require(function, "statement block has a value")
            require(not tail[1].startswith(("Option<", "Result<")), "function sum tail needs exit lowering")
            return [*statements, ["return", tail, cleanup, []]]
        # The seed omits the fallthrough suffix after an unconditional exit.
        return statements if exits(statements) else [*statements, *cleanup]

    def arms(self, first):
        return [self.arm(key) for key in self.sequence(first)]

    def arm(self, key):
        with local_scope(self):
            op, _, (selector, tag, bindings, guard, body), _, _ = self.node(key)
            require(op == "arm", "match contains a non-arm node")
            bound = []
            for item in self.sequence(bindings):
                op, ty, (field, local), _, _ = self.node(item)
                require(op == "pattern-binding", "arm contains a non-binding node")
                bound.append([self.bind(local), int(field), ty])
            predicate = self.expr(guard)
            body_kind = self.nodes[body][6]
            if body_kind == "block":
                statements, tail, cleanup = self.block(body)
            elif body_kind == "tail":
                require(self.nodes[body][5] == "-", "direct arm tail must be terminal")
                _, _, (tail,), _, _ = self.node(body)
                statements, tail, cleanup = [], self.expr(tail), []
            else:
                statements, tail, cleanup = self.stmt(body), None, []
            require(selector in ("any", "tag", "integer"), "invalid pattern kind")
            return match_arm(selector, optional(tag), bound, predicate, statements, tail, cleanup)

    def expr(self, key):
        if key == "-":
            return None
        op, ty, values, check, start = self.node(key)
        if op == "integer":
            payload = [int(values[0])]
        elif op == "boolean":
            require(values[0] in ("true", "false"), "invalid boolean")
            payload = [values[0] == "true"]
        elif op == "local":
            payload = [self.locals[values[0]]]
        elif op == "static":
            storage = self.statics[values[0]]
            require(storage[7] == ty, "static use has a different type from its storage")
            payload = [self.declaration(storage)]
        elif op == "void":
            payload = []
        elif op == "bytes":
            payload = [self.byte_values(values[0])]
        elif op in ("unary", "binary", "compound-assign"):
            operator, *operands = values
            payload = [operator, *(self.expr(child) for child in operands)]
        elif op in ("assign", "discard", "borrow", "borrow-temporary", "reborrow", "dereference", "slice-index"):
            payload = [self.expr(child) for child in values]
        elif op == "discharge":
            operation, value = values
            require(operation in ("assume_released", "leak"), "unknown ownership operation")
            payload = [operation, self.expr(value)]
        elif op in ("variant-equal", "record-equal"):
            payload = [self.expr(child) for child in values]
        elif op == "call":
            callee, args, first = values
            payload = [self.identity((callee, args)), [self.expr(child) for child in self.sequence(first)]]
        elif op in ("intrinsic", "numeric"):
            operation, first = values
            payload = [operation, [self.expr(child) for child in self.sequence(first)]]
        elif op == "convert":
            mode, destination, value = values
            payload = [mode, destination, self.expr(value)]
        elif op == "converted-integer":
            mode, destination, value, failed = values
            require(failed in ("false", "true"), "invalid conversion result flag")
            payload = [mode, ["integer", destination, None, int(value)], failed == "true"]
        elif op == "vector":
            name, element, operands = values
            payload = [name, element, [self.expr(child) for child in self.sequence(operands)]]
        elif op == "transfer":
            (operand,) = values
            value = self.expr(operand)
            require(value[1] == ty, "transfer type differs from its operand")
            end = int(self.nodes[key][2])
            operand_start, operand_end = map(int, self.nodes[operand][1:3])
            require(start < operand_start <= operand_end == end, "invalid transfer operand extent")
            payload = [start, end, value]
        elif op == "variant":
            payload = [int(values[0]), self.expr(values[1])]
        elif op == "variant-fields":
            payload = [int(values[0]), self.initializers(values[1])]
        elif op == "try":
            operand, returns, head, stop = values
            require(head == self.active_cleanup and stop == "-", "wrong cleanup on propagation")
            payload = [self.expr(operand), returns, self.cleanup(head, stop, error=True)]
        elif op == "map-error":
            payload = [self.expr(values[0]), self.identity((values[1], ""))]
        elif op == "match":
            value, first = values
            payload = [self.expr(value), self.arms(first)]
            if match_exits(payload[1]):
                ty = "diverges"
        elif op == "field":
            payload = [self.expr(values[0]), int(values[1])]
        elif op == "aggregate":
            payload = [self.initializers(values[0])]
        elif op == "array":
            payload = [[self.expr(child) for child in self.sequence(values[0])]]
        elif op in ("repeat", "index"):
            payload = [*(self.expr(child) for child in values[:-1]), int(values[-1])]
        elif op == "block":
            statements, tail, cleanup = self.block(key, True)
            if not (statements or cleanup) and tail is not None:
                require(tail[1] == ty, "tail value does not match its block type")
                return tail
            if exits(statements):
                ty = "diverges"
            payload = [statements, tail, cleanup]
        elif op == "if":
            condition, yes, no = values
            payload = [self.expr(condition), self.block(yes, True), self.block(no, True)]
            if exits(payload[1][0]) and exits(payload[2][0]):
                ty = "diverges"
        else:
            raise AssertionError(f"unhandled candidate expression: {op}")
        return [op, ty, check, *payload]

    def initializers(self, first):
        fields = []
        for item in self.sequence(first):
            kind, _, (field, value), _, _ = self.node(item)
            require(kind == "field-value", "aggregate contains a non-initializer")
            fields.append([int(field), self.expr(value)])
        require(len({index for index, _ in fields}) == len(fields), "duplicate initializer")
        return fields

    def byte_values(self, first):
        result = []
        for key in self.sequence(first):
            op, ty, (number,), _, _ = self.node(key)
            require(op == "integer" and ty == "u8" and 0 <= int(number) < 256, "invalid decoded byte")
            result.append(int(number))
        return result

    def bind(self, key):
        require(key not in self.locals, f"duplicate binding: {key}")
        self.locals[key] = len(self.locals)
        return self.locals[key]

    def normalize(self):
        result = []
        self.registrations = set()
        for key, fields in self.functions.items():
            identity = self.identity(key)
            self.locals = {}
            self.active_cleanup = "-"
            self.loop_cleanup = None
            self.function_file, start, end, _, _, _, result_type, parameters, body, boundary = fields
            self.function_start, self.function_end = int(start), int(end)
            types = []
            for parameter in self.sequence(parameters):
                op, ty, (binding,), _, _ = self.node(parameter)
                require(op == "parameter", "signature node is not a parameter")
                self.bind(binding)
                types.append(ty)
            require(boundary in ("zeo", "c-import", "c-export"), "unknown callable boundary")
            require((body == "-") == (boundary == "c-import"), "body does not match callable boundary")
            result.append((identity, types, result_type, self.body(body, True), boundary))
        statics = []
        self.locals = {}
        for fields in self.statics.values():
            identity = self.declaration(fields)
            self.function_file, start, end, _, _, mutable, visibility, ty, root = fields
            self.function_start, self.function_end = int(start), int(end)
            require(mutable in ("true", "false") and visibility in ("Public", "Module", "Private"),
                    "invalid static storage metadata")
            value = self.expr(root)
            require(value[1] == ty, "static initializer type differs from storage")
            statics.append((identity, mutable == "true", visibility, ty, value))
        require(self.visited == self.nodes.keys(), "orphan checked nodes")
        require(self.registrations == {key for key, node in self.nodes.items() if node[6] == "cleanup"},
                "unregistered cleanup link")
        require(self.entry in self.functions, "entry has no checked body")
        return self.bits, self.identity(self.entry), sorted(result), sorted(self.layouts), sorted(statics)


def exits(statements):
    for op, *values in statements:
        if op in ("return", "break", "continue"):
            return True
        if op in ("block", "unsafe") and exits(values[0]):
            return True
        if op == "if" and exits(values[1]) and exits(values[2]):
            return True
        if op == "match" and values[2]:
            return True
    return False


def match_exits(arms):
    return bool(arms) and all(exits(arm[4]) for arm in arms)


class Oracle:
    def __init__(self, data, package):
        self.project = json.loads(data)
        self.program = self.project["program"]
        self.functions = self.program["functions"]
        self.declarations = {(file, offset) for file, source in enumerate(self.project["sources"])
                             for _, offset in source["names"]}
        self.specializations = self.project.get("specializations", {})
        self.ownership = {(file, offset): operation for file, offset, operation in self.project.get("ownership", [])}
        self.moves = {(file, start): end for file, start, end in self.project["moves"]}
        self.types = {tuple(item["key"]): item["shape"] for item in self.program["types"]["definitions"]}
        self.type_names = {tuple(item["key"]): item["name"] for item in self.program["types"]["definitions"]}
        self.type_instances = self.program["types"]["instantiated_from"]
        self.representations = {tuple(item["key"]): item["representation"]
                                for item in self.program["types"]["definitions"]}
        self.package = LockedSources(package) if package is not None else None
        self.nominals = set()

    def extents(self):
        return {(self.source_name(source["logical"]), int(offset)): extent
                for source in self.project["sources"] for offset, extent in source["extents"].items()}

    def type(self, value):
        kind, fields = variant(value)
        if kind in ("Void", "Bool"):
            return kind.lower()
        if kind == "Integer":
            return ("i" if fields["signed"] else "u") + ("size" if fields["index"] else str(fields["bits"]))
        if kind == "Aggregate":
            shape, parts = variant(self.types[tuple(fields)])
            if shape == "Array":
                return f"[{self.type(parts['element'])}; {parts['length']}]"
            if shape == "Reference":
                return ("&mut " if parts["mutable"] else "&") + self.type(parts["inner"])
            if shape == "Record":
                self.nominals.add(tuple(fields))
                return self.nominal_type(tuple(fields))
            if shape == "Tuple":
                tail = "," if len(parts) == 1 else ""
                return "(" + ", ".join(self.type(element) for element in parts) + tail + ")"
            if shape == "Memory":
                return parts
            if shape == "Object" and parts["kind"] == "Vector":
                return f"VectorStorage<{self.type(parts['element'])}>"
            if shape == "Enumeration":
                family = parts["kind"]
                variants = parts["variants"]
                def payload(index):
                    ty = variants[index]["payload"]
                    if ty is None:
                        return "void"
                    wrapper, fields = variant(self.types[tuple(ty["Aggregate"])])
                    require(wrapper == "Tuple" and len(fields) == 1, "builtin sum payload must use a one-field tuple")
                    return self.type(fields[0])
                if family == "Allocation":
                    return "AllocError"
                if family == "Text":
                    return "TextError"
                if family == "Result":
                    return f"Result<{payload(0)}, {payload(1)}>"
                if family == "Option":
                    return f"Option<{payload(1)}>"
                if family == "Declared":
                    self.nominals.add(tuple(fields))
                    return self.nominal_type(tuple(fields))
        raise AssertionError(f"unhandled seed type: {value}")

    def nominal_type(self, key):
        name = self.type_names[key]
        source = self.type_instances.get("zeo_type_" + bytes(key).hex())
        if source and source[3]:
            arguments = []
            for argument in source[3]:
                kind, value = variant(argument)
                require(kind == "Type", f"seed nominal value argument needs its declared type: {name}")
                arguments.append(self.type(value))
            return name + "<" + ", ".join(arguments) + ">"
        return name

    def identity(self, index):
        function = self.functions[index]
        source = self.project["sources"][function["file"]]
        offset = function["offset"]
        names = [name for name, start in source["names"] if offset == start]
        require(len(names) == 1,
                f"unsupported seed function identity: {source['logical']}:{offset}")
        substitutions = []
        if function["specialization"]:
            info = self.specializations.get(function["symbol"])
            require(info and info["name"] == names[0] and info["offset"] == offset,
                    f"missing seed specialization identity: {source['logical']}:{offset}")
            for argument in info["arguments"]:
                if "type" in argument:
                    substitutions.append(self.type(argument["type"]))
                else:
                    ty, spelling = argument["value"]
                    if ty != "bool":
                        digits = spelling.removeprefix("-").replace("_", "")
                        base = 0 if digits.startswith(("0x", "0o", "0b")) else 10
                        number = int(digits, base)
                        spelling = str(-number if spelling.startswith("-") else number)
                    substitutions.append(f"{ty}={spelling}")
        return self.source_name(source["logical"]), offset, names[0], ", ".join(substitutions)

    def source_name(self, logical):
        if self.package:
            root = self.project["sources"][self.functions[self.program["main"]]["file"]]["logical"]
            owner, relative = logical.rsplit(":", 1)
            logical = self.package.logical(relative, None if owner == root.rsplit(":", 1)[0] else owner)
        return logical

    def static_identity(self, value):
        source = self.project["sources"][value["file"]]["logical"]
        return self.source_name(source), value["offset"], value["name"]

    def expr(self, value):
        if value is None:
            return None
        start = value["source_offset"]
        move = (self.function_file, start)
        if move in self.moves:
            ty = self.type(value["ty"])
            operand = self.expr({**value, "source_offset": None})
            return ["transfer", ty, None, start, self.moves[move], operand]
        kind, fields = variant(value["kind"])
        offset = None
        ty = self.type(value["ty"])
        if kind == "Integer":
            op, payload = "integer", [int(fields)]
        elif kind == "Bool":
            op, payload = "boolean", [fields]
        elif kind == "Local":
            op, payload = "local", [self.locals[fields]]
        elif kind == "Static":
            storage = self.program["statics"][fields]
            require(storage["ty"] == value["ty"], "seed static use has a different type from its storage")
            op, payload = "static", [self.static_identity(storage)]
        elif kind == "Void":
            op, payload = "void", []
        elif kind in ("Not", "Unary", "Binary", "CompoundAssign"):
            if kind == "Not":
                fields = ["!", fields]
            operator, *operands = fields
            op = {"Not": "unary", "Unary": "unary", "Binary": "binary", "CompoundAssign": "compound-assign"}[kind]
            if kind == "CompoundAssign":
                operator = operator.removesuffix("=")
            payload = [operator, *(self.expr(child) for child in operands)]
            if operator in CHECKED_BINARY:
                offset = value["source_offset"]
        elif kind == "Reference":
            child = fields[0]
            child_kind, child_fields = variant(child["kind"])
            if child_kind == "Borrow":
                place_kind, place = variant(child_fields["kind"])
                if place_kind == "Deref" and self.type(place["ty"]).startswith("&"):
                    require(ty.removeprefix("&").removeprefix("mut ") == self.type(child_fields["ty"]),
                            "seed reborrow changes its pointee type")
                    return ["reborrow", ty, None, self.expr(place)]
            return self.expr(child)
        elif kind == "Discard" and (self.function_file, value["source_offset"]) in self.ownership:
            offset = value["source_offset"]
            op, payload = "discharge", [self.ownership[self.function_file, offset], self.expr(fields)]
        elif kind in ("Assign", "Discard", "Borrow", "BorrowTemp", "Deref"):
            op = {"Assign": "assign", "Discard": "discard", "Borrow": "borrow",
                  "BorrowTemp": "borrow-temporary", "Deref": "dereference"}[kind]
            payload = [self.expr(child) for child in (fields if kind == "Assign" else [fields])]
        elif kind == "Call":
            callee, arguments = fields
            projected = self.aggregate_equality(callee, arguments)
            if projected is None:
                self.pending.add(callee)
                op, payload = "call", [self.identity(callee), [self.expr(child) for child in arguments]]
                offset = value["source_offset"]
            else:
                op, payload = projected
        elif kind == "Numeric":
            name, arguments = fields
            op, payload = "numeric", [name, [self.expr(child) for child in arguments]]
            offset = value["source_offset"]
        elif kind == "Convert":
            mode, number, operand = fields
            op, payload = "convert", [mode, self.type(number), self.expr(operand)]
            offset = value["source_offset"]
        elif kind == "ConvertedLiteral":
            mode, converted, failed, integer_source = fields
            require(integer_source and "Integer" in converted["kind"], "unsupported seed converted literal")
            op, payload = "converted-integer", [mode, self.expr(converted), failed]
            offset = value["source_offset"]
        elif kind == "Memory":
            operation, arguments = fields
            variant_name, options = variant(operation)
            if variant_name == "Vector":
                return self.vector(options, arguments, ty, value["source_offset"])
            spelling = {
                "Heap": "heap", "End": "end", "Release": "release", "Resize": "resize",
                "Copy": "copy", "Fill": "fill", "Length": "length",
                "SliceAsConst": "shared-slice-view", "SliceAsMut": "mutable-slice-view",
                "RawNull": "raw-null", "RawSlice": "raw-slice", "RawSliceMut": "raw-slice-mut",
                "Raw": "raw-buffer", "RawRefMut": "raw-ref-mut",
            }
            if variant_name == "HeapAllocate":
                name = "heap-allocate-or-panic" if options["panic"] else "heap-allocate"
            elif variant_name == "Allocate" and options["initialized"]:
                name = "fixed-allocate-or-panic" if options["panic"] else "fixed-allocate"
            elif variant_name == "Slice":
                name = "slice-mut" if options["mutable"] else "slice"
            elif variant_name == "SliceFromArray":
                (source,) = arguments
                self.check_array_reference(source["ty"], options["length"], options["mutable"])
                name = "array-slice-mut" if options["mutable"] else "array-slice"
            elif variant_name == "Subslice":
                name = "subslice-mut" if ty == "SliceMut" else "subslice"
            elif variant_name == "Text":
                operation, size = variant(options)
                names = {"Bytes": "text-bytes", "Length": "text-length", "Validate": "text-validate"}
                require(operation in names, f"unhandled seed text operation: {operation}")
                name = names[operation]
                if operation == "Validate" and size is not None:
                    self.check_array_reference(arguments[0]["ty"], size, False)
            else:
                require(variant_name in spelling, f"unhandled seed memory operation: {operation}")
                name = spelling[variant_name]
            op, payload = "intrinsic", [name, [self.expr(child) for child in arguments]]
            offset = value["source_offset"]
        elif kind == "Variant":
            tag, value_payload = fields
            if value_payload is not None and ty.startswith(("Result<", "Option<")):
                tag_kind, aggregate = variant(reference_value(value_payload)["kind"])
                require(tag_kind == "Aggregate" and len(aggregate) == 1 and aggregate[0][0] == 0,
                        "invalid builtin sum payload")
                value_payload = aggregate[0][1]
                op, payload = "variant", [tag, self.expr(value_payload)]
            elif value_payload is not None:
                enum, enum_fields = variant(self.types[tuple(value["ty"]["Aggregate"])])
                require(enum == "Enumeration" and enum_fields["variants"][tag]["payload"] == value_payload["ty"],
                        "seed variant payload differs from its layout")
                payload_kind, initializers = variant(reference_value(value_payload)["kind"])
                require(payload_kind == "Aggregate", "seed variant payload is not an aggregate")
                op, payload = "variant-fields", [tag, [[index, self.expr(child)] for index, child in initializers]]
            else:
                op, payload = "variant", [tag, None]
        elif kind == "Try":
            operand, returns, cleanup, failure_site = fields
            require(failure_site is None, "seed test failure site needs normalization")
            op, payload = "try", [self.expr(operand), self.type(returns), self.scoped_body(cleanup)]
        elif kind == "String":
            op, payload = "bytes", [fields]
        elif kind == "Field":
            op, payload = "field", [self.expr(fields[0]), fields[1]]
        elif kind == "Match":
            mapped = self.map_error(fields, ty)
            if mapped is not None:
                op, payload = "map-error", mapped
            else:
                op, payload = "match", [self.expr(fields["value"]), self.arms(fields["arms"])]
                if fields["diverges"]:
                    ty = "diverges"
        elif kind == "Aggregate" and ty.startswith("["):
            require([index for index, _ in fields] == list(range(len(fields))), "seed array initializer order changed")
            op, payload = "array", [[self.expr(child) for _, child in fields]]
        elif kind == "Aggregate":
            op, payload = "aggregate", [[[index, self.expr(child)] for index, child in fields]]
        elif kind == "Repeat":
            op, payload = "repeat", [self.expr(fields[0]), fields[1]]
        elif kind == "Index":
            base, index, site = fields
            op, payload = "index", [self.expr(base), self.expr(index), site["length"]]
            offset = site["offset"]
        elif kind == "SliceIndex":
            op, payload = "slice-index", [self.expr(child) for child in fields]
            offset = value["source_offset"]
        elif kind == "If" and not fields["comptime"]:
            op, payload = "if", [self.expr(fields["condition"]), self.block(fields["yes"]), self.block(fields["no"])]
            if fields["diverges"]:
                ty = "diverges"
        else:
            raise AssertionError(f"unhandled seed expression: {kind}")
        return [op, ty, offset, *payload]

    def check_array_reference(self, ty, length, mutable):
        ref_kind, ref = variant(self.types[tuple(ty["Aggregate"])])
        require(ref_kind == "Reference" and ref["mutable"] == mutable,
                "seed operation mutability differs from its reference")
        kind, storage = variant(self.types[tuple(ref["inner"]["Aggregate"])])
        require(kind == "Array" and storage["length"] == length,
                "seed operation length differs from its array storage")

    def vector(self, operation, arguments, ty, offset):
        name, options = variant(operation)
        if name in ("Heap", "Push", "Pop"):
            element = self.type(options)
        elif name == "Get":
            name = "GetMut" if options["mutable"] else "Get"
            element = self.type(options["element"])
        else:
            require(name in ("Grow", "Clear", "Length", "Capacity", "End"), f"unsupported vector operation: {name}")
            storage = self.type(arguments[0]["ty"]).removeprefix("&").removeprefix("mut ")
            require(storage.startswith("VectorStorage<") and storage.endswith(">"), "invalid vector operand")
            element = storage.removeprefix("VectorStorage<")[:-1]
        return ["vector", ty, offset, name, element, [self.expr(child) for child in arguments]]

    def aggregate_equality(self, callee, arguments):
        # Validate the seed's synthesized helper before projecting its
        # tag and payload comparisons as a single checked operation.
        if len(arguments) != 2:
            return None
        proof = self.derived_equality_helper(callee, None, set())
        if proof is None:
            return None
        self.require_call_argument_types(callee, arguments)
        operation, dependencies = proof
        self.projected_helpers.update(dependencies)
        return operation, [self.expr(argument) for argument in arguments]

    def require_call_argument_types(self, callee, arguments):
        require([argument["ty"] for argument in arguments]
                == [ty for _, ty in self.functions[callee]["parameters"]],
                "seed equality callee parameters differ from checked argument types")

    def derived_equality_helper(self, callee, expected_type, active):
        function = self.functions[callee]
        if (callee in active or function["result"] != "Bool" or len(function["parameters"]) != 2
                or (function["file"], function["offset"]) in self.declarations
                or function["boundary"] or function["contracts"] or function["task"]):
            return None
        first, second = function["parameters"]
        if first[1] != second[1] or not isinstance(first[1], dict) or "Aggregate" not in first[1]:
            return None
        ref_kind, ref = variant(self.types[tuple(first[1]["Aggregate"])])
        if ref_kind != "Reference" or ref["mutable"] or not isinstance(ref["inner"], dict):
            return None
        ty = ref["inner"]
        if expected_type is not None and ty != expected_type:
            return None
        shape, atom = variant(self.types[tuple(ty["Aggregate"])])
        body = function["body"]
        active = active | {callee}
        if shape == "Record":
            helpers = self.record_equality(body, atom["fields"], first[0], second[0], active)
            return ("record-equal", helpers | {callee}) if helpers is not None else None
        if shape != "Enumeration" or atom["kind"] != "Declared":
            return None
        if any(arm["payload"] for arm in atom["variants"]):
            helpers = self.enum_payload_equality(body, atom["variants"], first[0], second[0], active)
            return ("variant-equal", helpers | {callee}) if helpers is not None else None
        if len(body) != 3 or "Local" not in body[0] or "Local" not in body[1] or "Return" not in body[2]:
            return None
        temporaries = []
        for index, param in enumerate((first, second)):
            local, value = body[index]["Local"]
            match = value["kind"].get("Match")
            if not match or match["diverges"] or len(match["arms"]) != len(atom["variants"]):
                return None
            dereferenced = match["value"]["kind"].get("Deref")
            if dereferenced is None:
                return None
            indicated = dereferenced["kind"].get("Reference", [dereferenced])[0]
            if indicated["kind"].get("Local") != param[0]:
                return None
            for tag, arm in enumerate(match["arms"]):
                if (arm["tag"] != tag or arm["guard"] or arm["literal"] is not None
                        or arm["body"] or arm["cleanup"] or arm["bindings"]
                        or arm["tail"] is None or arm["tail"]["kind"] != {"Integer": str(tag)}):
                    return None
            temporaries.append(local)
        returned = body[2]["Return"]
        if returned["mode"] != "Ordinary" or any(returned["cleanup"].values()) or returned["value"] is None:
            return None
        binary = returned["value"]["kind"].get("Binary")
        if not binary or binary[0] != "==" or [part["kind"].get("Local") for part in binary[1:]] != temporaries:
            return None
        return "variant-equal", {callee}

    @staticmethod
    def wrapped_local(value, operation):
        reference = value["kind"].get("Reference", [value])[0]
        if operation == "Deref":
            dereferenced = value["kind"].get("Deref")
            return Oracle.wrapped_local(dereferenced, None) if dereferenced is not None else None
        if operation == "Borrow":
            reference = reference["kind"].get("Borrow")
        return reference["kind"].get("Local") if reference is not None else None

    @staticmethod
    def ordinary_return(statement):
        returned = statement.get("Return")
        if returned and returned["mode"] == "Ordinary" and not any(returned["cleanup"].values()):
            return returned["value"]
        return None

    def returns_bool(self, statements, truth):
        value = self.ordinary_return(statements[0]) if len(statements) == 1 else None
        return value is not None and value["kind"] == {"Bool": truth}

    def primitive_equality(self, index, ty):
        target = self.functions[index]
        params = target["parameters"]
        if (len(params) != 2 or target["result"] != "Bool" or len(target["body"]) != 1
                or (target["file"], target["offset"]) in self.declarations
                or target["contracts"] or target["boundary"] or target["task"]):
            return False
        if ty != "Bool" and (not isinstance(ty, dict) or "Integer" not in ty):
            return False
        for _, param in params:
            if not isinstance(param, dict) or "Aggregate" not in param:
                return False
            shape, ref = variant(self.types[tuple(param["Aggregate"])])
            if shape != "Reference" or ref["mutable"] or ref["inner"] != ty:
                return False
        value = self.ordinary_return(target["body"][0])
        binary = value["kind"].get("Binary") if value else None
        return bool(binary and binary[0] == "=="
                    and [self.wrapped_local(operand, "Deref") for operand in binary[1:]] == [p[0] for p in params])

    def field_comparison(self, statement, ty, active):
        branches = statement.get("If")
        if not branches or branches[2] or not self.returns_bool(branches[1], False):
            return None
        predicate = branches[0]["kind"].get("Not")
        call = predicate["kind"].get("Call") if predicate else None
        if not call or len(call[1]) != 2:
            return None
        if self.primitive_equality(call[0], ty):
            self.require_call_argument_types(*call)
            return call[1], {call[0]}
        nested = self.derived_equality_helper(call[0], ty, active)
        if nested is not None:
            self.require_call_argument_types(*call)
        return (call[1], nested[1]) if nested is not None else None

    def record_equality(self, statements, fields, lhs, rhs, active):
        if len(statements) != len(fields) + 1 or not self.returns_bool(statements[-1:], True):
            return None
        helpers = set()
        for index, (statement, field) in enumerate(zip(statements, fields)):
            comparison = self.field_comparison(statement, field["ty"], active)
            if comparison is None:
                return None
            arguments, dependencies = comparison
            for operand, binding in zip(arguments, (lhs, rhs)):
                borrowed = reference_value(operand)["kind"].get("Borrow")
                projected = borrowed["kind"].get("Field") if borrowed else None
                if not projected or projected[1] != index or self.wrapped_local(projected[0], "Deref") != binding:
                    return None
            helpers.update(dependencies)
        return helpers

    def enum_payload_equality(self, body, variants, lhs, rhs, active):
        def matching(statements, binding):
            match = statements[0].get("Match") if len(statements) == 1 else None
            if match and match["diverges"] and not match["dispatch"] and self.wrapped_local(match["value"], "Deref") == binding:
                return match["arms"]
            return []

        def selects(arm, tag):
            return arm["tag"] == tag and arm["literal"] is None and not (arm["guard"] or arm["cleanup"] or arm["tail"])

        outer = matching(body, lhs)
        if len(outer) != len(variants):
            return None
        helpers = set()
        for tag, (alternative, left) in enumerate(zip(variants, outer)):
            inner = matching(left["body"], rhs)
            if not selects(left, tag) or len(inner) != 2:
                return None
            right, other = inner
            if not selects(right, tag) or not selects(other, None) or other["bindings"] or not self.returns_bool(other["body"], False):
                return None
            payload = alternative["payload"]
            elements = []
            if payload:
                shape, fields = variant(self.types[tuple(payload["Aggregate"])])
                if shape == "Tuple":
                    elements = fields
                elif shape == "Record":
                    elements = [field["ty"] for field in fields["fields"]]
                else:
                    return None
            first, second = left["bindings"], right["bindings"]
            if ([field for _, *field in first] != [[idx, ty] for idx, ty in enumerate(elements)]
                    or [field for _, *field in second] != [[idx, ty] for idx, ty in enumerate(elements)]):
                return None
            statements = right["body"]
            if len(statements) != len(elements) + 1 or not self.returns_bool(statements[-1:], True):
                return None
            for statement, ty, left_field, right_field in zip(statements, elements, first, second):
                comparison = self.field_comparison(statement, ty, active)
                if comparison is None:
                    return None
                arguments, dependencies = comparison
                if [self.wrapped_local(arg, "Borrow") for arg in arguments] != [left_field[0], right_field[0]]:
                    return None
                helpers.update(dependencies)
        return helpers

    def arms(self, arms):
        result = []
        for arm in arms:
            with local_scope(self):
                tag, literal = arm["tag"], arm["literal"]
                bindings = [[self.bind(binding), index, self.type(ty)] for binding, index, ty in arm["bindings"]]
                selector = "tag" if tag is not None else "integer" if literal is not None else "any"
                result.append(match_arm(selector, tag if literal is None else int(literal), bindings, self.expr(arm["guard"]),
                                        self.body(arm["body"]), self.expr(arm["tail"]), self.scoped_body(arm["cleanup"])))
        return result

    def map_error(self, info, ty):
        # Recognize the seed's choice to lower map_err as an exhaustive
        # two-arm match. Only accept forwarding Ok and applying one mapper
        # to the original Err payload.
        arms = info["arms"]
        if not ty.startswith("Result<") or len(arms) != 2 or info["diverges"]:
            return None
        calls = []
        for index, arm in enumerate(arms):
            if arm["tag"] != index or arm["guard"] or arm["cleanup"] or arm["literal"] is not None:
                return None
            tail = arm["tail"]
            if tail is None or "Variant" not in tail["kind"] or tail["kind"]["Variant"][0] != index:
                return None
            if any(field != 0 for _, field, _ in arm["bindings"]) or len(arm["bindings"]) > 1:
                return None
            bound = [item[0] for item in arm["bindings"]]
            data = tail["kind"]["Variant"][1]
            value = None
            if data is not None:
                kind, payload = variant(reference_value(data)["kind"])
                if kind != "Aggregate" or len(payload) != 1 or payload[0][0] != 0:
                    return None
                value = payload[0][1]
            if index == 0:
                if arm["body"] or (value is None and bound) or (value is not None and
                                                               [value["kind"].get("Local")] != bound):
                    return None
                continue
            if value is None:
                if len(arm["body"]) != 1 or "Expression" not in arm["body"][0]:
                    return None
                value = arm["body"][0]["Expression"]
            elif arm["body"]:
                return None
            kind, payload = variant(value["kind"])
            if kind != "Call" or value["source_offset"] is not None:
                return None
            mapper, arguments = payload
            if [argument["kind"].get("Local") for argument in arguments] != bound:
                return None
            calls.append(mapper)
        self.pending.add(calls[0])
        return [self.expr(info["value"]), self.identity(calls[0])]

    def block(self, block):
        with local_scope(self):
            return self.body(block["statements"]), self.expr(block["tail"]), self.scoped_body(block["cleanup"])

    def scoped_body(self, body):
        with local_scope(self):
            return self.body(body)

    def body(self, body):
        result = []
        for item in body:
            op, fields = variant(item)
            if op == "Local":
                key, value = fields
                lowered = self.expr(value)
                result.append(["declare", self.bind(key), self.type(value["ty"]), lowered])
            elif op == "Uninitialized":
                key, ty = fields
                result.append(["declare", self.bind(key), self.type(ty), None])
            elif op == "Return":
                require(fields["mode"] == "Ordinary", "unhandled seed return mode")
                result.append(["return", self.expr(fields["value"]), self.scoped_body(fields["cleanup"]["normal"]),
                               self.scoped_body(fields["cleanup"]["error"])])
            elif op == "While" and not fields["targeted"]:
                result.append(["while", self.expr(fields["condition"]), self.scoped_body(fields["body"])])
            elif op == "For" and not fields["targeted"]:
                start = self.expr(fields["start"])
                end = self.expr(fields["end"])
                with local_scope(self):
                    binding = self.bind(fields["var"])
                    result.append(["for", binding, start, end, fields["inclusive"], self.body(fields["body"])])
            elif op == "Unsafe":
                result.append(["unsafe", self.scoped_body(fields)])
            elif op == "If":
                condition, yes, no = fields
                result.append(["if", self.expr(condition), self.scoped_body(yes), self.scoped_body(no)])
            elif op == "Match" and not fields["dispatch"]:
                result.append(["match", self.expr(fields["value"]), self.arms(fields["arms"]), fields["diverges"]])
            elif op == "VerificationBarrier":
                result.append(["barrier", *fields])
            elif op in ("Break", "Continue") and fields is None:
                result.append([op.lower()])
            elif op == "Expression":
                result.append(statement_expression(self.expr(fields)))
            elif op == "Block":
                nested = self.scoped_body(fields)
                if nested and nested[0][:2] == ["barrier", "LoopControl"]:
                    result.extend(nested)
                else:
                    result.append(["block", nested])
            else:
                raise AssertionError(f"unhandled seed statement: {op}")
        return result

    def bind(self, key):
        self.locals[key] = len(self.locals)
        return self.locals[key]

    def layouts(self):
        result = []
        done = set()
        while self.nominals - done:
            key = next(iter(self.nominals - done))
            done.add(key)
            name = self.nominal_type(key)
            kind, fields = variant(self.types[key])
            repr = self.representations[key]
            form = ("native" if repr is None else "transparent" if repr["transparent"]
                    else "packed" if repr["packed"] else "c")
            alignment = "-" if repr is None or repr["alignment"] is None else str(repr["alignment"])
            if kind == "Record":
                result.append(["layout", name, "record", form, alignment,
                               "resource" if fields["resource"] else "-",
                               "local" if fields["local"] else "-"])
                for index, field in enumerate(fields["fields"]):
                    result.append(["layout-field", name, "-", str(index), "-" if fields["tuple"] else field["name"],
                                   self.type(field["ty"])])
            elif kind == "Enumeration":
                result.append(["layout", name, "enum", form, alignment])
                for tag, arm in enumerate(fields["variants"]):
                    result.append(["layout-variant", name, str(tag), arm["name"]])
                    if arm["payload"] is None:
                        continue
                    payload, members = variant(self.types[tuple(arm["payload"]["Aggregate"])])
                    if payload == "Tuple":
                        elements = [("-", ty) for ty in members]
                    else:
                        require(payload == "Record", f"unknown seed variant payload: {payload}")
                        elements = [(field["name"], field["ty"]) for field in members["fields"]]
                    for index, (field, ty) in enumerate(elements):
                        result.append(["layout-field", name, str(tag), str(index), field, self.type(ty)])
            else:
                raise AssertionError(f"unknown seed nominal layout: {kind}")
        return sorted(result)

    def normalize(self):
        self.pending = set(self.roots())
        if not self.package:
            self.pending.update(index for index, f in enumerate(self.functions)
                                if (f["file"], f["offset"]) in self.declarations)
        self.projected_helpers = set()
        done = {item["initializer"] for item in self.program["statics"]}
        statics = self.static_values()
        result = []
        while self.pending:
            index = self.pending.pop()
            if index in done:
                continue
            done.add(index)
            function = self.functions[index]
            self.function_file = function["file"]
            require(not (function["contracts"] or function["task"]), "unsupported seed contract or task")
            self.locals = {}
            types = []
            for binding, ty in function["parameters"]:
                self.bind(binding)
                types.append(self.type(ty))
            identity = self.identity(index)
            boundary = {None: "zeo", "Import": "c-import", "Export": "c-export"}[function["boundary"]]
            if boundary != "zeo":
                require(function["symbol"] == identity[2], "C symbol differs from declaration")
            result.append((identity, types, self.type(function["result"]), self.body(function["body"]), boundary))
        require(self.reachable_indices() <= done | self.projected_helpers,
                "seed normalization omitted an indexed callable")
        return self.project["pointer_bits"], self.identity(self.program["main"]), sorted(result), self.layouts(), statics

    def static_values(self):
        statics = []
        self.locals = {}
        for storage in self.program["statics"]:
            initializer = self.functions[storage["initializer"]]
            self.function_file = initializer["file"]
            require(initializer["result"] == storage["ty"] and not initializer["parameters"]
                    and initializer["boundary"] is None, "invalid seed static initializer signature")
            (statement,) = initializer["body"]
            kind, returned = variant(statement)
            require(kind == "Return" and returned["mode"] == "Ordinary"
                    and not any(returned["cleanup"].values()), "invalid seed static initializer control flow")
            value = self.expr(returned["value"])
            statics.append((self.static_identity(storage), storage["mutable"], storage["visibility"],
                            self.type(storage["ty"]), value))
        return sorted(statics)

    def roots(self):
        return sorted({self.program["main"],
                       *(item["initializer"] for item in self.program["statics"]),
                       *(index for index, function in enumerate(self.functions) if function["boundary"] == "Export")})

    def reachable_indices(self):
        pending = self.roots()
        visited = set()
        while pending:
            index = pending.pop()
            if index in visited:
                continue
            visited.add(index)
            values = [self.functions[index]["body"]]
            while values:
                item = values.pop()
                if isinstance(item, list):
                    values.extend(item)
                elif isinstance(item, dict):
                    if "kind" in item and "ty" in item and "source_offset" in item:
                        kind, fields = variant(item["kind"])
                        if kind in ("Call", "TaskCreate"):
                            pending.append(fields[0])
                        elif kind == "FunctionPointer":
                            pending.append(fields)
                        elif kind == "ClosureCall":
                            pending.append(fields["function"])
                        elif kind == "Static":
                            pending.append(self.program["statics"][fields]["initializer"])
                    values.extend(item.values())
        return visited

    def reachable(self):
        visited = self.reachable_indices()
        return {
            "indexed_functions": len(visited),
            "c_imports": sum(self.functions[index]["boundary"] == "Import" for index in visited),
            "generated_functions": sum(self.functions[index]["generated"] for index in visited),
            "specializations": sum(self.functions[index]["specialization"] for index in visited),
            "callables_without_original_declarations": [
                {"symbol": function["symbol"], "source": self.project["sources"][function["file"]]["logical"],
                 "offset": function["offset"]}
                for index in sorted(visited)
                for function in [self.functions[index]]
                if (function["file"], function["offset"]) not in self.declarations
            ],
            "static_initializers": [
                {"source": self.project["sources"][item["file"]]["logical"], "offset": item["offset"],
                 "name": item["name"], "function": item["initializer"]}
                for item in self.program["statics"]
            ],
        }


def write(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def run(out, label, binary, argv, cwd, env=None):
    result = subprocess.run([str(binary), *argv], cwd=cwd, capture_output=True, env=env, timeout=420)
    (out / f"{label}.stdout").write_bytes(result.stdout)
    (out / f"{label}.stderr").write_bytes(result.stderr)
    write(out / f"{label}.json", {"argv": [str(binary), *argv], "cwd": str(cwd), "status": result.returncode})
    return result


def negative_controls(label, actual, expected):
    changes = {}
    invalid = {}
    for key, row in actual.nodes.items():
        op = row[6]
        if op == "binary" and row[7] == "&&" and label == "control-flow":
            changes.setdefault("invert-short-circuit", [(key, 7, "||")])
            changes.setdefault("swap-operands", [(key, 8, row[9]), (key, 9, row[8])])
        if op == "index" and label == "array-return":
            changes.setdefault("change-array-bound", [(key, 9, str(int(row[9]) + 1))])
        if op == "slice-index" and label == "locked-slices":
            changes.setdefault("drop-slice-check", [(key, 3, "-")])
        if op == "numeric" and label == "locked-numeric" and row[7] == "wrapping_sub":
            changes.setdefault("change-overflow-mode", [(key, 7, "saturating_sub")])
        if op == "converted-integer" and label == "locked-numeric" and row[10] == "true":
            changes.setdefault("accept-inexact-conversion", [(key, 10, "false")])
        if op == "vector" and label == "locked-vector" and row[7] == "Capacity":
            changes.setdefault("use-length-for-capacity", [(key, 7, "Length")])
        if op == "discharge" and label == "locked-ownership" and row[7] == "assume_released":
            changes.setdefault("replace-audited-release-with-leak", [(key, 7, "leak")])
        if op == "integer" and label == "locked-settings" and row[4] == "u32" and int(row[7]) == actual.bits:
            changes.setdefault("change-target-width", [(key, 7, str(int(row[7]) + 1))])
        if op == "binary" and row[7] == "/" and label == "cleanup":
            changes.setdefault("move-trap-site", [(key, 3, str(int(row[3]) + 1))])
        if op == "return" and row[8] != row[9] and label == "cleanup":
            head = actual.nodes[row[8]]
            if head[8] != row[9]:
                outer = actual.nodes[head[8]]
                changes.setdefault("reverse-cleanup", [(row[8], 7, outer[7]), (head[8], 7, head[7])])
        if label == "package" and op == "call":
            other = next(file for file in actual.sources if file not in (row[0], "-"))
            invalid.setdefault("move-call-to-other-file", ([(key, 0, other)], "different source"))
        if label == "package" and op == "binary" and row[7] == "/":
            other = next(file for file in actual.sources if file not in (row[0], "-"))
            invalid.setdefault("move-division-to-other-file", ([(key, 0, other)], "different source"))
            invalid.setdefault("extend-past-eof", ([(key, 2, str(len(actual.source_bytes[row[0]]) + 1))],
                                                   "invalid node location"))
        if label == "locations" and op == "block" and row[7] != "-":
            first = row[7]
            tail = actual.nodes[first][5]
            if tail != "-" and actual.nodes[tail][6] == "tail":
                invalid.setdefault("evaluate-tail-early", ([(key, 7, tail), (tail, 5, first), (first, 5, "-")],
                                                          "tail must be terminal"))
        if label == "locations" and op == "binary" and actual.nodes[row[9]][6] == "transfer":
            ordinary = actual.nodes[row[8]]
            transfer = actual.nodes[row[9]]
            moved = actual.nodes[transfer[7]]
            require(ordinary[6] == moved[6] == "local" and ordinary[7] != moved[7] and ordinary[4] == moved[4],
                    "transfer location witness requires two distinct bindings of the same type")
            changes.setdefault("change-transfer-binding", [(transfer[7], 7, ordinary[7])])
            changes.setdefault("change-transfer-site", [(row[9], 1, str(int(transfer[1]) - 1))])
        if label == "cleanup" and op == "defer":
            parent = actual.nodes[row[7]][8]
            if parent != "-":
                invalid.setdefault("register-outer-defer-again", ([(key, 7, parent)], "different site"))
        if label == "failure-cleanup" and op == "try" and row[9] != "-":
            invalid.setdefault("drop-propagation-cleanup", ([(key, 9, "-")], "wrong cleanup on propagation"))
        if label == "failure-cleanup" and op == "cleanup" and row[9] == "on-error":
            changes.setdefault("run-errdefer-on-success", [(key, 9, "always")])
        if label == "matching" and op == "map-error":
            other = next(identity for identity, args in actual.functions
                         if identity != row[8] and not args)
            changes.setdefault("retarget-mapper", [(key, 8, other)])
        if label == "matching" and op == "arm":
            tail = row[11]
            if actual.nodes[tail][6] == "tail":
                invalid.setdefault("cycle-direct-arm-tail", ([(tail, 5, tail)], "direct arm tail must be terminal"))
        if label == "variants" and op == "variant-fields":
            first = row[8]
            second = actual.nodes[first][5]
            if second != "-":
                changes.setdefault("swap-variant-fields", [(first, 7, actual.nodes[second][7]),
                                                           (second, 7, actual.nodes[first][7])])
        if label == "reborrow" and op == "reborrow":
            changes.setdefault("drop-reborrow-operation", [(key, 6, "borrow")])
    required = {
        "control-flow": {"invert-short-circuit", "swap-operands"},
        "array-return": {"change-array-bound"},
        "locked-slices": {"drop-slice-check"},
        "locked-numeric": {"change-overflow-mode", "accept-inexact-conversion"},
        "locked-vector": {"use-length-for-capacity"},
        "locked-ownership": {"replace-audited-release-with-leak"},
        "locked-settings": {"change-target-width"},
        "cleanup": {"move-trap-site", "reverse-cleanup"},
        "failure-cleanup": {"run-errdefer-on-success"},
        "locations": {"change-transfer-binding", "change-transfer-site"},
        "matching": {"retarget-mapper"},
        "variants": {"swap-variant-fields"},
        "reborrow": {"drop-reborrow-operation"},
    }
    require(set(changes) == required.get(label, set()), f"{label}: missing negative controls")
    for name, edits in changes.items():
        mutated = deepcopy(actual)
        mutated.visited.clear()
        for key, field, value in edits:
            mutated.nodes[key][field] = value
        require(mutated.normalize() != expected, f"{label}: accepted corrupted evidence ({name})")
    required_invalid = {
        "package": {"move-call-to-other-file", "move-division-to-other-file", "extend-past-eof"},
        "locations": {"evaluate-tail-early"},
        "cleanup": {"register-outer-defer-again"},
        "failure-cleanup": {"drop-propagation-cleanup"},
        "matching": {"cycle-direct-arm-tail"},
    }
    require(set(invalid) == required_invalid.get(label, set()), f"{label}: missing structural controls")
    for name, (edits, reason) in invalid.items():
        mutated = deepcopy(actual)
        for key, field, value in edits:
            mutated.nodes[key][field] = value
        try:
            mutated.normalize()
        except AssertionError as error:
            require(reason in str(error), f"{name}: wrong rejection: {error}")
        else:
            raise AssertionError(f"{label}: accepted corrupted evidence ({name})")
    if label == "control-flow":
        mutated = deepcopy(actual)
        mutated.entry = next(key for key in actual.functions if key != actual.entry)
        require(mutated.normalize() != expected, "standalone entry mutation was ignored")
        changes["change-standalone-entry"] = []
    if label == "foreign":
        mutated = deepcopy(actual)
        record, = [row for row in mutated.layouts if row[0] == "layout" and row[3] == "c"]
        record[4] = "64" if record[4] != "64" else "32"
        require(mutated.normalize() != expected, "C record alignment mutation was ignored")
        changes["alter-c-alignment"] = []
    if label == "locations":
        mutated = deepcopy(actual)
        add = next(row for row in mutated.functions.values() if row[4] == "add")
        read = next(row for row in mutated.functions.values() if row[4] == "read")
        original_end = int(add[2])
        add[2] = read[2]
        first = next(row for row in mutated.nodes.values() if row[6] == "local" and int(row[2]) <= original_end)
        later = next(row for row in mutated.nodes.values() if row[6] == "local" and int(read[1]) <= int(row[1]) < int(read[2]))
        first[1:3] = later[1:3]
        require_rejection(mutated.normalize, "declaration extent differs from the seed parser")
        changes["extend-add-into-read"] = []
    if label == "locked-ownership":
        mutated = deepcopy(actual)
        discharge, = (row for row in mutated.nodes.values() if row[6:8] == ["discharge", "assume_released"])
        transfer = mutated.nodes.pop(discharge[8])
        require(transfer[6] == "transfer", "audited discharge witness has no transfer")
        discharge[8] = transfer[7]
        mutated.visited.clear()
        require(mutated.normalize() != expected, "audited discharge accepted an omitted explicit transfer")
        changes["omit-audited-transfer"] = []
        for column, qualifier in ((5, "resource"), (6, "local")):
            mutated = deepcopy(actual)
            record, = (row for row in mutated.layouts if row[0] == "layout" and row[2] == "record")
            require(record[column] == qualifier, f"ownership witness has no {qualifier} qualifier")
            record[column] = "-"
            require(mutated.normalize() != expected, f"checked layout omitted the {qualifier} qualifier")
            changes[f"drop-{qualifier}-qualifier"] = []
    if label == "compiler":
        mutated = deepcopy(actual)
        transfers = [row for row in mutated.nodes.values() if row[6] == "transfer"]
        require(transfers and all(row[4] != "bool" for row in transfers), "compiler must exercise non-bool transfers")
        for row in transfers:
            row[4] = "bool"
        require_rejection(mutated.normalize, "transfer type differs from its operand")
        changes["retype-compiler-transfers"] = []
    if label == "specializations":
        calls = sum(row[6] == "call" for row in actual.nodes.values())
        require(calls == 6 and len(actual.functions) == 7, "incomplete specialization witness")
        mutated = deepcopy(actual)
        row = next(row for row in mutated.nodes.values() if row[6] == "call" and row[8] == "u8")
        row[8] = "u16"
        require(mutated.normalize() != expected, "specialization retarget was ignored")
        changes["retarget-specialization"] = []
        explicit = deepcopy(actual)
        value_call = next(row for row in explicit.nodes.values() if row[6] == "call" and row[8] == "usize=0, usize=3")
        value_call[8] = "usize=1, usize=3"
        require(explicit.normalize() != expected, "value specialization retarget was ignored")
        changes["retarget-comptime-value"] = []
    if label == "statics":
        # Remove an unreferenced declaration together with its initializer.
        # It must still contribute to the program's initialization roots.
        mutated = deepcopy(actual)
        key = next(key for key, row in mutated.statics.items() if row[4] == "UNREAD")
        _, _, _, _, _, _, _, _, initializer = mutated.statics.pop(key)
        del mutated.nodes[initializer]
        mutated.visited.clear()
        require(mutated.normalize() != expected, "an unreferenced static initializer was omitted")
        changes["omit-unread-static"] = []
    return sorted(changes.keys() | invalid.keys())


def require_rejection(probe, reason):
    try:
        probe()
    except AssertionError as error:
        require(reason in str(error), f"wrong rejection, expected {reason!r}: {error}")
    else:
        raise AssertionError(f"corruption accepted, expected {reason!r}")


def calls_in(value):
    if isinstance(value, dict):
        if "Call" in value:
            yield value["Call"]
        for child in value.values():
            yield from calls_in(child)
    elif isinstance(value, list):
        for child in value:
            yield from calls_in(child)


def compiler_seed_controls(reference, expected):
    mutant = deepcopy(reference)
    run, = (index for index in mutant.reachable_indices()
            if (mutant.functions[index]["file"], mutant.functions[index]["offset"]) in mutant.declarations
            and mutant.identity(index)[0::2] == ("src/driver/main.zeo", "run"))

    def helper_pointee(index):
        (_, ty), *_ = mutant.functions[index]["parameters"]
        return mutant.type(mutant.types[tuple(ty["Aggregate"])]["Reference"]["inner"])

    other, = (index for index in mutant.projected_helpers if helper_pointee(index).endswith("::LockPolicy"))
    calls = [call for call in calls_in(mutant.functions[run]["body"])
             if call[0] in mutant.projected_helpers and helper_pointee(call[0]).endswith("::Stage")]
    require(calls and mutant.derived_equality_helper(other, None, set())[0] == "variant-equal",
            "compiler must exercise distinct projected enum equality helpers")
    calls[0][0] = other
    require_rejection(mutant.normalize, "seed equality callee parameters differ from checked argument types")

    mutant = deepcopy(reference)
    resolution, = (index for index in mutant.reachable_indices()
                   if (mutant.functions[index]["file"], mutant.functions[index]["offset"]) in mutant.declarations
                   and mutant.identity(index)[2] == "resolve_with_visibility")
    match = mutant.functions[resolution]["body"][-1]["Match"]
    require(match["diverges"], "compiler must exercise a diverging statement match")
    match["diverges"] = False
    require(mutant.normalize() != expected, "seed statement match fallthrough mutation was ignored")
    return ["retarget-synthesized-enum-equality", "change-statement-match-fallthrough"]


def differential(out, label, oracle, candidate, path, env, target=None):
    selection = [path.name, target] if target else [path.name]
    want = run(out, label + "-seed", oracle, selection, path.parent)
    options = [path.name, "--target", target, "--locked"] if target else [path.name]
    got = run(out, label + "-candidate", candidate, ["checked", *options, "--diagnostic-format=json"], path.parent, env)
    require(want.returncode == 0, f"{label}: Rust checked program was unavailable")
    reference = Oracle(want.stdout, path if target is not None else None)
    if got.returncode != 0:
        require(got.returncode == 1 and not got.stdout, f"{label}: failure published a checked body")
        diagnostics = json.loads(got.stderr)["diagnostics"]
        require(diagnostics, f"{label}: missing diagnostic")
        return {"status": "rejected", "diagnostics": diagnostics,
                "seed_functions": len(reference.functions), "seed_sources": len(reference.project["sources"]),
                "seed_indexed_closure": reference.reachable() if target else None}
    require(not got.stderr, f"{label}: successful lowering emitted diagnostics")
    actual = Candidate(got.stdout, path, reference.extents())
    expected = reference.normalize()
    observed = actual.normalize()
    write(out / f"{label}-expected.json", expected)
    write(out / f"{label}-observed.json", observed)
    require(expected == observed, f"{label}: normalized checked bodies differ")
    controls = negative_controls(label, actual, expected)
    if label == "variants":
        mutant = deepcopy(reference)
        helpers = (mutant.functions[index]["body"] for index in mutant.projected_helpers)
        body = next(body for body in helpers if len(body) == 1 and "Return" in body[0])
        body[0]["Return"]["value"]["kind"]["Binary"][0] = "!="
        try:
            mutated = mutant.normalize()
        except AssertionError as error:
            require("unsupported seed function identity" in str(error), f"primitive Eq mutation: {error}")
        else:
            require(mutated != expected, "the seed observer ignored a changed payload comparison")
        controls.append("change-seed-payload-comparison")
    report = {"status": "matched", "functions": len(actual.functions), "nodes": len(actual.nodes),
              "layout_rows": len(actual.layouts), "static_initializers": len(actual.statics),
              "explicit_transfers": sum(row[6] == "transfer" for row in actual.nodes.values()),
              "resource_records": sum(row[0] == "layout" and row[5:6] == ["resource"] for row in actual.layouts),
              "negative_controls": controls}
    if label == "compiler":
        report["seed_indexed_closure"] = reference.reachable()
        report["normalized_seed_helpers"] = len(reference.projected_helpers)
        controls.extend(compiler_seed_controls(reference, expected))
    return report


def unsupported_contract(out, oracle, candidate, env):
    source = out / "contract.zeo"
    source.write_text(
        "fn main() -> i32 ensures(result == 0) { return 0; }\n",
        encoding="utf-8",
    )
    seed = run(out, "contract-seed", oracle, [source.name], out)
    accepted = run(out, "contract-check", candidate, ["check", source.name], out, env)
    rejected = run(out, "contract-lowering", candidate,
                   ["checked", source.name, "--diagnostic-format=json"], out, env)
    require(seed.returncode == accepted.returncode == 0, "contract fixture must pass ordinary checking")
    require(rejected.returncode == 1 and not rejected.stdout, "unsupported contract published checked IR")
    problems = json.loads(rejected.stderr)["diagnostics"]
    require(len(problems) == 1 and problems[0]["code"] == "EDEV"
            and problems[0]["message"] == "checked lowering is not implemented for this construct",
            "unsupported contract did not reach the lowering diagnostic")
    return {"status": "matched", "negative_controls": ["reject-unsupported-contract"]}


def rejection_controls(out, oracle, candidate, env):
    cases = {
        "missing-main": ("", "E0001"),
        "generic-main": ("fn main<T>() -> i32 { return 0; }", "E0001"),
        "literal-index": ("fn main() -> i32 { return [0][1]; }", "E0302"),
        "constant-index": ("const INDEX: usize = 1; fn main() -> i32 { return [0][INDEX]; }", "E0302"),
        "short-circuit-index": ("fn main() -> i32 { const a = [0]; if false && a[1] == 0 { return 2; } return 0; }",
                                "E0302"),
    }
    package = out / "invalid-package"
    shutil.copytree(ROOT / "benchmarks/fixtures/checked-ir/package", package)
    (package / "src/app/main.zeo").write_text(cases["constant-index"][0], encoding="utf-8")

    def reject(label, cwd, seed_args, flags, code):
        seed = run(out, label + "-seed", oracle, seed_args, cwd)
        args = ["checked", *flags, "--diagnostic-format=json"]
        dev = run(out, label + "-candidate", candidate, args, cwd, env)
        require(seed.returncode == dev.returncode == 1 and not seed.stdout and not dev.stdout,
                f"{label}: invalid program published checked IR")
        require(f"[{code}]" in seed.stderr.decode(), f"{label}: wrong seed diagnostic")
        messages = json.loads(dev.stderr)["diagnostics"]
        require(len(messages) == 1 and messages[0]["code"] == code, f"{label}: wrong candidate diagnostic")
        if code == "E0302":
            require(messages[0]["message"] == "array index is out of bounds", f"{label}: wrong bounds diagnostic")

    for label, (text, code) in cases.items():
        source = out / f"{label}.zeo"
        source.write_text(text, encoding="utf-8")
        reject(label, out, [source.name], [source.name], code)
    reject("package-constant-index", package, ["package.toml", "app"],
           ["package.toml", "--target", "app", "--locked"], "E0302")
    return {"status": "matched", "negative_controls": [*cases, "package-constant-index"]}


def locked_witness_package(out, compiler, name):
    package = out / name
    driver = package / "src/driver"
    driver.mkdir(parents=True)
    for file in ("package.toml", "package.lock"):
        shutil.copyfile(compiler / file, package / file)
    shutil.copytree(compiler / ".zeo-packages", package / ".zeo-packages")
    return package, driver / "main.zeo"


def locked_heap_controls(out, oracle, candidate, compiler, env):
    package, source = locked_witness_package(out, compiler, "heap-package")
    original = (ROOT / "benchmarks/fixtures/checked-ir/heap.zeo").read_text(encoding="utf-8")
    source.write_text(original, encoding="utf-8")
    report = differential(out, "locked-heap", oracle, candidate, package / "package.toml", env, "zeo-dev")
    require(report["status"] == "matched", "locked heap witness was rejected")
    release = "    core.mem.release(move buffer);\n"
    require(original.count(release) == 1, "ambiguity in double-release mutation")
    modified = original.replace(release, release * 2)
    (out / "double-release.zeo").write_text(modified, encoding="utf-8")
    source.write_text(modified, encoding="utf-8")
    try:
        want = run(out, "double-release-seed", oracle, ["package.toml", "zeo-dev"], package)
        got = run(out, "double-release-candidate", candidate,
                  ["checked", "package.toml", "--target", "zeo-dev", "--locked", "--diagnostic-format=json"],
                  package, env)
        require(want.returncode == got.returncode == 1 and not want.stdout and not got.stdout,
                "double release published checked IR")
        require(b"moved" in want.stderr and b"moved" in got.stderr, "double release missed the move diagnostic")
    finally:
        source.write_text(original, encoding="utf-8")
    report["negative_controls"].append("reject-double-release")
    return report


def locked_ownership_control(out, oracle, candidate, manifest, env):
    source = manifest.parent / "src/driver/main.zeo"
    original = source.read_text(encoding="utf-8")
    inside = "        std.ownership.assume_released(move handle);\n    }\n"
    outside = "    }\n    std.ownership.assume_released(move handle);\n"
    require(original.count(inside) == 1, "ambiguous audited release mutation")
    modified = original.replace(inside, outside)
    (out / "unaudited-release.zeo").write_text(modified, encoding="utf-8")
    source.write_text(modified, encoding="utf-8")
    try:
        seed = run(out, "unaudited-release-seed", oracle, [manifest.name, "zeo-dev"], manifest.parent)
        args = ["checked", manifest.name, "--target", "zeo-dev", "--locked", "--diagnostic-format=json"]
        dev = run(out, "unaudited-release-candidate", candidate, args, manifest.parent, env)
        require(seed.returncode == dev.returncode == 1 and not seed.stdout and not dev.stdout,
                "release outside its unsafe block published checked IR")
        require(all(b"ownership.assume_released requires an unsafe block" in result.stderr for result in (seed, dev)),
                "the audited release mutation failed at a different operation")
    finally:
        source.write_text(original, encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oracle", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, help="locked compiler directory to qualify")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    oracle, candidate = args.oracle.resolve(), args.candidate.resolve()
    out = args.out.resolve()
    out.mkdir(parents=True)
    empty_path = out / "empty-path"
    empty_path.mkdir()
    environment = {**os.environ, "PATH": str(empty_path)}
    cases = {
        "minimal": (ROOT / "tests/fixtures/minimal.zeo", None),
        "control-flow": (ROOT / "tests/fixtures/control_flow.zeo", None),
        "array-return": (ROOT / "benchmarks/fixtures/checked-ir/array-return.zeo", None),
        "cleanup": (ROOT / "benchmarks/fixtures/checked-ir/cleanup.zeo", None),
        "cleanup-scope": (ROOT / "benchmarks/fixtures/checked-ir/cleanup-scope.zeo", None),
        "failure-cleanup": (ROOT / "benchmarks/fixtures/checked-ir/failure-cleanup.zeo", None),
        "locations": (ROOT / "benchmarks/fixtures/checked-ir/locations.zeo", None),
        "reborrow": (ROOT / "benchmarks/fixtures/checked-ir/reborrow.zeo", None),
        "matching": (ROOT / "benchmarks/fixtures/checked-ir/matching.zeo", None),
        "variants": (ROOT / "benchmarks/fixtures/checked-ir/variants.zeo", None),
        "statics": (ROOT / "benchmarks/fixtures/checked-ir/statics.zeo", None),
        "package": (ROOT / "benchmarks/fixtures/checked-ir/package/package.toml", "app"),
    }
    for label, witness in (("methods", "methods"), ("foreign", "boundaries"), ("specializations", "specializations")):
        package = out / (label + "-package")
        shutil.copytree(ROOT / "benchmarks/fixtures/checked-ir/package", package)
        shutil.copyfile(ROOT / f"benchmarks/fixtures/checked-ir/{witness}.zeo", package / "src/app/main.zeo")
        cases[label] = (package / "package.toml", "app")
    if args.compiler:
        compiler = args.compiler.resolve()
        for witness in ("slices", "numeric", "vector", "ownership", "settings"):
            package, source = locked_witness_package(out, compiler, witness + "-package")
            shutil.copyfile(ROOT / f"benchmarks/fixtures/checked-ir/{witness}.zeo", source)
            cases["locked-" + witness] = (package / "package.toml", "zeo-dev")
        cases["compiler"] = (compiler / "package.toml", "zeo-dev")
    runs = {}
    for name, (path, target) in cases.items():
        try:
            runs[name] = differential(out, name, oracle, candidate, path, environment, target)
            if name == "locked-ownership" and runs[name]["status"] == "matched":
                locked_ownership_control(out, oracle, candidate, path, environment)
                runs[name]["negative_controls"].append("reject-release-outside-unsafe")
        except (AssertionError, KeyError, ValueError) as error:
            runs[name] = {"status": "failed", "message": str(error)}
    try:
        runs["verification-contract"] = unsupported_contract(out, oracle, candidate, environment)
    except (AssertionError, KeyError, ValueError) as error:
        runs["verification-contract"] = {"status": "failed", "message": str(error)}
    try:
        runs["rejections"] = rejection_controls(out, oracle, candidate, environment)
    except (AssertionError, KeyError, ValueError) as error:
        runs["rejections"] = {"status": "failed", "message": str(error)}
    if args.compiler:
        try:
            runs["locked-heap"] = locked_heap_controls(out, oracle, candidate, args.compiler.resolve(), environment)
        except (AssertionError, KeyError, ValueError) as error:
            runs["locked-heap"] = {"status": "failed", "message": str(error)}
    write(out / "report.json", {
        "seed_revision": SEED,
        "oracle_sha256": sha256(oracle.read_bytes()).hexdigest(),
        "candidate_sha256": sha256(candidate.read_bytes()).hexdigest(),
        "cases": runs,
    })
    return 0 if all(case["status"] == "matched" for case in runs.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
