"""Reconcile checked instances with the seed's source graph and locked sources."""

from collections import Counter, defaultdict
from functools import cached_property
import platform
import re

from resolver_differential import require


KINDS = {"function": "Function", "method": "Method", "record": "Struct", "enum": "Enum",
         "constant": "Constant", "static": "Static", "interface": "Interface"}
KEYWORDS = {"Function": b"fn", "Method": b"fn", "Struct": b"struct", "Enum": b"enum",
            "Constant": b"const", "Static": b"static", "Interface": b"interface"}
MODIFIERS = rb"(?:(?:pub|private|async|unsafe|extern\s+C|resource|(?:derive|repr)\([^()]*\))\s+)*"
TOKENS = re.compile(rb'''//[^\n]*|/\*[\s\S]*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])'|->|\w+|[^\s]''')
PLATFORM_TEST = rb"(?:core|std)\.comptime\.is_(windows|linux|macos|aarch64)\(\)"
PLATFORM_IF = re.compile(rb"\bcomptime\s+if\s+(" + PLATFORM_TEST + rb"(?:\s*\|\|\s*" + PLATFORM_TEST + rb")*)\s*(\{)")


class OracleLocations:
    def __init__(self, graph, workspace):
        self.logical = {}
        self.modules = {}
        self.sources = {}
        self.line_starts = {}
        for module in graph["modules"]:
            for path in module["files"]:
                package, _ = module["id"].rsplit(":", 1)
                suffix = "src/" + path.split("/src/", 1)[1] if "/src/" in path else path
                logical = f"{package}/{suffix}" if path.startswith(".zeo-packages/") else path
                self.logical[path] = logical
                self.modules[logical] = module["id"]
                source = (workspace / path).read_bytes()
                self.sources[logical] = source
                self.line_starts[path] = [0] + [m.end() for m in re.finditer(b"\n", source)]

    def span(self, span):
        path = span["file"]
        starts = self.line_starts[path]
        return (self.logical[path], starts[span["line"] - 1] + span["column"] - 1,
                starts[span["end_line"] - 1] + span["end_column"] - 1)

    def text(self, site):
        path, start, end = site
        return self.sources[path][start:end]


def add_unique(mapping, key, value, label):
    require(key not in mapping, f"duplicate {label}: {key}")
    mapping[key] = value


def angle_list(data, *, complete=False):
    """Read one angle-delimited list, preserving nested type arguments."""
    require(data.startswith(b"<"), f"missing argument list: {data[:100]!r}")
    stack = [b">"]
    delimiters = {b"<": b">", b"(": b")", b"[": b"]"}
    items = []
    start = 1
    for token in TOKENS.finditer(data, 1):
        value = token.group()
        if value in delimiters:
            stack.append(delimiters[value])
        elif value == stack[-1]:
            stack.pop()
            if not stack:
                if complete:
                    require(token.end() == len(data), "trailing text in serialized arguments")
                items.append(data[start:token.start()].strip())
                return items
        elif value == b"," and len(stack) == 1:
            items.append(data[start:token.start()].strip())
            start = token.end()
    raise AssertionError(f"unterminated argument list: {data[:100]!r}")


def argument_list(arguments):
    if not arguments:
        return ()
    return tuple(part.decode() for part in angle_list(f"<{arguments}>".encode(), complete=True))


def blocks(source):
    starts = []
    ends = {}
    for token in TOKENS.finditer(source):
        if token.group() == b"{":
            starts.append(token.start())
        elif token.group() == b"}":
            require(starts, f"unmatched closing block at {token.start()}")
            ends[starts.pop()] = token.end()
    require(not starts, f"unclosed block at {starts}")
    return ends


def platform_branches(path, source, ends):
    system = {"Darwin": b"macos", "Linux": b"linux", "Windows": b"windows"}.get(platform.system())
    enabled = {system}
    if platform.machine().lower() in ("arm64", "aarch64"):
        enabled.add(b"aarch64")
    for guard in PLATFORM_IF.finditer(source):
        begin = guard.start(4)
        if begin not in ends:
            continue  # Text in a comment or string.
        end = ends[begin]
        if not (set(re.findall(PLATFORM_TEST, guard[1])) & enabled):
            yield path, begin, end
            continue
        alternate = re.match(rb"\s*else\s*(if\b|\{)", source[end:])
        if alternate is None:
            continue
        begin = end + alternate.start(1)
        if alternate[1] == b"{":
            yield path, begin, ends[begin]
        else:
            arms = re.match(rb"if\s+" + PLATFORM_TEST + rb"\s*(\{)", source[begin:])
            require(arms is not None, f"unknown platform alternate at {path}:{begin}")
            end = ends[begin + arms.start(2)]
            tail = re.match(rb"\s*else\s*(\{)", source[end:])
            yield path, begin, ends[end + tail.start(1)] if tail else end


class SourceOracle:
    def __init__(self, graph, workspace):
        self.locations = OracleLocations(graph, workspace)
        self.by_span = {}
        self.declarations = {}
        self.functions = defaultdict(dict)
        self.types = defaultdict(dict)
        self.aliases = defaultdict(dict)
        self.calls = defaultdict(dict)
        self.foreign = {}
        self.roots = set()
        self.implementations = defaultdict(list)
        self.block_ends = {}
        self.interfaces = set()
        self.inactive = defaultdict(set)
        for path, source in self.locations.sources.items():
            ends = blocks(source)
            self.block_ends[path] = ends
            self.inactive[path].update(platform_branches(path, source, ends))
            for match in re.finditer(rb"(?m)^[ \t]*(impl)\s+([^{}]+)(\{)", source):
                if match.start(3) not in ends:
                    continue
                start = match.start(1)
                self.declarations[path, start, ""] = "Implementation", "checked"
                self.implementations[path].append((start, ends[match.start(3)], match[2].strip()))
        for symbol in graph["symbols"]:
            span = self.locations.span(symbol["span"])
            path, start, _ = span
            kind = KINDS[symbol["kind"]]
            source = self.locations.sources[path]
            match = re.search(rb"\b" + MODIFIERS + KEYWORDS[kind] + rb"\s+\Z", source[:start])
            require(match is not None, f"seed {kind} has no corresponding declaration at {span}")
            decl = path, match.start(), symbol["name"]
            status = "checked"
            if kind == "Method" and self.implementation(span) is None:
                status = "signature"
                self.interfaces.add(decl)
            add_unique(self.declarations, decl, (kind, status), "seed declaration")
            add_unique(self.by_span, span, decl, "seed declaration span")
            if kind == "Function":
                add_unique(self.functions[symbol["module"]], symbol["name"], span, "seed function")
            if kind in ("Struct", "Enum", "Interface"):
                self.types[symbol["module"]][symbol["name"]] = symbol["module"] + "::" + symbol["name"]
            if symbol["boundary"] == "import":
                abi = re.match(rb"extern\s+(\w+)\s+fn\s+", match.group())
                require(abi is not None, f"missing foreign ABI at {span}")
                self.foreign[decl] = abi[1].decode(), symbol["link_name"]
            if (kind == "Function" and symbol["module"] == graph["entry"] and symbol["name"] == "main"
                    or symbol["boundary"] == "export"):
                self.roots.add(span)
        require(self.roots, "the seed graph has no executable roots")
        for item in graph["imports"]:
            path, start, _ = self.locations.span(item["span"])
            before = self.locations.sources[path][:start]
            explicit = re.search(rb"\buse\s+\Z", before)
            if explicit:
                decl = path, explicit.start(), item["path"]
                add_unique(self.declarations, decl, ("Import", "discovered"), "seed import")
            self.aliases[path][item["alias"]] = item["target"]
        for call in graph["calls"]:
            site = self.locations.span(call["span"])
            caller = self.locations.span(call["caller"]) if call["caller"] else None
            add_unique(self.calls[caller], site, call, "seed call")

    def implementation(self, span):
        return next((header for start, end, header in self.implementations[span[0]]
                     if start < span[1] < end), None)

    @cached_property
    def spans(self):
        return {decl: span for span, decl in self.by_span.items()}

    @cached_property
    def parameters(self):
        parameters = {}
        for span, decl in self.by_span.items():
            if self.declarations[decl][0] not in ("Function", "Method"):
                continue
            header = self.locations.sources[span[0]][span[2]:].lstrip()
            items = angle_list(header) if header.startswith(b"<") else []
            parameters[span] = {}
            for part in items:
                if part.startswith(b"'"):
                    continue
                name, _, constraint = part.decode().partition(":")
                comptime = name.startswith("comptime ")
                parameters[span][name.removeprefix("comptime ").strip()] = constraint.strip() if comptime else None
        return parameters

    @cached_property
    def direct_reach(self):
        pending = list(self.roots)
        reached = set()
        while pending:
            caller = pending.pop()
            if caller in reached:
                continue
            reached.add(caller)
            pending.extend(self.locations.span(call["target"]["span"]) for call in self.calls[caller].values()
                           if call["target"])
        return reached

    def mapper(self, site, call):
        match = re.search(rb"\.map_err\s*\(\s*([\w.]+)\s*\)\Z", self.locations.text(site))
        require(match is not None, f"cannot resolve mapper argument at {site}")
        qualifier, _, name = match[1].decode().rpartition(".")
        module = self.aliases[site[0]].get(qualifier) if qualifier else call["module"]
        require(name in self.functions[module], f"no seed mapper {name} at {site}")
        return self.functions[module][name]

    def dispatch(self, call, bindings):
        receiver = call["callee"].split(".", 1)[0]
        require(receiver in bindings, f"dispatch receiver {receiver} has no concrete type")
        candidates = [self.locations.span(target["span"]) for target in call["candidates"]]
        matches = []
        for span in candidates:
            header = self.implementation(span)
            require(header and b" for " in header, f"cannot read implementation at {span}")
            written = header.rsplit(b" for ", 1)[1].decode()
            module = self.locations.modules[span[0]]
            if self.types[module].get(written, written) == bindings[receiver]:
                matches.append(span)
        require(len(matches) == 1, f"ambiguous concrete dispatch for {call['callee']}: {bindings}")
        return matches[0]

    def substitution(self, site, module, target, bindings):
        written = self.locations.text(site)
        explicit = re.match(rb"[\w.]+\s*::\s*(<.*)", written, re.S)
        require(explicit is not None, f"no explicit specialization for oracle call at {site}")
        values = []
        items = angle_list(explicit[1])
        require(len(items) == len(self.parameters[target]), f"specialization arity at {site}: {items}")
        for item, comptime_type in zip(items, self.parameters[target].values(), strict=True):
            name = item.decode()
            if comptime_type:
                require(re.fullmatch(r"comptime [0-9]+", name), f"unknown comptime substitution at {site}")
                values.append(comptime_type + "=" + name.split()[1])
            else:
                qualifier, _, base = name.rpartition(".")
                scope = self.aliases[site[0]].get(qualifier) if qualifier else module
                values.append(bindings.get(name, self.types[scope].get(base, name)))
        return tuple(values)

    @cached_property
    def bodies(self):
        result = {}
        for span in self.parameters:
            if self.by_span[span] in self.foreign or self.by_span[span] in self.interfaces:
                continue
            path, _, start = span
            source = self.locations.sources[path]
            opener = next(token.start() for token in TOKENS.finditer(source, start) if token.group() == b"{")
            result[span] = path, opener, self.block_ends[path][opener]
        return result


def inside(outer, inner):
    return outer[0] == inner[0] and outer[1] <= inner[1] <= inner[2] <= outer[2]


def declaration_key(fields):
    path, start, name = fields
    return path, int(start), name


def span_key(fields):
    path, start, end = fields
    return path, int(start), int(end)


class Inventory:
    def __init__(self, data):
        self.declarations = {}
        self.reachable = {}
        self.instances = {}
        self.calls = defaultdict(dict)
        self.foreign = {}
        for line in data.decode().splitlines():
            if not line:
                continue
            tag, *fields = line.split("\t")
            if tag in ("checked", "unsupported", "rejected", "discovered"):
                kind, *site = fields
                add_unique(self.declarations, declaration_key(site), (kind, tag), "declaration disposition")
            elif tag == "method":
                *site, status = fields
                add_unique(self.declarations, declaration_key(site), ("Method", status), "method disposition")
            elif tag == "c-import":
                path, start, name, abi, link = fields
                add_unique(self.foreign, (path, int(start), name), (abi, link), "C import")
            elif tag in ("reachable", "instance", "checked-call"):
                owner = declaration_key(fields[:3]), argument_list(fields[3])
                if tag == "reachable":
                    require(len(fields) == 4, f"invalid reachable record: {owner}")
                    add_unique(self.reachable, owner, True, "reachable instance")
                elif tag == "instance":
                    require(len(fields) == 5, f"invalid body record: {owner}")
                    add_unique(self.instances, owner, fields[4], "body disposition")
                else:
                    kind, path, start, end, to_path, to_start, to_end, result = fields[4:]
                    require(kind in ("call", "signature", "intrinsic", "mapper", "substitution", "inactive"),
                            f"unknown call evidence kind {kind}")
                    site = path, int(start), int(end)
                    target = span_key((to_path, to_start, to_end)) if to_path else None
                    add_unique(self.calls[owner], (kind, site), (target, result), f"{kind} in {owner}")
            else:
                require(tag == "issue", f"unknown inventory record: {tag}")

    def check_declarations(self, oracle):
        missing = oracle.declarations.keys() - self.declarations.keys()
        extra = self.declarations.keys() - oracle.declarations.keys()
        require(not missing and not extra, f"declaration dispositions differ: missing {sorted(missing)[:4]}, extra {sorted(extra)[:4]}")
        for decl, (kind, expected) in oracle.declarations.items():
            actual_kind, status = self.declarations[decl]
            allowed = {expected}
            if kind in ("Function", "Method") and expected == "checked" and decl not in oracle.foreign:
                allowed.add("unsupported")
            require(kind == actual_kind and status in allowed, f"wrong declaration disposition at {decl}: {(actual_kind, status)}")
        require(self.foreign == oracle.foreign, "C import declaration spans, ABIs or link names differ from the seed")
        require(self.calls.keys() <= self.instances.keys(), "checked calls without a body disposition")
        plain_bodies = {(oracle.by_span[span], ()) for span, parameters in oracle.parameters.items()
                        if not parameters and oracle.by_span[span] not in oracle.interfaces}
        missing_bodies = plain_bodies - self.instances.keys()
        require(not missing_bodies, f"missing body dispositions: {sorted(missing_bodies)[:4]}")
        for (decl, arguments), status in self.instances.items():
            span = oracle.spans.get(decl)
            require(span in oracle.parameters and decl not in oracle.interfaces,
                    f"body record has no matching seed callable: {decl}")
            require(len(arguments) == len(oracle.parameters[span]), f"wrong body arity: {(decl, arguments)}")
            require(status in ("checked", "unsupported"), f"invalid body disposition for {(decl, arguments)}: {status}")
            if not arguments:
                require(status == self.declarations[decl][1], f"body and declaration dispositions differ for {decl}")


def check_instance(oracle, inventory, owner, counts):
    decl, arguments = owner
    span = oracle.spans[decl]
    body = oracle.bodies.get(span)
    bindings = dict(zip(oracle.parameters[span], arguments, strict=True))
    actual = inventory.calls.get(owner, {})
    if body is None:
        require(not actual, f"body evidence for a boundary without a body: {owner}")
        return []
    inactive = {site for site in oracle.inactive[body[0]] if inside(body, site)}
    inactive = {site for site in inactive if not any(site != parent and inside(parent, site) for parent in inactive)}
    observed_inactive = {site for kind, site in actual if kind == "inactive"}
    require(inactive == observed_inactive, f"incorrect inactive branches in {owner}: {inactive ^ observed_inactive}")
    expected = set()
    edges = []
    for site, call in oracle.calls[span].items():
        if any(inside(region, site) for region in inactive):
            require(not any((kind, site) in actual for kind in ("call", "mapper", "substitution")),
                    f"call recorded in an inactive branch of {owner}: {site}")
            counts["inactive_branch_calls"] += 1
            continue
        if call["callee"].endswith(".map_err"):
            kind, target = "mapper", oracle.mapper(site, call)
        elif call["target"]:
            kind, target = "call", oracle.locations.span(call["target"]["span"])
        elif call["candidates"]:
            kind, target = "call", oracle.dispatch(call, bindings)
            counts["concrete_dispatches"] += 1
        else:
            kind, target = "call", None
        key = kind, site
        require(key in actual, f"missing {kind} for {owner} at {site}")
        seen, result = actual[key]
        if target is None:
            require(seen not in oracle.parameters, f"unrecognized callable target in {owner} at {site}: {seen}")
            counts["targetless_oracle_calls"] += 1
            continue
        require(seen == target, f"wrong {kind} target for {owner} at {site}: {seen} != {target}")
        expected.add(key)
        counts["mapper_records" if kind == "mapper" else "resolved_oracle_calls"] += 1
        target_arguments = ()
        if oracle.parameters[target]:
            target_arguments = oracle.substitution(site, call["module"], target, bindings)
            key = "substitution", site
            expected.add(key)
            require(key in actual, f"missing substitution for {owner} at {site}")
            seen, types = actual[key]
            require(seen == target and argument_list(types) == target_arguments,
                    f"wrong substitution for {owner} at {site}: {(seen, types)} != {(target, target_arguments)}")
            counts["substitution_records"] += 1
        if kind == "call":
            require(("signature", site) in actual, f"missing signature for {owner} at {site}")
        edges.append((kind, site, (oracle.by_span[target], target_arguments)))

    for (kind, site), (target, result) in actual.items():
        require(inside(body, site), f"{kind} outside its body: {owner} at {site}")
        if kind == "signature":
            call = actual.get(("call", site))
            require(call and target == call[0] and result.startswith("fn(") and result.endswith(" -> " + call[1]),
                    f"inconsistent signature for {owner} at {site}")
        if kind == "inactive":
            require(target is None and result == "void", f"invalid inactive branch evidence for {owner} at {site}")
        if kind in ("mapper", "substitution") or (kind == "call" and target in oracle.parameters):
            require((kind, site) in expected, f"unexpected {kind} edge for {owner} at {site}")
    return edges


def reconcile(oracle, inventory):
    inventory.check_declarations(oracle)
    pending = [(oracle.by_span[span], ()) for span in oracle.roots]
    reachable = set()
    edges = {}
    counts = Counter()
    while pending:
        owner = pending.pop()
        if owner in reachable:
            continue
        require(owner in inventory.reachable, f"missing reachable instance {owner}")
        require(inventory.instances.get(owner) == "checked", f"missing or unchecked reachable body {owner}")
        require(inventory.declarations[owner[0]][1] == "checked", f"unchecked reachable declaration {owner[0]}")
        reachable.add(owner)
        edges[owner] = check_instance(oracle, inventory, owner, counts)
        pending.extend(target for _, _, target in edges[owner])
    extra = inventory.reachable.keys() - reachable
    require(not extra, f"unreconciled reachable instances: {sorted(extra)[:4]}")
    reached_spans = {oracle.spans[decl] for decl, _ in reachable}
    missing = oracle.direct_reach - reached_spans
    require(not missing, f"seed's direct closure lacks checked bodies: {sorted(missing)[:4]}")
    return edges, counts
