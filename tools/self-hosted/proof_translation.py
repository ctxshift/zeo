"""Serialize bounded checked IR for the independent Lean interpreter."""

from proof_model import VerificationError


BINARY = {
    "&&": "and", "||": "or", "==": "eq", "!=": "ne", "<": "lt", "<=": "le", ">": "gt", ">=": "ge",
    "+": "add", "-": "sub", "*": "mul", "/": "div", "%": "rem", "<<": "shl", ">>": "shr",
    "&": "bitAnd", "|": "bitOr", "^": "bitXor",
}
UNARY = {"!": "not", "-": "neg", "~": "complement"}
UNIT = "(.literal .unit)"
BRIDGE = """import Model
import CheckedIR

set_option autoImplicit false
open ZeoCheckedIR

private def observe {α : Type} (encode : α → Value) : Zeo.Outcome α → Result
  | .ok value => .value (encode value)
  | .failed .integerOverflow => .failed .overflow
  | .failed .divisionByZero => .failed .zeroDivisor
  | .failed .invalidShiftCount => .failed .shiftCount
  | .failed _ => .unexpectedFailure

private def observeWord {ty : Zeo.IntType} (width : Width) : Zeo.Outcome (Zeo.Word ty) → Result :=
  observe (fun word => .integer (width.decode word.bits.toNat))

"""


def width(program, ty):
    return (program.bits, False) if ty == "usize" else (int(ty[1:]), ty.startswith("i"))


def width_term(program, ty):
    bits, signed = width(program, ty)
    return f"⟨{bits}, {str(signed).lower()}⟩"


def array(strings):
    return "[" + ", ".join(strings) + "]"


class Serializer:
    def __init__(self, program, accepted):
        self.program = program
        self.accepted = accepted
        self.nodes = 0

    def node(self, node):
        self.nodes += 1
        if self.nodes > 192:
            raise VerificationError("checked body exceeds the independent interpreter limit")
        return self.operation(node)

    def operation(self, node):
        op, args = node.op, node.args
        get = self.program.nodes.__getitem__

        def translate(index):
            return UNIT if index == "-" else self.node(get(index))

        def operand_width(index):
            ty = get(index).type
            return "none" if ty == "bool" else f"(some {width_term(self.program, ty)})"

        if op == "integer":
            return f"(.literal (.integer ({int(args[0])})))"
        if op == "boolean":
            return f"(.literal (.boolean {args[0]}))"
        if op == "void":
            return UNIT
        if op == "local":
            return f"(.read {int(args[0])})"
        if op == "declare":
            binding, initializer = args
            if initializer == "-":
                return f"(.declare {binding})"
            return f"(.store {binding} {translate(initializer)})"
        if op in {"evaluate", "discard"}:
            return f"(.discard {translate(args[0])})"
        if op == "tail":
            return translate(args[0])
        if op == "return" and args[1:] == ("-", "-", "normal"):
            return f"(.ret {translate(args[0])})"
        if op == "block" and args[1:] == ("-", "-"):
            children = list(self.program.sequence(args[0]))
            tail = self.node(children.pop()) if children and children[-1].op == "tail" else UNIT
            return f"(.block {array(map(self.node, children))} {tail})"
        if op == "if":
            return f"(.branch {' '.join(map(translate, args))})"
        if op == "unary":
            operator, operand = args
            return f"(.unary .{UNARY[operator]} {operand_width(operand)} {translate(operand)})"
        if op == "binary":
            operator, left, right = args
            return f"(.binary .{BINARY[operator]} {operand_width(left)} {translate(left)} {translate(right)})"
        if op in {"assign", "compound-assign"} and get(args[-2]).op == "local":
            place, rhs = args[-2:]
            binding, = get(place).args
            if op == "assign":
                return f"(.store {binding} {translate(rhs)})"
            return f"(.update {binding} .{BINARY[args[0]]} {operand_width(place)} {translate(rhs)})"
        if op == "call" and not args[1]:
            callee, _, operands = args
            if callee not in self.accepted:
                raise VerificationError("callee is outside independent checked IR coverage")
            values = array(map(self.node, self.program.sequence(operands)))
            return f"(.call {self.accepted[callee]} {values})"
        raise VerificationError(f"{op} is outside independent checked IR coverage")


def obligation(program, fn, model_name, index, name):
    params, reference, call = [], [], [model_name]
    for i, (_, ty) in enumerate(program.params(fn)):
        arg = f"x{i}"
        if ty == "bool":
            params.append(f"({arg} : Bool)")
            reference.append(f".boolean {arg}")
            call.append(arg)
        else:
            bits, _ = width(program, ty)
            params.append(f"({arg} : BitVec {bits})")
            reference.append(f".integer (Width.decode {width_term(program, ty)} {arg}.toNat)")
            call.append(f"⟨{arg}⟩")
    quantifier = "∀ " + " ".join(params) + ", " if params else ""
    if fn.result == "bool":
        observe = "observe Value.boolean"
    elif fn.result == "void":
        observe = "observe (fun _ => .unit)"
    else:
        observe = f"observeWord {width_term(program, fn.result)}"
    return (f"def {name} : Prop :=\n  {quantifier}"
            f"ZeoCheckedIR.run ZeoIR.program ZeoIR.fuel {index} {array(reference)} =\n"
            f"    {observe} ({' '.join(call)})\n")


def translation(program, bodies):
    covered, uncovered = [], []
    accepted = {}
    ir = []
    obligations = [BRIDGE]
    proofs = {}
    targets = []
    nodes = 0
    for index, (function, model_name, body) in enumerate(bodies):
        selector = function.selector.copy()
        if function.kind == "law":
            clause = "ensures" if body == function.body else "requires"
            selector["declaration"] = f"$law_{clause}_{function.name}"
        types = [ty for _, ty in program.params(function)]
        bits = sum(1 if ty == "bool" else width(program, ty)[0] for ty in types)
        builder = Serializer(program, accepted)
        try:
            if bits > 8:
                raise VerificationError("input domain exceeds eight bits")
            code = builder.node(program.nodes[body])
        except VerificationError as error:
            uncovered.append(dict(function=selector, reason=str(error)))
            continue
        if function.kind != "law":
            accepted[function.id] = index
        nodes += builder.nodes
        params = array(binding for binding, _ in program.params(function))
        ir.append(f"({index}, {{ params := {params}, body := {code} }})")
        prop = f"ZeoEquivalence.f_{index}"
        theorem = f"ZeoEquivalenceProofs.f_{index}"
        file = f"translation-{index}.lean"
        covered.append(dict(function=selector, input_bits=bits, proposition=prop, theorem=theorem))
        targets.append((file, theorem, prop))
        proofs[file] = f"by unfold {prop}; decide +kernel"
        obligations.append(obligation(program, function, model_name, index, prop))
    checked_ir = ("import Zeo.CheckedIR\n\nopen ZeoCheckedIR\n\ndef ZeoIR.program : Program := "
                  + array(ir) + f"\n\ndef ZeoIR.fuel : Nat := {4 * nodes + 32}\n")
    return (dict(covered=covered, uncovered=uncovered), targets, proofs,
            {"CheckedIR.lean": checked_ir.encode(), "Equivalence.lean": "\n".join(obligations).encode()})
