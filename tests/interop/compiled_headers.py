"""Drive the compiled Zeo CLI and its native outputs under the host toolchain."""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def invoke(command, cwd, *, expected=0, env=None):
    process = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)
    if process.returncode != expected:
        raise AssertionError(
            f"{command!r}: expected exit {expected}, got {process.returncode}\n"
            f"{process.stdout}\n{process.stderr}"
        )
    return process.stderr


def probe(driver, workspace, runtime_root, scenario, reference):
    runtime = ["--runtime-root", runtime_root] if runtime_root else []
    extension = ".exe" if os.name == "nt" else ""
    image = workspace / f"answer{extension}"
    source = workspace / "main.zeo"

    def write(name, text):
        (workspace / name).write_text(text + "\n", encoding="utf-8")

    def check(expected=0):
        return invoke([driver, "check", source], workspace, expected=expected)

    def build(answer):
        invoke([driver, "build", source, "-o", image, *runtime], workspace)
        invoke([image], workspace, expected=answer)

    if scenario in ("all", "loose"):
        probe_loose(driver, workspace, image, source, runtime, write, check, build)
    if scenario in ("all", "cpp-signatures"):
        probe_cpp_signatures(driver, workspace, source, write, check, build)
    if scenario in ("all", "package"):
        probe_package(driver, workspace, image, runtime, write)
    if scenario == "cpp-owner":
        probe_cpp_owner(driver, reference, workspace, image, runtime, write)
    if scenario in ("all", "callback-types"):
        probe_callback_types(driver, workspace, image, runtime, write)
    if scenario in ("all", "callback"):
        probe_callback(driver, workspace, image, runtime, write)
    if scenario in ("all", "exports"):
        probe_exports(driver, workspace, image, source, runtime, write)
    if scenario in ("all", "protection"):
        probe_header_output(driver, workspace, source, runtime, write)
        probe_positional_output(driver, workspace, source, write)
    if scenario in ("all", "layouts"):
        probe_layouts(driver, workspace, source, runtime, write)


def probe_loose(driver, workspace, image, source, runtime, write, check, build):
    write("answer.h", "int abs(int);")
    write(
        source.name,
        'c import math from "answer.h" { abs; }\n'
        "fn main() -> i32 { unsafe { return math.abs(-42); } }",
    )
    check()
    build(42)
    print("C header declaration and native call")

    write("body.h", "#define ADDEND 1")
    write(
        "math.hpp",
        '#include "body.h"\n'
        "namespace demo { inline int answer(int x) noexcept { return x + ADDEND; } }",
    )
    write(
        source.name,
        'cpp import math from "math.hpp" { demo::answer; }\n'
        "fn main() -> i32 { unsafe { return math.answer(41); } }",
    )
    check()
    build(42)
    before = image.read_bytes()
    write("body.h", "#define ADDEND 2")
    build(43)
    assert image.read_bytes() != before
    print("C++ inline call and transitive header change")
    before = image.read_bytes()
    write(
        "math.hpp",
        "namespace demo { inline int answer(int) { throw 42; } }",
    )
    assert check(1)
    invoke([driver, "build", source, "-o", image, *runtime], workspace, expected=1)
    assert image.read_bytes() == before
    invoke([image], workspace, expected=43)
    print("Throwing C++ call rejected at a scalar boundary; previous image preserved")

    write(
        "math.hpp",
        "namespace demo {\n"
        "inline int answer(int x) noexcept { return x + 1; }\n"
        "inline int answer(double x) noexcept { return static_cast<int>(x) + 2; }\n"
        "}",
    )
    write(
        source.name,
        'cpp import math from "math.hpp" { demo::answer(int) as selected; }\n'
        "fn main() -> i32 { unsafe { return math.selected(41); } }",
    )
    check()
    build(42)
    write(
        source.name,
        'cpp import math from "math.hpp" { demo::answer; }\n'
        "fn main() -> i32 { return 0; }",
    )
    assert "overload" in check(1).lower()
    print("Explicit C++ overload selection and ambiguity diagnostic")

    write(
        "math.hpp",
        "namespace demo { inline int answer(int x) noexcept { return x + 1; } }",
    )
    write(
        source.name,
        'cpp import math from "math.hpp";\n'
        "fn main() -> i32 { unsafe { return math.answer(41); } }",
    )
    check()
    build(42)
    print("C++ binding selected by use of a short import")

    write(
        source.name,
        'c import math from "answer.h" { absent; }\nfn main() -> i32 { return 0; }',
    )
    assert check(1)
    write(
        source.name,
        'c import math from "answer.h" { abs; }\n'
        "fn main() -> i32 { return math.abs(-42); }",
    )
    assert "unsafe" in check(1).lower()
    print("Missing selection and safe-context call rejected")

    no_clang = os.environ.copy()
    no_clang["LIBCLANG_PATH"] = str(workspace / "missing-llvm")
    write(source.name, "fn main() -> i32 { return 42; }")
    invoke([driver, "check", source], workspace, env=no_clang)
    write(
        source.name,
        'c import math from "answer.h" { abs; }\nfn main() -> i32 { return 0; }',
    )
    assert "libclang" in invoke([driver, "check", source], workspace, expected=1, env=no_clang).lower()
    print("Ordinary source checks with libclang unavailable")


def probe_cpp_signatures(driver, workspace, source, write, check, build):
    write(
        "signature.hpp",
        "inline int empty() noexcept { return 42; }\n"
        "inline int qualified(const int n) noexcept { return n; }\n"
        "inline int plain(int n) noexcept { return n; }\n"
        "inline int shorthand(unsigned int n) noexcept { return n == 42 ? 42 : 1; }\n"
        "inline int shorthand(int) noexcept { return 1; }\n"
        "int removed(int) noexcept = delete;",
    )
    write(
        source.name,
        'cpp import api from "signature.hpp" { '
        "empty(void); qualified(int); plain(const int); shorthand(unsigned); }\n"
        "fn main() -> i32 {\n"
        "    unsafe {\n"
        "        if api.empty() != 42 || api.qualified(42) != 42 || api.plain(42) != 42 { return 1; }\n"
        "        return api.shorthand(42);\n"
        "    }\n"
        "}",
    )
    check()
    build(42)
    write(
        source.name,
        'cpp import api from "signature.hpp" { removed(int); }\n'
        "fn main() -> i32 { return 0; }",
    )
    assert "deleted or unavailable" in check(1)
    print("Equivalent C++ signatures select the correct overload; deleted selection rejected")


def probe_package(driver, workspace, image, runtime, write):
    (workspace / "src" / "app").mkdir(parents=True, exist_ok=True)
    (workspace / "native").mkdir(exist_ok=True)
    write(
        "package.toml",
        'manifest-version = 1\n[package]\nname = "header-check"\n'
        'version = "0.1.0"\nsource-root = "src"\n'
        '[cpp]\ninclude-dirs = ["native"]\nsources = ["src/native.cpp"]\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"',
    )
    write("native/api.hpp", "namespace demo { int answer(int x) noexcept; }")
    write(
        "src/native.cpp",
        '#include "api.hpp"\nint demo::answer(int x) noexcept { return x + 1; }',
    )
    write(
        "src/app/main.zeo",
        'cpp import math from "api.hpp" { demo::answer; }\n'
        "fn main() -> i32 { unsafe { return math.answer(41); } }",
    )
    manifest = workspace / "package.toml"
    invoke([driver, "check", manifest], workspace)
    invoke([driver, "build", manifest, "-o", image, *runtime], workspace)
    invoke([image], workspace, expected=42)
    print("Package C++ include directories and implementation source")


def probe_callback(driver, workspace, image, runtime, write):
    (workspace / "src" / "app").mkdir(parents=True, exist_ok=True)
    (workspace / "native").mkdir(exist_ok=True)
    manifest = workspace / "package.toml"
    write(
        "native/callback.h",
        "typedef int (*Step)(int);\nint apply_step(Step step, int value);",
    )
    write(
        "src/callback.c",
        '#include "callback.h"\n'
        "int apply_step(Step step, int value) { return step ? step(value) : value + 1; }",
    )
    write(
        manifest.name,
        'manifest-version = 1\n[package]\nname = "header-check"\n'
        'version = "0.1.0"\nsource-root = "src"\n'
        '[c]\ninclude-dirs = ["native"]\nsources = ["src/callback.c"]\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"',
    )
    write(
        "src/app/main.zeo",
        'use intrinsic;\nc import api from "callback.h" { apply_step; }\n'
        "export C fn increment(n: i32) -> i32 { return n + 1; }\n"
        "fn main() -> i32 {\n"
        "    unsafe { return api.apply_step(intrinsic.ffi.callback(increment), 41); }\n"
        "}",
    )
    invoke([driver, "check", manifest], workspace)
    invoke([driver, "build", manifest, "-o", image, *runtime], workspace)
    invoke([image], workspace, expected=42)
    print("C callback selected through a header and executed by C")

    write(
        "src/app/main.zeo",
        'use intrinsic;\nc import api from "callback.h" { apply_step; }\n'
        "fn main() -> i32 {\n"
        "    unsafe { return api.apply_step(intrinsic.ffi.callback_null(Callback<i32, i32>), 41); }\n"
        "}",
    )
    invoke([driver, "check", manifest], workspace)
    invoke([driver, "build", manifest, "-o", image, *runtime], workspace)
    invoke([image], workspace, expected=42)
    print("Typed null callback passed to C")

    before = image.read_bytes()
    write(
        "src/app/main.zeo",
        'use intrinsic;\nc import api from "callback.h" { apply_step; }\n'
        "export C fn wrong(n: i64) -> i64 { return n + 1; }\n"
        "fn main() -> i32 {\n"
        "    unsafe { return api.apply_step(intrinsic.ffi.callback(wrong), 41); }\n"
        "}",
    )
    assert invoke([driver, "check", manifest], workspace, expected=1)
    assert image.read_bytes() == before
    print("ABI-incompatible callback signature rejected")

    write(
        "src/app/main.zeo",
        'use intrinsic;\nc import api from "callback.h" { apply_step; }\n'
        "export C fn increment(n: i32) -> i32 { return n + 1; }\n"
        "fn main() -> i32 {\n"
        "    const increment: i32 = 11;\n"
        "    unsafe { return api.apply_step(intrinsic.ffi.callback(increment), 41); }\n"
        "}",
    )
    assert "unshadowed export C function" in invoke([driver, "check", manifest], workspace, expected=1)

    write(
        "native/callback.h",
        "#include <stddef.h>\n"
        "typedef int (*Step)(size_t);\n"
        "int apply_step(Step step, size_t value);\n"
        "int (*selected_step(void))(size_t);",
    )
    write(
        "src/callback.c",
        '#include "callback.h"\n'
        "int apply_step(Step step, size_t value) { return step(value); }\n"
        "static int answer(size_t value) { return value == 41 ? 42 : 1; }\n"
        "Step selected_step(void) { return answer; }",
    )
    write(
        "src/app/main.zeo",
        'use intrinsic;\nc import api from "callback.h" { apply_step; selected_step; }\n'
        "export C fn increment(n: usize) -> i32 { if n == 41 { return 42; } return 1; }\n"
        "fn main() -> i32 {\n"
        "    unsafe {\n"
        "        if api.apply_step(intrinsic.ffi.callback(increment), 41) != 42 { return 1; }\n"
        "        return api.apply_step(api.selected_step(), 41);\n"
        "    }\n"
        "}",
    )
    invoke([driver, "check", manifest], workspace)
    invoke([driver, "build", manifest, "-o", image, *runtime], workspace)
    invoke([image], workspace, expected=42)
    print("Callback typedef retains size_t and a C function returns a callback")


def probe_cpp_owner(driver, reference, workspace, image, runtime, write):
    for directory in ("src/app", "inc", "support/src", "support/inc"):
        (workspace / directory).mkdir(parents=True, exist_ok=True)
    write(
        "package.toml",
        'manifest-version = 1\n[package]\nname = "scope-check"\nversion = "0.1.0"\n'
        'source-root = "src"\n[dependencies]\nsupport = { path = "support" }\n'
        '[cpp]\ninclude-dirs = ["inc"]\nlanguage-standard = "c++17"\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"',
    )
    write("inc/config.hpp", "#define ANSWER 13")
    write("src/app/main.zeo", "use support;\nfn main() -> i32 { return support.answer(); }")
    write(
        "support/package.toml",
        'manifest-version = 1\n[package]\nname = "support"\nversion = "0.1.0"\n'
        'source-root = "src"\n[cpp]\ninclude-dirs = ["inc"]\n'
        'language-standard = "c++20"\nsources = ["src/answer.cpp"]',
    )
    write(
        "support/src/lib.zeo",
        'cpp import api from "api.hpp" { demo::inline_answer; demo::source_answer; }\n'
        "pub fn answer() -> i32 { unsafe {\n"
        "    if api.inline_answer() != api.source_answer() { return 1; }\n"
        "    return api.source_answer();\n"
        "} }",
    )
    write(
        "support/inc/api.hpp",
        '#include <config.hpp>\n'
        "namespace demo {\n"
        "template<class T> concept Supported = true;\n"
        "inline int inline_answer() noexcept { return ANSWER; }\n"
        "int source_answer() noexcept;\n"
        "}",
    )
    write(
        "support/src/answer.cpp",
        '#include "api.hpp"\n'
        "int demo::source_answer() noexcept { static_assert(Supported<int>); return ANSWER; }",
    )
    manifest = workspace / "package.toml"
    for answer in (42, 43):
        write("support/inc/config.hpp", f"#define ANSWER {answer}")
        if answer == 42:
            invoke([reference, "lock", manifest], workspace)
        invoke([driver, "build", manifest, "-o", image, *runtime], workspace)
        invoke([image], workspace, expected=answer)
    print("Package C++ adapters and sources use the owning package's includes and standard")


def probe_callback_types(driver, workspace, image, runtime, write):
    (workspace / "src" / "app").mkdir(parents=True, exist_ok=True)
    write(
        "package.toml",
        'manifest-version = 1\n[package]\nname = "callback-types"\nversion = "0.1.0"\n'
        'source-root = "src"\n[c]\nsources = ["src/callback_types.c"]\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"',
    )
    write(
        "src/callback_types.c",
        "struct Handlers { int (*empty)(void); int (*combine)(int, int); };\n"
        "int run_handlers(struct Handlers handlers) { return handlers.combine(handlers.empty(), 2); }\n"
        "int run_port(int (*next)(int), int port) { return next(port); }",
    )
    write(
        "src/app/main.zeo",
        "use intrinsic;\n"
        "repr(C) struct Handlers { empty: Callback<i32>, combine: Callback<i32, i32, i32> }\n"
        "repr(transparent) struct Port(i32);\n"
        "extern C fn run_handlers(handlers: Handlers) -> i32;\n"
        "extern C fn run_port(next: Callback<Port, Port>, port: Port) -> Port;\n"
        "export C fn empty() -> i32 { return 40; }\n"
        "export C fn combine(a: i32, b: i32) -> i32 { return a + b; }\n"
        "export C fn next(port: Port) -> Port { return Port(port.0 + 1); }\n"
        "fn main() -> i32 {\n"
        "    const empty_ref: Callback<i32> = intrinsic.ffi.callback(empty);\n"
        "    const combine_ref: Callback<i32, i32, i32> = intrinsic.ffi.callback(combine);\n"
        "    unsafe {\n"
        "        if run_handlers(Handlers { empty: empty_ref, combine: combine_ref }) != 42 { return 1; }\n"
        "        return run_port(intrinsic.ffi.callback(next), Port(41)).0;\n"
        "    }\n"
        "}",
    )
    manifest = workspace / "package.toml"
    invoke([driver, "check", manifest], workspace)
    invoke([driver, "build", manifest, "-o", image, *runtime], workspace)
    invoke([image], workspace, expected=42)
    print("Explicit C callback types in records and transparent ABI wrappers")


def probe_exports(driver, workspace, image, source, runtime, write):
    declarations = (
        "repr(C) struct Packet { value: i32, increment: i32 }\n"
        "export C fn replay_packet(value: i32, increment: i32) -> i32 {\n"
        "    const packet = Packet { value, increment };\n"
        "    return packet.value + packet.increment;\n"
        "}"
    )
    write(source.name, declarations)
    artifact = workspace / "library.c"
    invoke([driver, "emit-c", source, "-o", artifact, "--kind", "shared-library"], workspace)
    emitted = artifact.read_text(encoding="utf-8")
    assert "ZEO_EXPORT int32_t replay_packet(" in emitted
    assert "int main(" not in emitted

    archive = workspace / "archive.c"
    invoke([driver, "emit-c", source, "-o", archive, "--kind", "static-library"], workspace)
    emitted = archive.read_text(encoding="utf-8")
    assert "__declspec(dllexport)" not in emitted
    assert "int main(" not in emitted

    write(source.name, declarations + "\nfn main() -> i32 { return replay_packet(40, 2); }")
    invoke([driver, "build", source, "-o", image, *runtime], workspace)
    invoke([image], workspace, expected=42)

    write(
        source.name,
        "repr(C) struct Bad { value: Text }\n"
        "export C fn bad_layout(value: Bad) -> void { _ = value; }",
    )
    assert invoke([driver, "check", source], workspace, expected=1)
    print("Loose C export for shared and static emission, executable, and repr(C) validation")


def probe_header_output(driver, workspace, source, runtime, write):
    write("api.h", '#include "dependency.h"')
    write("dependency.h", "int abs(int);")
    write(
        source.name,
        'c import api from "api.h" { abs; }\n'
        "fn main() -> i32 { unsafe { return api.abs(-42); } }",
    )
    protected = workspace / "dependency.h"
    before = protected.read_bytes()
    error = invoke([driver, "build", source, "-o", protected, *runtime], workspace, expected=1)
    assert "would overwrite a foreign header input" in error
    assert protected.read_bytes() == before
    print("Native output cannot overwrite a transitive header input")


def probe_positional_output(driver, workspace, source, write):
    write("api.h", '#include "zeo_program.h"')
    write("zeo_program.h", "int abs(int);")
    write(
        source.name,
        'c import api from "api.h" { abs; }\n'
        "fn main() -> i32 { unsafe { return api.abs(-42); } }",
    )
    protected = workspace / "zeo_program.h"
    before = protected.read_bytes()
    error = invoke([driver, "emit-c", source, "."], workspace, expected=1)
    assert "would overwrite a foreign header input" in error
    assert protected.read_bytes() == before
    assert not (workspace / "zeo_entry.c").exists()
    print("Positional C emission protects transitive headers before writing any unit")


def probe_layouts(driver, workspace, source, runtime, write):
    if os.name != "nt":
        return
    write(
        source.name,
        "repr(C) struct Pair { tag: u8, value: i32 }\n"
        "repr(C, packed) struct PackedPair { tag: u8, value: i32 }\n"
        "export C fn update_pair(pair: Pair) -> Pair {\n"
        "    return Pair { tag: pair.tag, value: pair.value + 1 };\n"
        "}\n"
        "export C fn update_packed(pair: PackedPair) -> PackedPair {\n"
        "    return PackedPair { tag: pair.tag, value: pair.value + 1 };\n"
        "}",
    )
    emitted = workspace / "layout.c"
    library = workspace / "layout.dll"
    invoke([driver, "emit-c", source, "-o", emitted, "--kind", "shared-library"], workspace)
    includes = []
    if runtime:
        root = runtime[1]
        includes = [f"/I{root / 'compiler/src/native'}", f"/I{root / 'src/codegen/runtime'}"]
    invoke(["cl", "/nologo", "/std:c17", "/LD", *includes, emitted, f"/Fe{library}"], workspace)
    check_layout = '''
import ctypes
import sys

class Pair(ctypes.Structure):
    _fields_ = [("tag", ctypes.c_uint8), ("value", ctypes.c_int32)]

class PackedPair(ctypes.Structure):
    _pack_ = 1
    _fields_ = Pair._fields_

library = ctypes.CDLL(sys.argv[1])
for name, ty, layout in (
    ("update_pair", Pair, (8, 4, 4)),
    ("update_packed", PackedPair, (5, 1, 1)),
):
    assert (ctypes.sizeof(ty), ctypes.alignment(ty), ty.value.offset) == layout
    function = getattr(library, name)
    function.argtypes = [ty]
    function.restype = ty
    result = function(ty(7, 41))
    assert (result.tag, result.value) == (7, 42)
'''
    invoke([sys.executable, "-c", check_layout, library], workspace)
    print("Normal and packed repr(C) layouts and by-value DLL calls")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("driver", type=Path)
    parser.add_argument("scratch_parent", type=Path)
    parser.add_argument("--runtime-root", type=Path)
    parser.add_argument("--reference", type=Path, help="driver used to lock the cpp-owner fixture")
    parser.add_argument("--scenario", choices=("all", "loose", "cpp-signatures", "package", "cpp-owner", "callback", "callback-types", "exports", "protection", "layouts"), default="all")
    args = parser.parse_args()
    runtime_root = args.runtime_root.resolve(strict=True) if args.runtime_root else None
    reference = args.reference.resolve(strict=True) if args.reference else None
    if args.scenario == "cpp-owner" and reference is None:
        parser.error("--scenario cpp-owner requires --reference")
    with tempfile.TemporaryDirectory(dir=args.scratch_parent) as directory:
        probe(args.driver.resolve(strict=True), Path(directory).resolve(), runtime_root, args.scenario, reference)


if __name__ == "__main__":
    main()
