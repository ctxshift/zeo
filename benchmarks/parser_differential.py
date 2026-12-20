"""Compare the native Zeo syntax tree with the pinned Rust parser."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import tarfile

from lexer_differential import ROOT, SEED, Run, require


DECLARATIONS = {
    "tests": "Test",
    "laws": "Law",
    "constants": "Constant",
    "statics": "Static",
    "imports": "Import",
    "cpp_imports": "CppImport",
    "c_imports": "CImport",
    "functions": "Function",
    "records": "Struct",
    "enumerations": "Enum",
    "interfaces": "Interface",
    "implementations": "Implementation",
    "schemas": "Schema",
    "generated_records": "GeneratedRecord",
}

VALID = {
    "empty": b"",
    "ordered-expressions": b"""fn exercise() -> void {
    (Callback)<i32>(value);
    ((Callback))<i32>;
    collect(left, right);
    const difference = left - right;
    const picked = make().0.1;
    const qualified = item.0.1;
    const path = location /* . */ .id. // selector
        path();
    consume(((a,b)));
    consume((()));
    accept::<comptime true, Holder<&'a mut [i32; 2]>, (u8, bool)>(qualified);
}
""",
    "result-roles": b"""fn record() -> void {
    const value = S::<X, comptime marker, comptime -2, comptime true> { x };
}
fn selector(item: T) -> X { return item.0.1; }
fn specialize() -> X { return g::<T>; }
fn conditional() -> X { return if flag { g::<Then> } else { g::<Else> }; }
fn choose() -> X { return match tag { A => g::<Arm>, B => { g::<Last> } }; }
""",
    "operators": b"""fn p(a: i32, b: i32, c: i32) -> i32 {
    a = b += c * (a + b) - c;
    a = a + b + c;
    a = a << b + c & a ^ b | c;
    const t = a != b && b >= c || (a < b) != (b < c);
    return -(a + b) / -2 % c;
}
""",
    "generics-and-control": b"""use core.comptime as ct;
repr(transparent) derive(Eq, Ord) struct Id(private u32);
resource struct Box<'a, T: Copy + Eq, comptime N: usize> { value: &'a mut [T; N] }
enum Choice<T> { None, One(T), Both { left: T, right: T } }
interface Make { type Item; const COUNT: usize; fn make() -> Self; }
impl Make for Id { type Item = usize; const COUNT: usize = 1; fn make() -> Self { return Id(0); } }
fn choose<'a, 'b>(pair: (u32, u32), x: &'a u32) -> &'b u32 where 'a: 'b {
    defer { var a = (1, 2); }
    'search: for i in 0..=2 { if i == 2 { break 'search; } }
    while true { continue; }
    dispatch match pair.0 { -1 => return x, _ => { return x; } }
    const nested = f::<G<H<u32>>, comptime 2>([1; 2]);
    const ref_value = dyn own Any(move nested);
    const callable = closure[&x, move ref_value] worker;
    const computed = comptime if true { A { value: match x { Choice.One(v) if v > 0 => v, Choice.Both { left: a, right } => right, _ => 0 } } } else { A { value: 0 } };
    return x;
}
""",
    "foreign": b"""c import io from "io.h" { macro MAX as cap; value Handle; }
cpp import cx from "types.hpp" {
    std::vector<int> as Vec {
        new();
        operator()(int, std::vector<int> const&) const as apply;
        call<int>(int) as call_i32;
    }
    catch std::exception as Failure;
    capture what;
}
extern C fn read() -> i32;
extern C fn borrow<'a>(value: &'a i32) -> &'a i32;
export C fn main() -> i32 { return read(); }
""",
    "unicode-crlf": (
        b'\xef\xbb\xbf// \xce\xbb\r\nfn ok(a: i32) -> i32\r\n'
        b'  requires (a >= 0) ensures (result >= 0) { return a; }\r\n'
        b'law ok_law(a: i32) requires (a >= 0) ensures (ok(a) == a);\r\n'
        b'test "\xce\xbb" { const v = "\xf0\x9f\x99\x82"; }\r\n'
    ),
}

INVALID = {
    "missing-semicolon": b"fn broken() -> i32 { return 1 }\nfn next() -> i32 { return 2; }",
    "tail-anchors": b"""fn binary() -> void { const n = if true { if false { a + b } 0 } else { 1 }; }
fn call() -> void { const n = if true { if false { foo(x) } 0 } else { 1 }; }
fn group() -> void { const n = if true { if false { (abc) } 0 } else { 1 }; }
fn good() -> void {}
""",
    "wrong-delimiters": b"""fn call() -> void { f(1]; }
enum Choice { A) }
fn array() -> void { var x = [1, 2); }
fn arms() -> void { match a { A => 1) } }
fn good() -> void {}
""",
    "c-value-keyword": b'c import x from "a.h" { value if; }\nfn good() -> void {}',
    "cpp-member-diagnostics": b"""cpp import first from "a.h" { A { operator if() as cond; } }
cpp import second from "a.h" { A { operator as() as cast; } }
cpp import third from "a.h" { A { operator+(); } }
cpp import fourth from "a.h" { A { operator()(); } }
cpp import fifth from "a.h" { f(A<B>>); }
cpp import sixth from "a.h" { f(A<(B>>)); }
fn good() -> void {}
""",
    "operator-chain": b"const bad: bool = a < b > c;\nconst good: bool = a < b;",
    "missing-operand": b"const bad: i32 = ;\nstruct Good { ok: i32 }",
    "missing-block": b"fn bad() -> i32\nfn good() -> i32 { return 1; }",
    "missing-angle": b"const bad: X<Y = 0;\nconst good: i32 = 1;",
    "duplicate-contract": b"fn bad() -> i32 requires (true) requires (false) { return 1; }\ntest \"ok\" {}",
    "duplicate-generic": b"struct Bad<T, const T: i32> {}\nstruct Good<T> { item: T }",
    "duplicate-lifetime": b"fn bad<'a, 'a>() -> void {}\nfn good<'a>() -> void {}",
    "duplicate-law": b"law duplicate() ensures (true);\nlaw duplicate() ensures (false);\nlaw good() ensures (true);",
    "invalid-pattern": b"fn bad() -> void { match a { V(x: y) => 1 } }\nfn next() -> void {}",
    "bad-label": b'test "\\q" {}\ntest "next" {}',
    "invalid-label-utf8": b'test "\\xff" {}\ntest "next" {}',
    "invalid-cpp-imports": b"""cpp import first from "x.h" { A::::B; }
cpp import second from "x.h" { A::; }
cpp import third from "x.h" { A<B>>; }
cpp import fourth from "x.h" { A<1+2>; }
cpp import fifth from "x.h" { f(, int); }
cpp import sixth from "x.h" { A-B; }
fn good() -> void {}
""",
    "missing-law-clause": b"law bad(x: i32) requires (true);\nlaw good() ensures (true);",
    "lexical-stop": b'const prefix: Text = "\xce\xbb";\r\n@\nfn after() -> void {}',
    "unexpected-scalar": b'const prefix: i32 = 1;\n\xf0\x9f\x99\x82',
    "unterminated-comment": b"fn good() -> void {}\n/* unfinished",
    "truncated-block": b"fn bad() -> void { return;",
    "error-limit": b"const bad: i32 = ;\n" * 25 + b"fn after() -> void {}",
    "error-limit-with-lexical-stop": b"const bad: i32 = ;\n" * 20 + b"fn after() -> void {}\n@",
    "cpp-literal-name-prefixes": b"""cpp import s from "x.h" { macro value b"abc"; }
cpp import c from "x.h" { macro value b'a'; }
cpp import raw_s from "x.h" { b"abc"; }
cpp import raw_c from "x.h" { b'a'; }
cpp import keyword from "x.h" { as; }
fn good() -> void {}
""",
    **{
        f"cpp-operator-eof-{ending}": b'cpp import h from "a" { A { operator' + trivia
        for ending, trivia in {
            "empty": b"",
            "space": b" ",
            "block-comment": b" /* foo */",
            "crlf": b"\r\n",
            "line-comment": b" // xx\r\n",
            "lexical-error": b"\t@",
        }.items()
    },
}


def source_files():
    for directory in ("compiler/src", "examples/verified-parity", "tests/fixtures/compiler-prerequisites/src"):
        yield from sorted((ROOT / directory).rglob("*.zeo"))
    yield ROOT / "tests/fixtures/malformed.zeo"


def build_oracle(run, cargo_target):
    archive = run.output / "seed.tar"
    result = run.command("archive-seed", "git", "-C", ROOT, "archive", "-o", archive, SEED)
    require(result.returncode == 0, f"could not archive the pinned seed; see {run.logs}")
    seed = run.output / "seed"
    with tarfile.open(archive) as source:
        source.extractall(seed, filter="data")

    # Add observations in the archive only. The declaration hook records
    # ranges immediately after the seed accepts a declaration. The diagnostic
    # hook exposes raw offsets before the Rust CLI infers display widths.
    module = seed / "src/frontend/syntax/mod.rs"
    source = module.read_text(encoding="utf-8")
    hook = "        if let Err(error) = result {"
    require(source.count(hook) == 1, "the pinned declaration hook moved")
    source = source.replace(hook, """
        if result.is_ok() {
            ORACLE_DECLARATIONS.with(|out| out.borrow_mut().push((
                parser.tokens[start].offset,
                parser.tokens[parser.index - 1].end,
            )));
        }
""" + hook)
    module.write_text(source + """
std::thread_local! {
    pub(crate) static ORACLE_DECLARATIONS: std::cell::RefCell<Vec<(usize, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
""", encoding="utf-8")
    with (seed / "src/diagnostics.rs").open("a", encoding="utf-8") as diagnostics:
        diagnostics.write("""
impl Diagnostic {
    pub(crate) fn oracle_span(&self) -> (usize, usize) {
        (self.offset, self.details.end.unwrap_or(self.offset))
    }
}
""")
    (seed / "src/bin/parser-oracle.rs").write_bytes((ROOT / "benchmarks/parser_oracle.rs").read_bytes())
    executable = cargo_target / "release" / ("parser-oracle.exe" if os.name == "nt" else "parser-oracle")
    result = run.command(
        "build-parser-oracle", "cargo", "+1.91.1", "build", "--locked", "--release",
        "--manifest-path", seed / "Cargo.toml", "--target-dir", cargo_target,
        "--bin", "parser-oracle", timeout=600,
    )
    require(result.returncode == 0, f"could not compile the Rust parser oracle; see {run.logs}")
    return executable


class UnexpectedMemberSyntax(ValueError):
    """The gap before a selector contains more than trivia and one dot."""


def validate_member(source, start, end, children):
    # Rust folds a qualified name into one token. Check the individual Zeo
    # boundaries before that normalization can hide a skipped selector.
    receiver, selector = children
    require(receiver[1] == start and selector[2] == end and selector[0] == "Name",
            f"invalid member extent at {start}")
    gap = source[receiver[2]:selector[1]]
    offset = 0
    dot = False
    while offset < len(gap):
        if gap[offset] in b" \t\r\n\f":
            offset += 1
        elif gap.startswith(b"//", offset):
            newline = gap.find(b"\n", offset)
            require(newline >= 0, f"selector inside line comment at {start}")
            offset = newline + 1
        elif gap.startswith(b"/*", offset):
            close = gap.find(b"*/", offset)
            require(close >= 0, f"selector inside block comment at {start}")
            offset = close + 2
        elif gap[offset] == ord(".") and not dot:
            dot = True
            offset += 1
        else:
            raise UnexpectedMemberSyntax(f"unexpected syntax before selector at {selector[1]}")
    require(dot, f"missing member separator at {start}")


def tree_from_stream(output, source):
    pending = []
    counts = Counter()
    for index, line in enumerate(output.decode("utf-8").splitlines()):
        kind, start, end, first = line.split("\t")
        start, end, first = int(start), int(end), int(first)
        require(0 <= start <= end <= len(source) and 0 <= first <= index, f"bad node range: {line}")
        source[start:end].decode("utf-8")
        children = []
        while pending and pending[-1][0] >= first:
            child_first, child = pending.pop()
            require(start <= child[1] <= child[2] <= end, f"child escapes {kind}: {child[:3]}")
            children.append(child)
        if children:
            require(child_first == first, f"subtree splits a child: {line}")
        else:
            require(first == index, f"node references another subtree: {line}")
        children.reverse()
        require(all(a[2] <= b[1] for a, b in zip(children, children[1:])), f"overlapping children: {line}")
        if kind == "Member":
            validate_member(source, start, end, children)
        pending.append((first, (kind, start, end, children)))
        counts[kind] += 1
    require(len(pending) == 1 and pending[0][1][:3] == ("File", 0, len(source)), "missing file root")
    return pending[0][1], counts


def candidate_errors(stderr, source):
    errors = []
    for line in stderr.splitlines():
        for error in json.loads(line)["diagnostics"]:
            require((error["severity"], error["code"]) == ("error", "E0001"), "unexpected diagnostic metadata")
            label = error["primary"]
            start, end = label["byte_start"], label["byte_end"]
            for offset, line, column in (
                (start, label["line"], label["column"]),
                (end, label["end_line"], label["end_column"]),
            ):
                prefix = source[:offset].decode("utf-8")
                require((line, column) == (prefix.count("\n") + 1, len(prefix.rsplit("\n", 1)[-1]) + 1),
                        f"incorrect diagnostic coordinates at {offset}")
            errors.append([start, end, error["message"]])
    return errors


def nodes(tree):
    yield tree
    for child in tree[3]:
        yield from nodes(child)


def objects(value):
    if isinstance(value, dict):
        yield value
        for child in value.values():
            yield from objects(child)
    elif isinstance(value, list):
        for child in value:
            yield from objects(child)


def rust_span(token):
    return token["offset"], token["end"]


def rust_argument(argument):
    tag, item = next(iter(argument.items()))
    if tag == "Type":
        return tag, rust_type(item)
    if tag == "Value":
        return tag, rust_expression(item)
    raise ValueError(f"unexpected seed generic argument {tag}")


def rust_type(node):
    span = rust_span(node["token"])
    kind = node["kind"]
    if kind == "Name":
        return "TypeName", span, ()
    tag, children = next(iter(kind.items()))
    if tag == "Applied" or tag == "Tuple":
        return "Type" + tag, span, tuple(rust_type(child) for child in children)
    if tag == "Reference":
        lifetime = children["lifetime"]
        return "TypeReference", (span[0],), (
            rust_span(lifetime) if lifetime else None, rust_type(children["inner"])
        )
    if tag == "Array":
        return "TypeArray", span, (rust_type(children[0]), rust_span(children[1]))
    raise ValueError(f"unexpected seed argument type {tag}")


def zeo_type(node):
    kind, start, end, children = node
    if kind == "TypeName":
        return kind, (start, end), ()
    if kind == "TypeApplied":
        name, arguments = children
        return kind, name[1:3], tuple(zeo_type(argument[3][0]) for argument in arguments[3])
    if kind == "TypeTuple":
        return kind, (start, end), tuple(zeo_type(child) for child in children)
    if kind == "TypeReference":
        lifetime = children[0][1:3] if len(children) == 2 else None
        return kind, (start,), (lifetime, zeo_type(children[-1]))
    if kind == "TypeArray":
        return kind, (start, end), (zeo_type(children[0]), children[1][1:3])
    raise ValueError(f"unexpected Zeo argument type {kind}")


def rust_expression(expr):
    token = expr["token"]
    kind = expr["kind"]
    span = rust_span(token)
    if isinstance(kind, str):
        return kind, span, ()
    tag, value = next(iter(kind.items()))
    if tag in ("Assign", "CompoundAssign", "Binary"):
        kind = "Binary" if tag == "Binary" else "Assignment"
        return kind, span, tuple(rust_expression(child) for child in value)
    if tag == "Field":
        base, member = value
        head = rust_expression(base)
        start, end = rust_span(member)
        # Rust gives selectors from the same numeric token a shared anchor.
        # Use the end of the previous selector to locate the next component.
        if isinstance(base["kind"], dict) and "Field" in base["kind"] and base["token"]["offset"] == start:
            start = head[1][1] + 1
        return tag, (start, min(end, start + len(member["text"]))), (head,)
    if tag == "Call":
        callee, args = value
        role = callee["token"]["text"]
        children = tuple(rust_expression(arg) for arg in args)
        if role.startswith("$closure."):
            return "Closure", (span[0],), (rust_span(callee["token"]), children)
        if role.startswith(("$view.", "$owner_view.")):
            return "View", (span[0],), (rust_span(callee["token"]), children)
        return tag, (span[1],), (rust_expression(callee), *children)
    if tag == "Index":
        return tag, (span[1],), tuple(rust_expression(child) for child in value)
    if tag == "Specialize":
        callee, args = value
        return tag, (), (rust_expression(callee), *map(rust_argument, args))
    if tag in ("Tuple", "Array"):
        return tag, (span[1],), tuple(rust_expression(child) for child in value)
    if tag == "Repeat":
        return tag, (span[1],), (rust_expression(value[0]), rust_span(value[1]))
    if tag == "Record":
        ty, fields = value
        return tag, (span[1],), (rust_type(ty), *(
            (rust_span(field), rust_expression(initializer)) for field, initializer in fields
        ))
    if tag == "If":
        return tag, (span[1],), rust_if(value)
    if tag == "Match":
        return tag, (span[1],), rust_match(value)
    if tag == "Borrow":
        return tag, (span[0],), (rust_expression(value["inner"]),)
    if tag in ("Not", "Unary", "Deref", "Try", "Await", "Move"):
        tag = {"Not": "Unary", "Deref": "Dereference"}.get(tag, tag)
        return tag, (span[0],), (rust_expression(value),)
    raise ValueError(f"unexpected seed expression {tag}")


def zeo_expression(tree):
    kind, start, end, children = tree
    if kind == "Group":
        inner, span, values = zeo_expression(children[0])
        if inner == "Tuple":
            span = (end,)
        elif inner == "Void":
            span = (span[0], end)
        return inner, span, values
    if kind in ("Binary", "Assignment"):
        left, operator, right = children
        return kind, operator[1:3], (zeo_expression(left), zeo_expression(right))
    if kind == "Member":
        receiver, selector = children
        head = zeo_expression(receiver)
        if head[0] == "Name":
            return "Name", (head[1][0], selector[2]), ()
        return "Field", selector[1:3], (head,)
    if kind == "Closure" or kind == "View":
        head = children[-1] if kind == "Closure" else children[0]
        args = children[:-1] if kind == "Closure" else children[1:]
        return kind, (start,), (head[1:3], tuple(zeo_expression(arg) for arg in args))
    if kind in ("Call", "Index", "Tuple", "Array"):
        return kind, (end,), tuple(zeo_expression(child) for child in children)
    if kind == "Specialize":
        callee, args = children
        return kind, (), (zeo_expression(callee), *(
            zeo_argument(arg) for arg in args[3]
        ))
    if kind == "Repeat":
        return kind, (end,), (zeo_expression(children[0]), children[1][1:3])
    if kind == "Record":
        return kind, (end,), (zeo_record_type(children[0]), *(
            (field[3][0][1:3], zeo_expression(field[3][-1])) for field in children[1:]
        ))
    if kind == "If":
        return kind, (end,), zeo_if(children, value_block=True)
    if kind == "Match":
        return kind, (end,), zeo_match(children)
    if kind in ("Borrow", "Unary", "Dereference", "Try", "Await", "Move"):
        return kind, (start,), (zeo_expression(children[0]),)
    if kind in ("Name", "Literal", "Void"):
        return kind, (start, end), ()
    raise ValueError(f"unexpected Zeo expression {kind}")


def zeo_argument(node):
    tag, _, _, (item,) = node
    if tag == "TypeArgument":
        return "Type", zeo_type(item)
    if tag == "ValueArgument":
        return "Value", zeo_expression(item)
    raise ValueError(f"unexpected Zeo generic argument {tag}")


def zeo_record_type(node):
    kind, span, children = zeo_expression(node)
    if kind == "Name":
        return "TypeName", span, ()
    if kind != "Specialize" or children[0][0] != "Name":
        raise ValueError(f"unexpected Zeo record head {kind}")
    callee, *args = children
    types = []
    for tag, argument in args:
        if tag == "Value":
            # The seed converts plain comptime names and literals to type names.
            value_kind, extent, _ = argument
            if value_kind not in ("Name", "Literal"):
                raise ValueError(f"unexpected record value argument {value_kind}")
            argument = ("TypeName", extent, ())
        types.append(argument)
    return "TypeApplied", callee[1], tuple(types)


def rust_body(statements, tail=None):
    return tuple(map(rust_statement, statements)), rust_expression(tail) if tail is not None else None


def zeo_body(children, value_block=False):
    tail = None
    if children and children[-1][0] == "Tail":
        tail = zeo_expression(children[-1][3][0])
        children = children[:-1]
    return tuple(zeo_statement(child, value_block) for child in children), tail


def rust_if(branch):
    def body(block):
        if isinstance(block, list):
            return rust_body(block)
        return rust_body(block["statements"], block["tail"])

    return rust_expression(branch["condition"]), body(branch["yes"]), body(branch["no"])


def zeo_if(children, value_block):
    condition, yes, *else_branch = children
    no = (), None
    if else_branch:
        (branch,) = else_branch
        if branch[0] == "Block":
            no = zeo_body(branch[3], value_block)
        elif value_block:
            # The seed represents an expression else-if as a block with a tail.
            no = (), zeo_expression(branch)
        else:
            no = (zeo_statement(branch),), None
    return zeo_expression(condition), zeo_body(yes[3], value_block), no


def rust_match(match):
    return rust_expression(match["value"]), tuple(
        (rust_pattern(arm), rust_expression(arm["guard"]) if arm["guard"] is not None else None,
         rust_body(arm["body"], arm["tail"]))
        for arm in match["arms"]
    )


def zeo_match(children):
    value, *arms = children
    result = []
    for arm in arms:
        pattern, *guard, body = arm[3]
        statements = body[3] if body[0] == "Block" else [body]
        result.append((zeo_pattern(pattern), zeo_expression(guard[0]) if guard else None,
                       zeo_body(statements, value_block=True)))
    return zeo_expression(value), tuple(result)


def expression_statement(expr):
    kind, _, children = expr
    if kind in ("If", "Match"):
        # These control forms can be expressions used as statements or
        # dedicated statements, depending on the enclosing block grammar.
        return kind, children
    return "ExpressionStatement", expr


def rust_statement(statement):
    tag, value = next(iter(statement.items()))
    if tag == "Expression":
        return expression_statement(rust_expression(value))
    if tag == "If":
        return tag, rust_if(value)
    if tag == "Match":
        return ("Dispatch" if value["dispatch"] else tag), rust_match(value)
    if tag == "Local":
        ty, expr = value["ty"], value["value"]
        return tag, rust_span(value["name"]), rust_type(ty) if ty is not None else None, (
            rust_expression(expr) if expr is not None else None
        )
    if tag in ("Return", "TailReturn"):
        token, expr = value
        return tag, token["offset"], rust_expression(expr) if expr is not None else None
    if tag in ("Break", "Continue"):
        token, label = value
        return tag, token["offset"], rust_span(label) if label is not None else None
    if tag in ("Unsafe", "Block"):
        return tag, rust_body(value)
    if tag == "Defer":
        return tag, rust_body(value["body"])
    if tag == "While":
        label, condition, block = value
        return tag, rust_span(label) if label is not None else None, rust_expression(condition), rust_body(block)
    if tag == "For":
        label = value["label"]
        return tag, rust_span(label) if label is not None else None, rust_span(value["var"]), (
            rust_expression(value["start"]), rust_expression(value["end"]), rust_body(value["body"])
        )
    raise ValueError(f"unexpected seed statement {tag}")


def zeo_statement(node, value_block=False):
    tag, start, _, children = node
    if tag == "ExpressionStatement":
        return expression_statement(zeo_expression(children[0]))
    if tag == "If":
        return tag, zeo_if(children, value_block)
    if tag in ("Match", "Dispatch"):
        return tag, zeo_match(children)
    if tag == "Local":
        name, *initialization = children
        ty = None
        if initialization and initialization[0][0] in TYPE_NODES:
            ty = zeo_type(initialization.pop(0))
        return tag, name[1:3], ty, zeo_expression(initialization[0]) if initialization else None
    if tag in ("Return", "TailReturn"):
        return tag, start, zeo_expression(children[0]) if children else None
    if tag in ("Break", "Continue"):
        return tag, start, children[0][1:3] if children else None
    if tag == "Unsafe":
        return tag, zeo_body(children[0][3])
    if tag == "Block":
        return tag, zeo_body(children)
    if tag == "Defer":
        (body,) = children
        block = zeo_body(body[3]) if body[0] == "Block" else (
            (expression_statement(zeo_expression(body)),), None
        )
        return tag, block
    if tag == "While":
        *labels, condition, body = children
        return tag, labels[0][1:3] if labels else None, zeo_expression(condition), zeo_body(body[3])
    if tag == "For":
        *labels, name, lower, upper, body = children
        return tag, labels[0][1:3] if labels else None, name[1:3], (
            zeo_expression(lower), zeo_expression(upper), zeo_body(body[3])
        )
    raise ValueError(f"unexpected Zeo statement {tag}")


CONTROL = {"If", "For", "While", "Match", "Dispatch", "Defer", "Unsafe", "Break", "Continue", "TailReturn"}
GENERICS = {"TypeParameter", "ValueParameter", "LifetimeParameter"}
TYPES = {"TypeApplied", "TypeReference", "TypeArray", "TypeTuple"}
TYPE_NODES = TYPES | {"TypeName"}
PATTERNS = {"Pattern", "IntegerPattern", "TuplePattern", "RecordPattern"}
INITIALIZERS = {
    "constants": "value",
    "schemas": "expression",
    "generated_records": "expression",
}


def rust_type_tag(item):
    if set(item) != {"token", "kind"} or not isinstance(item["kind"], dict):
        return None
    tag, value = next(iter(item["kind"].items()))
    if tag in ("Applied", "Reference"):
        return "Type" + tag
    if tag == "Tuple" and item["token"]["text"] == "(":
        return "TypeTuple"
    if tag == "Array" and len(value) == 2 and "text" in value[1]:
        return "TypeArray"
    return None


def rust_pattern(item):
    name = item["name"]["offset"]
    bindings = item["bindings"]
    if item["integer"] is not None:
        return "IntegerPattern", name, ()
    if bindings == "Unit":
        return "Pattern", name, ()
    if "Tuple" in bindings:
        return "TuplePattern", name, tuple((binding["offset"],) for binding in bindings["Tuple"])
    return "RecordPattern", name, tuple(
        (field["offset"], binding["offset"]) for field, binding in bindings["Record"]
    )


def zeo_pattern(node):
    kind, start, _, children = node
    if kind in ("IntegerPattern", "Pattern"):
        bindings = ()
    elif kind == "TuplePattern":
        bindings = tuple((binding[1],) for binding in children[1:])
    else:
        bindings = tuple(
            (field[3][0][1], field[3][-1][1]) for field in children[1:]
        )
    return kind, start, bindings


def project_rust(unit):
    counts = Counter()
    anchors = Counter()
    expressions = Counter()
    controls = Counter()
    patterns = Counter()
    type_ranges = Counter()
    test_functions = {id(test["function"]) for test in unit["tests"]}
    synthetic_types = {
        id(node) for test in unit["tests"] for node in objects(test["function"]["result"])
    }
    record_heads = {
        id(item["kind"]["Record"][0])
        for item in objects(unit)
        if isinstance(item.get("kind"), dict) and "Record" in item["kind"]
    }
    for group, kind in DECLARATIONS.items():
        for declaration in unit[group]:
            if group == "functions" and declaration["name"]["text"].startswith("$static_"):
                continue
            counts[kind] += 1
            if group == "implementations":
                continue
            if group == "imports":
                name = declaration["path"]
            elif group in ("c_imports", "cpp_imports"):
                name = declaration["alias"]
            elif group == "tests":
                name = declaration["function"]["name"]
            else:
                name = declaration["name"]
            anchors[kind, name["offset"], name["end"]] += 1
            if group in INITIALIZERS:
                expressions[kind, rust_span(name), rust_expression(declaration[INITIALIZERS[group]])] += 1
    for item in objects(unit):
        if {"name", "signature_only", "parameters", "body", "generator"} <= item.keys():
            name = item["name"]
            if name["text"].startswith("$static_"):
                # A static's initializer is a synthetic return in the seed.
                expressions["Static", rust_span(name), rust_expression(item["body"][0]["Return"][1])] += 1
            elif item["generator"] is not None:
                expressions["Generator", rust_span(name), rust_expression(item["generator"])] += 1
            elif not item["signature_only"]:
                is_test = id(item) in test_functions
                # The test wrapper adds a terminal Result.Ok return.
                body = item["body"][:-1] if is_test else item["body"]
                expressions["Test" if is_test else "Function", rust_span(name), rust_body(body)] += 1
        if set(item) == {"name", "ty", "value"} and item["value"] is not None:
            expressions["AssociatedConstant", rust_span(item["name"]), rust_expression(item["value"])] += 1
        if "predicate" in item and "keyword" in item:
            token = item["keyword"]
            anchors[token["text"].title(), token["offset"], token["end"]] += 1
            expressions[token["text"], token["offset"], rust_expression(item["predicate"])] += 1
        if "generics" in item and "lifetimes" in item:
            for token in item["lifetimes"]:
                anchors["LifetimeParameter", token["offset"], token["end"]] += 1
            for generic in item["generics"]:
                tag, (token, _) = next(iter(generic.items()))
                anchors[tag + "Parameter", token["offset"], token["end"]] += 1
        if "bindings" in item and "guard" in item:
            patterns[rust_pattern(item)] += 1
        if len(item) == 1:
            tag, value = next(iter(item.items()))
            if tag in CONTROL:
                if tag == "Match" and value.get("dispatch", False):
                    tag = "Dispatch"
                controls[tag] += 1
        tag = rust_type_tag(item)
        if tag and id(item) not in record_heads and id(item) not in synthetic_types:
            type_ranges[tag, item["token"]["offset"]] += 1
    return counts, anchors, expressions, controls, patterns, type_ranges


def project_zeo(tree):
    counts = Counter()
    anchors = Counter()
    expressions = Counter()
    controls = Counter()
    patterns = Counter()
    type_ranges = Counter()
    for kind, _, _, children in tree[3]:
        if kind == "Error":
            continue
        counts[kind] += 1
        if kind == "Implementation":
            continue
        tag = "Literal" if kind == "Test" else "Name"
        first = next(node for node in children if node[0] == tag)
        anchors[kind, first[1], first[2]] += 1
    for node in nodes(tree):
        kind, start, _, children = node
        if kind in ("Requires", "Ensures"):
            anchors[kind, start, start + len(kind)] += 1
            expressions[kind.lower(), start, zeo_expression(children[0])] += 1
        if kind in ("Function", "Test"):
            name = children[0]
            last = children[-1]
            if last[0] == "Block":
                expressions[kind, name[1:3], zeo_body(last[3])] += 1
            elif last[0] not in TYPE_NODES | {"Where", "Requires", "Ensures"}:
                expressions["Generator", name[1:3], zeo_expression(last)] += 1
        if kind in ("Constant", "Static", "Schema", "GeneratedRecord", "AssociatedConstant"):
            if children[-1][0] not in TYPE_NODES:
                expressions[kind, children[0][1:3], zeo_expression(children[-1])] += 1
        if kind in CONTROL:
            controls[kind] += 1
        if kind in GENERICS:
            name = children[0]
            anchors[kind, name[1], name[2]] += 1
        if kind in PATTERNS:
            patterns[zeo_pattern(node)] += 1
        if kind in TYPES:
            type_ranges[kind, start] += 1
    return counts, anchors, expressions, controls, patterns, type_ranges


def replace_node(tree, target, replacement):
    if tree is target:
        return replacement
    return (*tree[:3], [replace_node(child, target, replacement) for child in tree[3]])


def tree_stream(tree):
    rows = []

    def write(node):
        kind, start, end, children = node
        first = len(rows)
        for child in children:
            write(child)
        rows.append(f"{kind}\t{start}\t{end}\t{first}\n")

    write(tree)
    return "".join(rows).encode("utf-8")


def verify_projection_negatives(run, name, data, tree, reference):
    mutations = []
    rejected = []
    if name.endswith("-flag_law") and b"bit(true)" in data:
        start = data.index(b"bit(true)")
        call = next(node for node in nodes(tree) if node[:3] == ("Call", start, start + len(b"bit(true)")))
        # Keep the interval and the surrounding binary expression intact.
        mutant = replace_node(tree, call, ("Literal", *call[1:3], []))
        parsed, _ = tree_from_stream(tree_stream(mutant), data)
        require([node[:3] for node in parsed[3]] == [node[:3] for node in tree[3]],
                "the mutation must preserve declaration ranges")
        mutations.append(("missing-foundation-call", parsed))
    if name == "valid-ordered-expressions":
        call = next(node for node in nodes(tree) if node[0] == "Call" and node[1] == data.index(b"collect("))
        callee, first, second = call[3]
        mutations.append(("reordered-call-arguments", replace_node(tree, call, (*call[:3], [callee, second, first]))))
        binary = next(node for node in nodes(tree) if node[0] == "Binary" and node[1] == data.index(b"left - right"))
        left, operator, right = binary[3]
        mutations.append(("reordered-binary-operands", replace_node(tree, binary, (*binary[:3], [right, operator, left]))))
        span = data.index(b"make().0.1")
        selector = next(node for node in nodes(tree) if node[:3] == ("Member", span, span + len(b"make().0.1")))
        dropped = replace_node(tree, selector, ("Group", *selector[1:3], [selector[3][0]]))
        mutations.append(("missing-tuple-selector", tree_from_stream(tree_stream(dropped), data)[0]))
        start = data.index(b"((Callback))<i32>")
        specialize = next(node for node in nodes(tree) if node[0] == "Specialize" and node[1] == start)
        dropped = replace_node(tree, specialize, specialize[3][0])
        mutations.append(("missing-standalone-specialization", tree_from_stream(tree_stream(dropped), data)[0]))
        start = data.index(b"<i32>")
        args = next(node for node in nodes(tree) if node[0] == "GenericArguments" and node[1] == start)
        dropped = replace_node(tree, args, (*args[:3], []))
        mutations.append(("missing-type-argument", tree_from_stream(tree_stream(dropped), data)[0]))
        start = data.index(b"item.0.1")
        selector = next(node for node in nodes(tree) if node[:3] == ("Member", start, start + len(b"item.0.1")))
        dropped = replace_node(tree, selector, selector[3][0])
        mutations.append(("missing-qualified-initializer-selector", tree_from_stream(tree_stream(dropped), data)[0]))
        member = selector[3][-1]
        shortened = replace_node(tree, member, (member[0], member[1], member[1] + 1, member[3]))
        mutations.append(("shortened-qualified-selector", shortened))
        suffix = replace_node(tree, member, (member[0], member[2] - 1, member[2], member[3]))
        start = data.index(b"location /*")
        outer = next(node for node in nodes(tree) if node[:3] == ("Member", start, data.index(b"path();") + 4))
        middle = outer[3][0]
        missing = replace_node(tree, middle, middle[3][0])
        for label, changed in (("missing-middle-selector", missing), ("missing-selector-prefix", suffix)):
            stream = tree_stream(changed)
            (run.logs / f"{label}.tsv").write_bytes(stream)
            try:
                tree_from_stream(stream, data)
            except UnexpectedMemberSyntax:
                rejected.append(label)
            else:
                raise SystemExit(f"{name}: stream accepted {label}")
    if name == "valid-result-roles":
        for label, kind, spelling in (
            ("missing-applied-record-head", "Specialize", b"S::<X, comptime marker, comptime -2, comptime true>"),
            ("missing-record-type-arguments", "GenericArguments", b"<X, comptime marker, comptime -2, comptime true>"),
            ("missing-return-selector", "Member", b"item.0.1"),
            ("missing-return-specialization", "Specialize", b"g::<T>"),
            ("missing-then-result-specialization", "Specialize", b"g::<Then>"),
            ("missing-else-result-specialization", "Specialize", b"g::<Else>"),
            ("missing-match-result-specialization", "Specialize", b"g::<Arm>"),
        ):
            start = data.index(spelling)
            target = next(node for node in nodes(tree) if node[:3] == (kind, start, start + len(spelling)))
            replacement = (*target[:3], []) if kind == "GenericArguments" else target[3][0]
            mutated = replace_node(tree, target, replacement)
            mutations.append((label, tree_from_stream(tree_stream(mutated), data)[0]))
    for label, mutant in mutations:
        # Compare directly so source-order validation cannot mask a weak projection.
        (run.logs / f"{label}.tsv").write_bytes(tree_stream(mutant))
        require(project_zeo(mutant)[2] != reference[2], f"{name}: projection accepted {label}")
    return rejected + [label for label, _ in mutations]


def compare(run, oracle, name, data, expected=None):
    path = run.fixture(name, data)
    rust = run.command(f"{name}-rust", oracle, path)
    zeo = run.command(f"{name}-zeo", run.driver, "parse", path, "--diagnostic-format=json", env=run.driver_env)
    require(rust.returncode == 0, f"{name}: Rust oracle failed; see {run.logs}")
    reference = json.loads(rust.stdout)
    status = int(bool(reference["errors"]))
    if expected is not None:
        require(status == expected, f"{name}: unexpected reference status; see {run.logs}")
    require(zeo.returncode == status, f"{name}: expected Zeo exit {status}; see {run.logs}")
    errors = candidate_errors(zeo.stderr, data)
    require(errors == reference["errors"], f"{name}: diagnostic difference\nZeo: {errors}\nRust: {reference['errors']}")
    tree, counts = tree_from_stream(zeo.stdout, data)
    ranges = [[node[1], node[2]] for node in tree[3] if node[0] != "Error"]
    require(ranges == reference["declarations"], f"{name}: accepted declaration ranges differ; see {run.logs}")
    left = project_zeo(tree)
    right = project_rust(reference["unit"])
    projections = ("declarations", "anchors", "ordered expressions", "control forms", "patterns", "type ranges")
    for key, a, b in zip(projections, left, right, strict=True):
        require(a == b, f"{name}: {key} differ\nZeo only: {a - b}\nRust only: {b - a}")
    negatives = verify_projection_negatives(run, name, data, tree, right)
    return counts, len(errors), negatives


def verify_nesting_bound(run, oracle):
    source = b"const deep: i32 = " + b"(" * 64 + b"1" + b")" * 64 + b";\nfn recovered() -> void {}"
    path = run.fixture("nesting-bound", source)
    reference = run.command("nesting-bound-rust", oracle, path)
    require(reference.returncode == 0, f"could not parse the nesting witness with the seed; see {run.logs}")
    rust = json.loads(reference.stdout)
    require(not rust["errors"] and len(rust["declarations"]) == 2, "the seed must accept the nesting witness")
    result = run.command(
        "nesting-bound-zeo", run.driver, "parse", path, "--diagnostic-format=json", env=run.driver_env,
    )
    require(result.returncode == 1, f"expected a bounded parse failure; see {run.logs}")
    errors = candidate_errors(result.stderr, source)
    require(len(errors) == 1 and errors[0][2] == "syntax nesting limit exceeded", f"unexpected nesting error: {errors}")
    tree, _ = tree_from_stream(result.stdout, source)
    function = source.index(b"fn recovered")
    require([node[:3] for node in tree[3] if node[0] != "Error"] == [
        ("Function", function, len(source))
    ], "the parser did not resume after the nesting limit")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cargo-target", type=Path, default=ROOT / "target/parser-oracle-cargo")
    args = parser.parse_args()
    args.out.mkdir(parents=True)
    run = Run(args.out.resolve(), args.driver.resolve())
    oracle = build_oracle(run, args.cargo_target.resolve())
    counts = Counter()
    diagnostics = 0
    files = 0
    negatives = []
    cases = [(f"valid-{key}", data, 0) for key, data in VALID.items()]
    cases += [(f"invalid-{key}", data, 1) for key, data in INVALID.items()]
    cases += [
        (f"corpus-{number:03}-{path.stem}", path.read_bytes(), int(path.name == "malformed.zeo"))
        for number, path in enumerate(source_files())
    ]
    for name, data, status in cases:
        observed, errors, rejected = compare(run, oracle, name, data, status)
        counts.update(observed)
        diagnostics += errors
        files += 1
        negatives.extend(rejected)
    require(len(negatives) == 17, "the differential must exercise all seventeen syntax mutations")
    verify_nesting_bound(run, oracle)
    report = dict(seed=SEED, files=files, diagnostics=diagnostics,
                  rejected_mutations=negatives, nesting_bound=True, nodes=dict(counts))
    (run.output / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"{files} files, {sum(counts.values())} nodes, {diagnostics} diagnostics matched")


if __name__ == "__main__":
    main()
