#!/usr/bin/env python3
"""Compare package-check diagnostics against the pinned Rust seed."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import shutil

from resolver_differential import Run, SEED, compare_calls, compare_graph, manifest, require, write


MAIN = """use lib.app as dep;
fn take(value: bool) -> i32 { if value { return 1; } return 0; }
fn main() -> i32 { return dep.take(42); }
"""
LIBRARY = "pub fn take(value: i32) -> i32 { return value; }\n"
IDENTITY = "pub fn identity<T: Copy>(value: T) -> T { return value; }\n"
GENERIC_LIBRARY = LIBRARY + IDENTITY


def diagnostics(run, label, cwd, status, *options):
    results = []
    root = str(cwd).replace("\\", "/").casefold() + "/"
    for lane, binary in (("seed", run.seed), ("candidate", run.driver)):
        name = f"{label}-{lane}"
        stdout = run.command(name, binary, "check", "package.toml", "--locked",
                             *options, "--diagnostic-format=json", cwd=cwd, status=status)
        require(not stdout, f"{name}: check produced unexpected stdout")
        stderr = (run.out / f"{name}.stderr").read_text(encoding="utf-8")
        if status == 0:
            require(not stderr, f"{name}: accepted input produced diagnostics")
            continue
        output = json.loads(stderr)["diagnostics"]
        for diagnostic in output:
            for location in [diagnostic["primary"], *diagnostic["related"]]:
                path = location["path"].replace("\\", "/").removeprefix("//?/")
                if path.casefold().startswith(root):
                    path = path[len(root):]
                if lane == "candidate" and path.startswith("library@editable:"):
                    path = "lib/" + path.split("/", 1)[1]
                location["path"] = path
        results.append(output)
    if status:
        require(results[0] == results[1], f"{label}: diagnostic mismatch\n{results!r}")
        run.counts["diagnostics"] += len(results[0])


def package_case(run):
    workspace = run.out / "original"
    write(workspace, {
        "package.toml": manifest("consumer", '[dependencies]\nlib = { path = "lib" }\n'),
        "src/app/main.zeo": MAIN,
        "lib/package.toml": manifest("library"),
        "lib/src/app/lib.zeo": LIBRARY,
    })
    run.command("lock", run.seed, "lock", "package.toml", cwd=workspace)
    replay = run.out / "relocated"
    shutil.copytree(workspace, replay)
    for lane, cwd in (("original", workspace), ("relocated", replay)):
        seed_graph = json.loads(run.command(f"{lane}-seed-graph", run.seed, "check", "package.toml",
                                           "--locked", "--emit-graph=json", cwd=cwd))["targets"][0]
        graph = run.resolve(f"{lane}-resolve", cwd, "--locked")
        compare_graph(graph, seed_graph)
        run.counts["bindings"] += compare_calls(graph, seed_graph, cwd)
        diagnostics(run, f"{lane}-valid", cwd, 0)
        write(cwd, {"src/app/main.zeo": MAIN.replace("dep.take(42)", "dep.take(true)")})
        diagnostics(run, f"{lane}-argument", cwd, 1)
        write(cwd, {"src/app/main.zeo": MAIN,
                    "lib/src/app/lib.zeo": LIBRARY.replace("return value", "return true")})
        diagnostics(run, f"{lane}-dependency-body", cwd, 1)
        write(cwd, {"lib/src/app/lib.zeo": LIBRARY})
        diagnostics(run, f"{lane}-restored", cwd, 0)
        write(cwd, {"src/app/main.zeo": MAIN.replace("dep.take(42)", "dep.identity::<i32>(42)"),
                    "lib/src/app/lib.zeo": GENERIC_LIBRARY})
        diagnostics(run, f"{lane}-generic", cwd, 0)
        write(cwd, {"src/app/main.zeo": MAIN.replace("dep.take(42)", "dep.identity::<i32>(true)")})
        diagnostics(run, f"{lane}-instantiated-identity-argument", cwd, 1)
        write(cwd, {"src/app/main.zeo": MAIN.replace("dep.take(42)", "dep.identity::<i32>(42)")})
        broken_identity = IDENTITY.replace("return value", "const number: i32 = true; _ = number; return value")
        write(cwd, {"lib/src/app/lib.zeo": LIBRARY + broken_identity})
        diagnostics(run, f"{lane}-instantiated-identity-body", cwd, 1)
        write(cwd, {"lib/src/app/lib.zeo": GENERIC_LIBRARY.replace("return value; }\n", "return true; }\n", 1)})
        label = f"{lane}-generic-dependency-body"
        diagnostics(run, label, cwd, 1)
        inventory = run.command(f"{label}-inventory", run.driver, "types", "package.toml", "--partial",
                                "--locked", "--diagnostic-format=json", cwd=cwd, status=1)
        rows = [line.split("\t") for line in inventory.splitlines() if line]
        require(any(row[0] == "checked" and row[-1] == "main" for row in rows),
                f"{label}: unaffected declaration absent from inventory")
        require(any(row[0] == "rejected" and row[-1] == "take" for row in rows),
                f"{label}: rejected declaration absent from inventory")
        require((run.out / f"{label}-candidate.stderr").read_bytes() ==
                (run.out / f"{label}-inventory.stderr").read_bytes(),
                f"{label}: inventory changed the rejection diagnostic")
        write(cwd, {"lib/src/app/lib.zeo": LIBRARY, "src/app/main.zeo": MAIN})
        # The Rust check command also checks tests on native targets. Keep
        # selection controls separate from the ordinary diagnostic comparison.
        write(cwd, {
            "src/app/main.zeo": MAIN + 'test "outside build" { const bad: i32 = true; }\n',
            "src/app/main_test.zeo": "paired test syntax must stay outside the build\n",
            "src/app/main_law.zeo": "paired law syntax must stay outside the build\n",
        })
        run.command(f"{lane}-build-selection", run.driver, "check", "package.toml",
                    "--locked", cwd=cwd)
        run.counts["build_selections"] += 1


def interface_case(run):
    workspace = run.out / "interfaces"
    write(workspace, {
        "package.toml": manifest("interfaces"),
        "src/app/main.zeo": """use contracts;
use implementation as sample;
interface Reader { fn read(self: &Self) -> bool; }
fn main() -> i32 {
    const value = sample.Value.new(42);
    return contracts.invoke::<sample.Value>(&value);
}
""",
        "src/contracts/reader.zeo": """pub interface Reader { fn read(self: &Self) -> i32; }
pub fn invoke<T: Reader>(value: &T) -> i32 { return T.read(value); }
""",
        "src/implementation/reader.zeo": """use contracts as api;
pub struct Value { pub value: i32 }
impl Value {
    pub fn new(value: i32) -> Self { return Value { value }; }
}
impl api.Reader for Value {
    fn read(self: &Self) -> i32 { return self.value; }
}
""",
    })
    run.command("interfaces-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "interfaces-valid", workspace, 0)


def variants_and_slice_case(run):
    workspace = run.out / "variants-and-slice"
    write(workspace, {
        "package.toml": manifest("variant-calls"),
        "src/app/main.zeo": """use values as imported;
fn reborrow(output: SliceMut) -> void {
    imported.append(&mut output);
    imported.append(&mut output);
}
fn main() -> i32 {
    const input = imported.Value.Number(42);
    return match input {
        imported.Value.Number(value) => value,
        imported.Value.Empty => 0,
    };
}
""",
        "src/values/values.zeo": """pub enum Value { Number(i32), Empty }
pub fn append(output: &mut SliceMut) -> void {}
""",
    })
    run.command("variants-and-slice-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "variants-and-slice-valid", workspace, 0)
    changed = workspace / "src/app/main.zeo"
    source = changed.read_text(encoding="utf-8")
    source = source.replace("fn main() -> i32 {", "fn accept(value: imported.Value) -> i32 { return 0; }\nfn main() -> i32 {")
    source = source[:source.index("    const input")] + "    return accept(true);\n}\n"
    write(workspace, {"src/app/main.zeo": source})
    diagnostics(run, "qualified-nominal-diagnostic", workspace, 1)


def late_const_case(run):
    workspace = run.out / "late-const"
    source = """fn choose(condition: bool) -> i32 {
    const value: i32;
    if condition { value = 1; } else { value = 2; }
    return value;
}
fn main() -> i32 { return choose(true); }
"""
    write(workspace, {"package.toml": manifest("late-const"), "src/app/main.zeo": source})
    run.command("late-const-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "late-const-valid", workspace, 0)
    write(workspace, {"src/app/main.zeo": source.replace("else { value = 2; }", "value = 2;")})
    diagnostics(run, "late-const-reassign", workspace, 1)


def owned_memory_case(run, compiler):
    workspace = run.out / "owned-memory"
    dependencies = """[dependencies]
core = { registry = "zeo", package = "zeo-core", version = "0.2.7" }
std = { registry = "zeo", package = "zeo-std", version = "0.2.11" }
"""
    source = """use core;
fn buffer_views(buffer: &mut Buffer) -> usize {
    {
        const bytes = core.mem.slice_mut(&mut *buffer);
        bytes[0] = b'z';
    }
    return core.mem.len(core.mem.slice(&*buffer));
}
fn storage_use(allocator: &HeapAllocator) -> Result<usize, AllocError> {
    var data: VectorStorage<u8> = try core.storage.heap(allocator, 1);
    defer core.storage.end(move data);
    match core.storage.push(&mut data, 42) {
        Result.Ok => {},
        Result.Err(_) => return Result.Err(AllocError.OutOfMemory),
    }
    const count = core.storage.len(&data);
    const value = *core.storage.get(&data, 0);
    if value == 42 { return Result.Ok(count); }
    return Result.Ok(0);
}
fn fill(buffer: &mut Buffer, byte: u8) -> void {
    const data = core.mem.slice_mut(&mut *buffer);
    data[0] = byte;
}
fn missing_byte() -> Result<u8, AllocError> { return Result.Err(AllocError.OutOfMemory); }
fn cleanup_during_arguments(allocator: &HeapAllocator) -> Result<void, AllocError> {
    var buffer = try core.mem.allocate_heap(allocator, 1, 0);
    defer core.mem.release(move buffer);
    fill(&mut buffer, try missing_byte());
    return Result.Ok();
}
fn main() -> i32 {
    const allocator = core.mem.heap();
    defer core.mem.end(move allocator);
    return 0;
}
"""
    write(workspace, {"package.toml": manifest("zeo-compiler", dependencies),
                      "src/app/main.zeo": source})
    shutil.copy2(compiler / "package.lock", workspace)
    options = ("--package-cache", compiler / ".zeo-packages")
    diagnostics(run, "owned-memory-valid", workspace, 0, *options)
    write(workspace, {"src/app/main.zeo": source.replace("core.storage.get(&data, 0)", "core.storage.get(&data, true)")})
    diagnostics(run, "owned-memory-storage-index", workspace, 1, *options)
    write(workspace, {"src/app/main.zeo": source.replace("    defer core.mem.end(move allocator);\n", "")})
    diagnostics(run, "owned-memory-missing-cleanup", workspace, 1, *options)

    helper = """use core;
pub fn run<T>(heap: &HeapAllocator) -> Result<void, AllocError> {
    const data: VectorStorage<T> = try core.storage.heap(heap, 0);
    core.storage.end(move data);
    return Result.Ok();
}
"""
    caller = """use helper;
fn exercise(heap: &HeapAllocator) -> Result<void, AllocError> {
    return helper.run::<u8>(heap);
}
fn main() -> i32 { return 0; }
"""
    write(workspace, {"src/helper/storage.zeo": helper, "src/app/main.zeo": caller})
    diagnostics(run, "specialized-vector-storage-valid", workspace, 0, *options)
    for element in ("Slice", "Text"):
        write(workspace, {"src/app/main.zeo": caller.replace("::<u8>", f"::<{element}>")})
        diagnostics(run, f"specialized-vector-storage-{element.lower()}", workspace, 1, *options)
    pending = "fn inspect(storage: &VectorStorage<Result<i32, bool>>) -> void {}"
    write(workspace, {"src/app/main.zeo": caller + pending + "\n"})
    diagnostics(run, "vector-storage-pending-result", workspace, 1, *options)


def map_error_case(run):
    workspace = run.out / "map-error"
    source = """fn read() -> Result<i32, bool> { return Result.Err(true); }
fn recover(error: bool) -> i32 { return 7; }
fn checked() -> Result<i32, i32> { return read().map_err(recover); }
fn main() -> i32 {
    return match checked() { Result.Ok(value) => value, Result.Err(code) => code };
}
"""
    write(workspace, {"package.toml": manifest("map-error"), "src/app/main.zeo": source})
    run.command("map-error-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "map-error-valid", workspace, 0)
    write(workspace, {"src/app/main.zeo": source.replace("recover(error: bool)", "recover(error: i32)")})
    diagnostics(run, "map-error-wrong-parameter", workspace, 1)


def alternative_arm_case(run):
    workspace = run.out / "alternative-arm"
    source = """fn select(mode: Option<i32>) -> i32 {
    var reading = 7;
    const borrowed = &reading;
    match mode {
        Option.Some(value) => { reading = value; },
        Option.None => { _ = *borrowed; },
    }
    return reading;
}
fn main() -> i32 { return select(Option.Some(8)); }
"""
    write(workspace, {"package.toml": manifest("alternative-arm"), "src/app/main.zeo": source})
    run.command("alternative-arm-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "alternative-arm-valid", workspace, 0)
    write(workspace, {"src/app/main.zeo": source.replace("reading = value;", "reading = value; _ = *borrowed;")})
    diagnostics(run, "same-arm-live-borrow", workspace, 1)


def field_and_variant_loans_case(run):
    workspace = run.out / "field-and-variant-loans"
    common = '''struct Pair<'a, 'b> { first: Text<'a>, second: Text<'b> }
struct Nested<'a, 'b> { pair: Pair<'a, 'b> }
enum Choice<'a, 'b> { Pair { first: Text<'a>, second: Text<'b> }, Other(Text<'b>) }
fn main() -> i32 { return 0; }
'''
    project = '''fn select<'a, 'b>(a: Text<'a>, b: Text<'b>) -> Text<'b> {
    const pair = Pair { second: b, first: a };
    const nested = Nested { pair };
    return nested.pair.second;
}
'''
    assigned = '''fn select<'a, 'b>(a: Text<'a>, b: Text<'b>) -> Text<'b> {
    var pair = Pair { first: a, second: "before" };
    pair.second = b;
    return pair.second;
}
'''
    match_arm = '''fn select<'a, 'b>(a: Text<'a>, b: Text<'b>, choose: bool) -> Text<'b> {
    const choice = if choose { Choice.Pair { second: b, first: a } } else { Choice.Other(b) };
    return match choice {
        Choice.Pair { second: selected, first: unused } => selected,
        Choice.Other(value) => value,
    };
}
'''
    propagate = '''fn parse_eval_limit(value: Text) -> Result<u64, Text<'static>> {
    const bad: Result<u64, Text> = Result.Err(value);
    return Result.Ok(try bad);
}
'''
    local = '''fn parse_eval_limit() -> Result<u64, &'static i32> {
    const local_value = 7;
    const bad: Result<u64, &i32> = Result.Err(&local_value);
    return Result.Ok(try bad);
}
'''
    write(workspace, {"package.toml": manifest("field-and-variant-loans"), "src/app/main.zeo": common})
    run.command("field-and-variant-loans-lock", run.seed, "lock", "package.toml", cwd=workspace)
    for label, source, status in (
        ("reordered-nested-field", project, 0),
        ("wrong-nested-field", project.replace("nested.pair.second", "nested.pair.first"), 1),
        ("borrowed-record-field-reassigned", assigned, 0),
        ("borrowed-record-field-wrong-origin", assigned.replace("pair.second = b", "pair.second = a"), 1),
        ("joined-variant-field", match_arm, 0),
        ("wrong-variant-field", match_arm.replace("=> selected", "=> unused"), 1),
        ("propagate-input-error", propagate, 1),
        ("propagate-local-error", local, 1),
        ("propagate-static-error", propagate.replace("Result.Err(value)", 'Result.Err("static")'), 0),
    ):
        write(workspace, {"src/app/main.zeo": common + source})
        diagnostics(run, label, workspace, status)


def helper_return_loans_case(run):
    workspace = run.out / "helper-return-loans"
    common = """struct Pair<'a> { first: Text<'a>, second: Text<'a> }
fn fail<'a>(p: Pair<'a>) -> Result<i32, Text<'a>> { return Result.Err(p.first); }
fn succeed<'a>(p: Pair<'a>) -> Result<Text<'a>, bool> { return Result.Ok(p.second); }
fn swap<'a>(p: Pair<'a>) -> Pair<'a> { return Pair { first: p.second, second: p.first }; }
fn main() -> i32 { return 0; }
"""
    checks = (
        ("helper-error-payload", "Result<i32, Text<'static>>", 'value, second: "safe"',
         "return Result.Ok(try fail(pair));"),
        ("helper-success-payload", "Result<Text<'static>, bool>", '"safe", second: value',
         "return Result.Ok(try succeed(pair));"),
        ("helper-projected-return", "Text<'static>", 'value, second: "safe"',
         "return swap(pair).second;"),
        ("helper-local-return", "Text<'static>", 'value, second: "safe"',
         "const swapped = swap(pair); return swapped.second;"),
    )
    write(workspace, {"package.toml": manifest("helper-return-loans"), "src/app/main.zeo": common})
    run.command("helper-return-loans-lock", run.seed, "lock", "package.toml", cwd=workspace)
    for label, result, fields, body in checks:
        source = f"fn select(value: Text) -> {result} {{ const pair = Pair {{ first: {fields} }}; {body} }}\n"
        write(workspace, {"src/app/main.zeo": common + source})
        diagnostics(run, label, workspace, 1)
        valid = source.replace("(value: Text)", "<'a>(value: Text<'a>)").replace("'static", "'a")
        write(workspace, {"src/app/main.zeo": common + valid})
        diagnostics(run, label + "-input-lifetime", workspace, 0)
        valid = source.replace("(value: Text)", "()").replace(fields, fields.replace("value", '"static"'))
        write(workspace, {"src/app/main.zeo": common + valid})
        diagnostics(run, label + "-static-lifetime", workspace, 0)


def c_boundary_case(run):
    workspace = run.out / "c-boundary"
    caller = """use boundary;
fn main() -> i32 {
    unsafe { return boundary.read(3); }
}
"""
    callee = """repr(C) struct NativeValue { pub value: i32, pub address: RawPointer }
extern C fn read_native(key: i32) -> NativeValue;
pub fn read(key: i32) -> i32 {
    unsafe { return read_native(key).value; }
}
"""
    write(workspace, {"package.toml": manifest("c-boundary"), "src/app/main.zeo": caller,
                      "src/boundary/native.zeo": callee})
    run.command("c-boundary-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "c-boundary-valid", workspace, 0)
    for label, source in (
        ("c-boundary-requires-unsafe", callee.replace("unsafe { return read_native(key).value; }", "return read_native(key).value;")),
        ("c-boundary-argument-type", callee.replace("read_native(key).value", "read_native(true).value")),
        ("c-boundary-incompatible-parameter", callee.replace("read_native(key: i32)", "read_native(key: i128)")),
        ("c-boundary-invalid-record", "repr(C) struct Invalid { pub value: Text }\n" + callee),
    ):
        write(workspace, {"src/boundary/native.zeo": source})
        diagnostics(run, label, workspace, 1)


def numeric_and_byte_views_case(run, compiler):
    workspace = run.out / "numeric-and-byte-views"
    dependencies = '''[dependencies]
core = { registry = "zeo", package = "zeo-core", version = "0.2.7" }
std = { registry = "zeo", package = "zeo-std", version = "0.2.11" }
'''
    source = '''use core;
use std;
const FIRST: u32 = 3;
fn classify(value: u32) -> u32 {
    return match value { FIRST => 0, 4 => 1, _ => 2 };
}
fn convert(value: u128, input: f32) -> usize {
    const converted = core.num.exact(usize, value);
    if !core.num.is_ok(converted) { return 0; }
    const integer = core.num.value_or(converted, 0);
    const sum = std.num.checked_add(integer, 1);
    if core.num.to_bits(input) == 0 { return 0; }
    return core.num.value_or(sum, 0);
}
fn main() -> i32 {
    const count: usize = 4;
    const inputs: [Text; count] = ["a", "b", "c", "d"];
    var bytes: [u8; 4] = [0; count];
    {
        var view = core.mem.slice_mut_from_array(&mut bytes);
        core.mem.slice_as_mut(&mut view)[0] = b'x';
    }
    const read = std.mem.slice_from_array(&bytes);
    if std.mem.len(read) == convert(3, 1.0) { return 0; }
    return 1;
}
'''
    write(workspace, {"package.toml": manifest("zeo-compiler", dependencies), "src/app/main.zeo": source})
    shutil.copy2(compiler / "package.lock", workspace)
    options = ("--package-cache", compiler / ".zeo-packages")
    diagnostics(run, "numeric-and-byte-views-valid", workspace, 0, *options)
    for label, mutation in (
        ("numeric-is-ok-scalar", source.replace("is_ok(converted)", "is_ok(value)")),
        ("numeric-value-or-scalar", source.replace("value_or(sum, 0)", "value_or(value, 0)")),
        ("float-bits-integer", source.replace("to_bits(input)", "to_bits(integer)")),
        ("array-slice-mutability", source.replace("slice_mut_from_array(&mut bytes)", "slice_mut_from_array(&bytes)")),
        ("array-length-mutable-local", source.replace("const count: usize", "var count: usize")),
        ("array-length-scalar-annotation", source.replace("[u8; 4]", "[u8; count]")),
    ):
        write(workspace, {"src/app/main.zeo": mutation})
        diagnostics(run, label, workspace, 1, *options)

    deferred = "\nfn optional_body(input: Text) -> bool { return core.text.is_ascii(input); }\n"
    write(workspace, {"src/app/main.zeo": source + deferred})
    diagnostics(run, "unreachable-body-deferred", workspace, 0, *options)
    output = run.command("unreachable-body-inventory", run.driver, "types", "package.toml", "--locked",
                         *options, "--partial", "--diagnostic-format=json", cwd=workspace)
    dispositions = [line.split("\t") for line in output.splitlines()]
    require(any(row[0] == "unsupported" and row[-1] == "optional_body" for row in dispositions),
            "the deferred function disappeared from the inventory")
    require(not any(row[0] == "reachable" and row[3] == "optional_body" for row in dispositions),
            "the deferred function was misclassified as reachable")
    reached = source.replace("if std.mem.len(read)", 'if optional_body("x") && std.mem.len(read)')
    write(workspace, {"src/app/main.zeo": reached + deferred})
    run.command("reached-body-seed", run.seed, "check", "package.toml", "--locked", *options, cwd=workspace)
    run.command("reached-body-candidate", run.driver, "check", "package.toml", "--locked", *options,
                "--diagnostic-format=json", cwd=workspace, status=1, diagnostic='"code":"EDEV"')


def visibility_and_entry_case(run):
    workspace = run.out / "visibility-and-entry"
    entry = "use lib.app as dep;\nprivate fn main() -> i32 { return dep.make().n; }\n"
    files = {
        "package.toml": manifest("visibility-consumer", '[dependencies]\nlib = { path = "lib" }\n'),
        "src/app/main.zeo": "fn other() -> i32 { return 0; }\n",
        "src/app/z.zeo": entry,
        "lib/package.toml": manifest("library"),
        "lib/src/app/lib.zeo": "pub struct Value { pub n: i32 }\npub fn make() -> Value { return Value { n: 0 }; }\n",
    }
    write(workspace, files)
    run.command("visibility-and-entry-lock", run.seed, "lock", "package.toml", cwd=workspace)
    moved = run.out / "visibility-relocated"
    shutil.copytree(workspace, moved)
    dependency = "lib/src/app/lib.zeo"
    for lane, root in (("visibility-original", workspace), ("visibility-relocated", moved)):
        diagnostics(run, f"{lane}-private-entry", root, 0)
        write(root, {dependency: files[dependency].replace("pub fn make", "fn make")})
        diagnostics(run, f"{lane}-module-function", root, 1)
        write(root, {dependency: files[dependency].replace("pub fn make", "private fn make")})
        diagnostics(run, f"{lane}-private-function", root, 1)
        write(root, {dependency: files[dependency].replace("pub n:", "private n:")})
        diagnostics(run, f"{lane}-field-call-result", root, 1)
        for label, operation in (
            ("read", "const x = dep.make(); return x.n;"),
            ("grouped-read", "const x = dep.make(); return (x).n;"),
            ("write", "var x = dep.make(); x.n = 1; return 0;"),
            ("borrow", "const x = dep.make(); const n = &x.n; return *n;"),
        ):
            write(root, {"src/app/z.zeo": entry.replace("return dep.make().n;", operation)})
            diagnostics(run, f"{lane}-field-{label}", root, 1)
        write(root, {
            dependency: files[dependency].replace("pub n:", "private n:") +
            "pub struct Wrapper { pub item: Value }\npub fn wrap() -> Wrapper { return Wrapper { item: make() }; }\n",
        })
        for label, receiver in (
            ("call-chain", "dep.wrap()"),
            ("grouped-call-chain", "(dep.wrap())"),
            ("named-chain", "x"),
            ("grouped-chain", "(x)"),
            ("indexed-chain", "[x][0]"),
        ):
            write(root, {"src/app/z.zeo": entry.replace("return dep.make().n;", f"const x = dep.wrap(); return {receiver}.item.n;")})
            diagnostics(run, f"{lane}-field-{label}", root, 1)


def ordered_visibility_and_empty_entry(run):
    workspace = run.out / "ordered-visibility"
    write(workspace, {
        "package.toml": manifest("ordered-visibility"),
        "src/app/main.zeo": "use z;\nuse a;\nfn main() -> i32 { return 0; }\n",
        "src/z/first.zeo": "use hidden;\nfn first() -> i32 { return hidden.secret(); }\n",
        "src/a/second.zeo": "use hidden;\nfn second() -> i32 { return hidden.secret(); }\n",
        "src/hidden/hidden.zeo": "fn secret() -> i32 { return 0; }\n",
        "src/plain/plain.zeo": "pub fn keep() -> void {}\n",
    })
    run.command("ordered-visibility-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "ordered-hidden-functions", workspace, 1)
    write(workspace, {"src/app/main.zeo": "use a;\nuse z;\nfn main() -> i32 { return 0; }\n"})
    diagnostics(run, "reversed-hidden-functions", workspace, 1)
    write(workspace, {"src/app/main.zeo": ""})
    diagnostics(run, "empty-entry-source", workspace, 1)
    write(workspace, {"src/app/main.zeo": "use plain;\nfn main() -> i32 { SliceMut.foo(); return 0; }\n"})
    diagnostics(run, "unknown-slice-associated-call", workspace, 1)
    write(workspace, {"src/app/main.zeo": "use plain as SliceMut;\nfn main() -> i32 { SliceMut.keep(); return 0; }\n"})
    diagnostics(run, "slice-name-as-import-alias", workspace, 0)


def nested_overlap_case(run):
    workspace = run.out / "nested-overlap"
    source = """struct Inner { first: i32, second: i32 }
struct Outer { inner: Inner }
fn main() -> i32 {
    var record = Outer { inner: Inner { first: 1, second: 2 } };
    const loan = &record.inner.first;
    record.inner.second = 9;
    return *loan;
}
"""
    write(workspace, {"package.toml": manifest("nested-overlap"), "src/app/main.zeo": source})
    run.command("nested-overlap-lock", run.seed, "lock", "package.toml", cwd=workspace)
    diagnostics(run, "nested-sibling-borrow", workspace, 0)
    for label, assigned in (
        ("nested-same-field-borrow", "record.inner.first = 9"),
        ("nested-parent-borrow", "record.inner = Inner { first: 9, second: 2 }"),
    ):
        write(workspace, {"src/app/main.zeo": source.replace("record.inner.second = 9", assigned)})
        diagnostics(run, label, workspace, 1)
    tuple_source = """fn main() -> i32 {
    var record = ((1, 2), (3, 4));
    const loan = &record.0.0;
    record.00.01 = 9;
    return *loan;
}
"""
    write(workspace, {"src/app/main.zeo": tuple_source})
    diagnostics(run, "tuple-sibling-borrow", workspace, 0)
    for label, assigned in (
        ("tuple-equivalent-field-borrow", "record.00.00 = 9"),
        ("tuple-equivalent-parent-borrow", "record.00 = (9, 2)"),
    ):
        write(workspace, {"src/app/main.zeo": tuple_source.replace("record.00.01 = 9", assigned)})
        diagnostics(run, label, workspace, 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("seed", "driver", "out"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, help="compiler package with a hydrated locked cache")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    run = Run(out, args.seed.resolve(), args.driver.resolve())
    package_case(run)
    interface_case(run)
    variants_and_slice_case(run)
    late_const_case(run)
    map_error_case(run)
    alternative_arm_case(run)
    field_and_variant_loans_case(run)
    helper_return_loans_case(run)
    nested_overlap_case(run)
    c_boundary_case(run)
    visibility_and_entry_case(run)
    ordered_visibility_and_empty_entry(run)
    if args.compiler is not None:
        owned_memory_case(run, args.compiler.resolve())
        numeric_and_byte_views_case(run, args.compiler.resolve())
    report = {
        "seed_revision": SEED,
        "seed_sha256": sha256(run.seed.read_bytes()).hexdigest(),
        "driver_sha256": sha256(run.driver.read_bytes()).hexdigest(),
        **run.counts,
    }
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
