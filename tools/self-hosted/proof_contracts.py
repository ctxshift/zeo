"""Render mathematical predicates and per-call obligations for checked contracts."""

from proof_model import VerificationError


def predicate(program, root, slots):
    if root == "-":
        return "True"
    node = program.nodes[root]
    if node.op == "local":
        if node.args[0] not in slots:
            raise VerificationError("contract predicates can refer only to parameters and result")
        name = slots[node.args[0]]
        return f"({name} = true)" if node.type == "bool" else f"(toInt {name})"
    if node.op == "boolean":
        return {"true": "True", "false": "False"}[node.args[0]]
    if node.op == "contract-integer":
        digits = node.args[0].replace("_", "")
        magnitude = digits.removeprefix("-")
        sign = "-" if magnitude != digits else ""
        if magnitude.startswith(("0b", "0o", "0x")):
            value = int(magnitude, 0)
            groups = []
            while value >= 1_000_000_000:
                value, group = divmod(value, 1_000_000_000)
                groups.append(f"{group:09d}")
            magnitude = str(value) + "".join(reversed(groups))
        return f"({sign}{magnitude.lstrip('0') or '0'} : Int)"
    if node.op == "unary" and node.args[0] in {"!", "-"}:
        operator, arg = node.args
        return f"({'¬ ' if operator == '!' else '-'}{predicate(program, arg, slots)})"
    if node.op == "binary":
        operator, left, right = node.args
        lhs = predicate(program, left, slots)
        rhs = predicate(program, right, slots)
        if program.nodes[left].type == "bool" and operator in {"==", "!="}:
            term = f"({lhs} ↔ {rhs})"
            return term if operator == "==" else f"(¬ {term})"
        operators = {"==": "=", "!=": "≠", "<": "<", "<=": "≤", ">": ">", ">=": "≥",
                     "&&": "∧", "||": "∨", "+": "+", "-": "-", "*": "*"}
        if operator in operators:
            return f"({lhs} {operators[operator]} {rhs})"
    raise VerificationError(f"{node.source}:{node.span[0]}: unsupported contract predicate {node.op}")


def checked_contracts(program, model, total):
    if not program.contracts:
        raise VerificationError("no checked scalar contracts in the selected sources")
    if program.incomplete:
        raise VerificationError("cannot enumerate all callers because checked lowering is incomplete")
    annotated = program.contracts.keys()
    if not annotated <= program.functions.keys():
        raise VerificationError("a contract has no eligible checked function body")
    requires = {index for index, (pre, _, _) in program.contracts.items() if pre != "-"}
    calls = {index: [] for index in program.functions}
    for index, function in program.functions.items():
        if function.body == "-":
            continue
        start, end = program.nodes[function.body].span
        calls[index] = sorted((node for node in program.nodes.values()
                               if node.op == "call" and node.args[0] in requires and node.source == function.source
                               and start <= node.span[0] and node.span[1] <= end), key=lambda node: node.span)
    entries = []
    statements = []

    def obligation(function, kind, suffix, text, site=None):
        identity = function.symbol("contract").removeprefix("contract_") + "_" + suffix
        prop = f"ZeoContracts.c_{identity}"
        theorem = f"ZeoProofs.contract_{identity}"
        params = [ty for _, ty in program.params(function)]
        entry = dict(kind=kind, selector=function.selector, id=identity, proposition=prop,
                     theorem=theorem, proof=f"contract-{identity}.lean", parameter_types=params)
        if site:
            entry.update(callee=program.functions[site.args[0]].selector, start=site.span[0])
        entries.append(entry)
        statements.append(f"def {prop} : Prop :=\n  {text}\n")

    selected = [index for index in program.functions if index in annotated or calls[index]]
    for index in selected:
        model.function(index)
    for index in selected:
        function = program.functions[index]
        pre, post, result_binding = program.contracts.get(index, ("-", "-", "-"))
        params = program.params(function)
        slots = {binding: f"arg{i}" for i, (binding, _) in enumerate(params)}
        binders = "".join(f" (arg{i} : {program.type(ty)})" for i, (_, ty) in enumerate(params))
        arguments = "".join(f" arg{i}" for i in range(len(params)))
        name = model.functions[index]
        assumed = f"{name}.pre{arguments}"

        def quantify(quantifier, body):
            return f"{quantifier}{binders}, {body}" if binders else body

        model.definitions.append(f"abbrev {name}.pre{binders} : Prop := {predicate(program, pre, slots)}\n")
        if pre != "-":
            obligation(function, "requires_witness", "requires", quantify("∃", assumed))
        if post != "-":
            result = program.type(function.result)
            formula = predicate(program, post, {**slots, result_binding: "result"})
            model.definitions.append(f"abbrev {name}.post{binders} (result : {result}) : Prop := {formula}\n")
        if (total and index in annotated) or post != "-":
            goal = f"{name}.post{arguments} result" if post != "-" else "True"
            result = "result" if post != "-" else "_"
            body = (f"{assumed} →\n  match {name}{arguments} with\n"
                    f"  | .ok {result} => {goal}\n  | .failed _ => {'False' if total else 'True'}")
            obligation(function, "total_correctness" if total else "postcondition", "ensures", quantify("∀", body))
            if not total:
                succeeds = f"{assumed} ∧ ∃ value, {name}{arguments} = .ok value"
                obligation(function, "success_witness", "success", quantify("∃", succeeds))
    for index in selected:
        function = program.functions[index]
        params = program.params(function)
        binders = "".join(f" (arg{i} : {program.type(ty)})" for i, (_, ty) in enumerate(params))
        arguments = "".join(f" arg{i}" for i in range(len(params)))
        name = model.functions[index]
        for ordinal, site in enumerate(calls[index]):
            symbol = f"{name}_call{ordinal}"
            model.observer(function, symbol, site, f"{model.functions[site.args[0]]}.pre")
            body = f"{name}.pre{arguments} → {symbol}{arguments} ≠ .unmet"
            obligation(function, "caller_precondition", f"call{ordinal}",
                       f"∀{binders}, {body}" if binders else body, site)
    return entries, statements
