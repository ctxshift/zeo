"""Translate the self-hosted checked proof report into scalar Lean models."""

from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path
import re


class VerificationError(Exception):
    pass


@dataclass(frozen=True)
class Function:
    id: str
    source: str
    span: tuple[int, int]
    name: str
    arguments: str
    result: str
    parameters: str
    body: str
    kind: str
    requires: str = "-"

    @property
    def selector(self):
        return dict(source=self.source, declaration=self.name)

    def symbol(self, prefix):
        return f"{prefix}_{self.source.encode().hex()}_{self.name.encode().hex()}"


@dataclass(frozen=True)
class Node:
    source: str
    span: tuple[int, int]
    type: str
    next: str
    op: str
    args: tuple[str, ...]


class Program:
    def __init__(self, report, loose, paired=None):
        rows = [line.split("\t") for line in report.split("\n") if line]
        if not rows or rows.pop(0) != ["proof-program", "2"]:
            raise VerificationError("expected a checked-proof report from zeo-dev")
        self.sources = {"-": loose.name}
        self.inputs = {}
        logical = {}
        self.functions = {}
        self.laws = []
        self.contracts = {}
        self.incomplete = False
        self.nodes = {}
        self.bits = None
        self.report = []
        for row in rows:
            kind, *fields = row
            if kind == "proof-input":
                index, digest, path, identity = fields
                path = Path(path).resolve() if path else loose if loose.suffix == ".zeo" else None
                if paired:
                    path = paired[path.name]
                self.inputs[index] = (digest, path)
                logical[index] = identity
                self.report.append([kind, index, digest])
                continue
            self.report.append(row)
            if kind == "checked-program" and fields[0] == "7":
                self.bits = int(fields[1])
            elif kind == "source":
                index, _ = fields
                self.sources[index] = self.inputs[index][1].name if paired else logical[index]
                self.report[-1] = [kind, index, self.sources[index]]
            elif kind == "incomplete":
                self.incomplete = True
            elif kind == "contract":
                if len(fields) not in (4, 6):
                    raise VerificationError("invalid checked contract row")
                declaration, pre, post, result = fields[:4]
                if (not re.fullmatch(r"[0-9]+", declaration)
                        or any(not re.fullmatch(r"[0-9]+|-", value) for value in (pre, post, result))
                        or (pre, post) == ("-", "-") or (post != "-" and result == "-")):
                    raise VerificationError("invalid checked contract row")
                # The current layout carries the checked clause keyword offsets.
                if len(fields) == 6 and any(
                    not re.fullmatch(r"[0-9]+", offset) if clause != "-" else offset != "-"
                    for clause, offset in zip((pre, post), fields[4:])
                ):
                    raise VerificationError("invalid checked contract offsets")
                self.contracts[declaration] = (pre, post, result)
            elif kind in {"function", "law", "node"}:
                index, file, start, end, *values = fields
                source = self.sources[file]
                span = (int(start), int(end))
                if kind == "node":
                    _, ty, following, operation, *operands = values
                    self.nodes[index] = Node(source, span, ty, following, operation, tuple(operands))
                elif kind == "function":
                    _, name, args, result, params, body, linkage = values
                    if not args:
                        self.functions[index] = Function(index, source, span, name, args,
                                                         result, params, body, linkage)
                else:
                    name, params, requires, ensures = values
                    self.laws.append(Function(index, source, span, name, "", "bool", params,
                                              ensures, "law", requires))
        if self.bits not in {32, 64} or not self.inputs:
            raise VerificationError("unsupported checked-proof target or missing proof inputs")

    def source_inputs(self):
        inputs = []
        for index, (digest, path) in self.inputs.items():
            source = self.sources[index if index in self.sources else "-"]
            if path is None or sha256(path.read_bytes()).hexdigest() != digest:
                raise VerificationError(f"cannot revalidate checked source {source}")
            inputs.append(dict(source=source, sha256=digest))
        return sorted(inputs, key=lambda item: item["source"])

    def sequence(self, index):
        seen = set()
        while index != "-":
            if index in seen:
                raise VerificationError("cyclic checked node sequence")
            seen.add(index)
            node = self.nodes[index]
            yield node
            index = node.next

    def params(self, function):
        return [(node.args[0], node.type) for node in self.sequence(function.parameters)]

    def type(self, ty):
        if ty == "bool":
            return "Bool"
        if ty in {"void", "never"}:
            return "Unit"
        return f"Word ({self.width(ty)})"

    def width(self, ty):
        if ty == "usize":
            return f"IntType.u {self.bits}"
        if re.fullmatch(r"[iu](?:[1-9][0-9]{0,2})", ty) and int(ty[1:]) <= 128:
            return f"IntType.{ty[0]} {ty[1:]}"
        raise VerificationError(f"type {ty} is outside checked scalar proof coverage")


ARITHMETIC = {"+": "add", "-": "sub", "*": "mul", "/": "div", "%": "rem"}
SHIFTS = {"<<": "left", ">>": "right"}
PURE_WORD = {"&": "bitAnd", "|": "bitOr", "^": "bitXor", "==": "eq", "!=": "ne",
             "<": "lt", "<=": "le", ">": "gt", ">=": "ge"}


class Model:
    def __init__(self, program):
        self.program = program
        self.definitions = []
        self.bodies = []
        self.functions = {}
        self.active = set()
        self.temporary = 0
        self.probe = None

    def add(self, function, name, body):
        params = self.program.params(function)
        binders = " ".join(f"(a{binding} : {self.program.type(ty)})" for binding, ty in params)
        slots = {binding: f"a{binding}" for binding, _ in params}
        expr = self.node(self.program.nodes[body], slots, lambda value, _: f".ok {value}")
        self.definitions.append(f"@[zeo_model_unfold] def {name} {binders} : Outcome ({self.program.type(function.result)}) :=\n  {expr}\n")
        self.bodies.append((function, name, body))

    def function(self, index):
        if index in self.active:
            raise VerificationError("recursive call is outside checked scalar proof coverage")
        if index not in self.functions:
            fn = self.program.functions.get(index)
            if fn is None or fn.kind != "zeo":
                raise VerificationError(f"callee {index} has no eligible checked scalar body")
            name = fn.symbol("ZeoGenerated.fn") + "_"
            if any(previous == name for previous in self.functions.values()):
                raise VerificationError(f"ambiguous checked function {fn.selector}")
            self.active.add(index)
            self.add(fn, name, fn.body)
            self.active.remove(index)
            self.functions[index] = name
        return self.functions[index]

    def fresh(self):
        self.temporary += 1
        if self.temporary > 20000:
            raise VerificationError("checked scalar model exceeds expansion limit")
        return f"v{self.temporary}"

    def bind(self, outcome, slots, next_value):
        name = self.fresh()
        bind = "ContractObservation.bindOutcome" if self.probe else "Outcome.bind"
        return f"{bind} ({outcome}) (fun {name} => {next_value(name, slots)})"

    def observer(self, function, symbol, site, predicate):
        self.function(function.id)
        parameters = self.program.params(function)
        binders = " ".join(f"(a{binding} : {self.program.type(ty)})" for binding, ty in parameters)
        slots = {binding: f"a{binding}" for binding, _ in parameters}
        self.probe = site, predicate
        try:
            body = self.node(self.program.nodes[function.body], slots, lambda value, _: f".ok {value}")
        finally:
            self.probe = None
        self.definitions.append(f"@[zeo_model_unfold] def {symbol} {binders} : ContractObservation "
                                f"({self.program.type(function.result)}) :=\n  {body}\n")

    def binary(self, op, left, right, ty, slots, next_value):
        if op in ARITHMETIC:
            return self.bind(f"Word.binary .trap .{ARITHMETIC[op]} {left} {right}", slots, next_value)
        if op in SHIFTS:
            return self.bind(f"Word.shift .trap .{SHIFTS[op]} {left} {right}", slots, next_value)
        if ty == "bool" and op in {"==", "!="}:
            return next_value(f"({left} {'==' if op == '==' else '!='} {right})", slots)
        return next_value(f"(Word.{PURE_WORD[op]} {left} {right})", slots)

    def statements(self, statements, slots, done):
        if not statements:
            return done("()", slots)
        return self.node(statements[0], slots, lambda _, current: self.statements(statements[1:], current, done))

    def operands(self, operands, slots, values, done):
        if not operands:
            return done(values, slots)
        return self.node(operands[0], slots, lambda value, current:
                         self.operands(operands[1:], current, [*values, value], done))

    def node(self, node, slots, done):
        try:
            return self.expression(node, slots, done)
        except (KeyError, ValueError) as error:
            raise VerificationError(f"{node.source}:{node.span[0]}: unsupported checked {node.op}: {error}") from error

    def expression(self, node, slots, done):
        self.program.type(node.type)
        op, args = node.op, node.args
        get = self.program.nodes.__getitem__

        def value(index, next_value):
            return self.node(get(index), slots, next_value)

        if op == "integer":
            integer = int(args[0])
            return done(f"(Word.ofInt ({self.program.width(node.type)}) ({integer}))", slots)
        if op == "boolean":
            return done({"true": "true", "false": "false"}[args[0]], slots)
        if op == "void":
            return done("()", slots)
        if op == "local":
            local = slots[args[0]]
            if local is None:
                raise ValueError("read before initialization")
            return done(local, slots)
        if op == "tail":
            return value(args[0], done)
        if op in {"evaluate", "discard"}:
            return value(args[0], lambda _, current: done("()", current))
        if op == "declare":
            binding, initializer = args
            if initializer == "-":
                return done("()", {**slots, binding: None})
            return value(initializer, lambda result, current: done("()", {**current, binding: result}))
        if op == "return" and args[1:] == ("-", "-", "normal"):
            return ".ok ()" if args[0] == "-" else value(args[0], lambda result, _: f".ok {result}")
        if op == "block" and args[1:] == ("-", "-"):
            sequence = list(self.program.sequence(args[0]))

            def scoped(value, current):
                return done(value, {binding: current[binding] for binding in slots})

            if sequence and sequence[-1].op == "tail":
                return self.statements(sequence[:-1], slots, lambda _, current:
                                       self.node(sequence[-1], current, scoped))
            return self.statements(sequence, slots, scoped)
        if op == "if":
            condition, yes, no = args

            def branch(result, current):
                positive = self.node(get(yes), current, done)
                negative = done("()", current) if no == "-" else self.node(get(no), current, done)
                return f"(if {result} then {positive} else {negative})"

            return value(condition, branch)
        if op == "unary":
            operator, operand = args

            def unary(result, current):
                if operator == "-":
                    return self.bind(f"Word.neg .trap {result}", current, done)
                rendered = {"!": f"(!{result})", "~": f"(Word.bitNot {result})"}[operator]
                return done(rendered, current)

            return value(operand, unary)
        if op == "binary":
            operator, lhs, rhs = args

            def binary(left, current):
                if operator in {"&&", "||"}:
                    right = self.node(get(rhs), current, done)
                    if operator == "&&":
                        return f"(if {left} then {right} else {done('false', current)})"
                    return f"(if {left} then {done('true', current)} else {right})"
                return self.node(get(rhs), current, lambda right, final:
                                 self.binary(operator, left, right, get(lhs).type, final, done))

            return value(lhs, binary)
        if op in {"assign", "compound-assign"}:
            place = get(args[-2])
            if place.op != "local":
                raise ValueError("assignment destination is not a scalar local")
            binding, = place.args

            def assign(result, current):
                def update(updated, final):
                    return done("()", {**final, binding: updated})

                if op == "assign":
                    return update(result, current)
                old = current[binding]
                if old is None:
                    raise ValueError("compound assignment before initialization")
                return self.binary(args[0], old, result, place.type, current, update)

            return value(args[-1], assign)
        if op == "call" and args[1] == "":
            callee, _, operands = args
            name = self.function(callee)
            def invoke(values, current):
                continued = self.bind(" ".join([name, *values]), current, done)
                if self.probe and node is self.probe[0]:
                    condition = " ".join([self.probe[1], *values])
                    return f"(if {condition} then {continued} else .unmet)"
                return continued

            return self.operands(list(self.program.sequence(operands)), slots, [], invoke)
        raise ValueError("operation is outside checked scalar proof coverage")

    def lean(self):
        return ("import Zeo\nimport Zeo.ContractObservation\n\nset_option autoImplicit false\nopen Zeo\n\n"
                + "\n".join(self.definitions))
