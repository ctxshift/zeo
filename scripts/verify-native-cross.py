"""Replay hosted Zig cross-build controls against the seed and compiled Zeo."""

import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import shutil
import struct
import subprocess


TARGETS = (
    ("x86_64-linux", "linux-x64", "x86_64-linux-gnu", 1, 42),
    ("aarch64-linux", "linux-arm64", "aarch64-linux-gnu", 2, 44),
    ("aarch64-macos", "macos-arm64", "aarch64-macos", 3, 45),
)
HOST = {"AMD64": "x86_64", "arm64": "aarch64", "ARM64": "aarch64"}.get(
    platform.machine(), platform.machine()
) + "-" + {"Darwin": "macos", "Windows": "windows", "Linux": "linux"}[platform.system()]


class Replay:
    def __init__(self, out, zig):
        self.out = out
        self.evidence = out / "evidence"
        self.evidence.mkdir(parents=True)
        self.zig = zig
        self.cc = f'"{zig}" cc'
        self.count = 0

    def run(self, label, args, cwd, status=0, cc=None):
        self.count += 1
        env = dict(os.environ)
        if cc is not None:
            env["CC"] = cc
        argv = [str(arg) for arg in args]
        result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=180)
        receipt = self.evidence / f"{self.count:03}-{label}"
        receipt.with_suffix(".stdout").write_bytes(result.stdout)
        receipt.with_suffix(".stderr").write_bytes(result.stderr)
        receipt.with_suffix(".json").write_text(
            json.dumps({"argv": argv, "cwd": str(cwd), "CC": cc, "exit": result.returncode}),
            encoding="utf-8",
        )
        if result.returncode != status:
            raise AssertionError(f"{label}: expected exit {status}, got {result.returncode}: {result.stderr!r}")
        return result

    def prepare(self, work):
        native = work / "native"
        app = work / "app"
        write(
            app / "package.toml",
            """manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
native = { path = '../native' }
[targets.app]
kind = 'executable'
root-module = 'app'
""",
        )
        write(
            app / "src/app/main.zeo",
            """use intrinsic;
extern C fn config_value() -> i32;
extern C fn from_archive() -> i32;
extern C fn from_object() -> i32;
fn main() -> i32 {
    const arch = comptime if intrinsic.comptime.is_x86_64() { 1 } else { 2 };
    unsafe { return arch + config_value() + from_archive() + from_object(); }
}
""",
        )
        config = """manifest-version = 1
[package]
name = 'native'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/config.c']
"""
        write(
            native / "src/config.c",
            """#include <value.h>
#if EXPECTED != VALUE
#error incorrect C overlay
#endif
#if (VALUE == 1 && !(defined(__x86_64__) && defined(__linux__))) || (VALUE == 2 && !(defined(__aarch64__) && defined(__linux__))) || (VALUE == 3 && !(defined(__aarch64__) && defined(__APPLE__)))
#error wrong target for package C
#endif
int config_value(void) { return VALUE; }
""",
        )
        write(work / "archive.c", "int from_archive(void) { return 30; }\n")
        write(work / "explicit.c", "int from_object(void) { return 10; }\n")
        for _, overlay, triple, value, _ in TARGETS:
            directory = native / "src" / overlay
            write(directory / "value.h", f"#define VALUE {value}\n")
            config += f"""[c.{overlay}]
defines = {{ EXPECTED = '{value}' }}
include-dirs = ['src/{overlay}']
[native-assets.{overlay}]
link-inputs = ['src/{overlay}/libanswer.a']
"""
            for name in ("archive", "explicit"):
                self.run("compile-fixture", (self.zig, "cc", "-target", triple, "-c", work / f"{name}.c", "-o", directory / f"{name}.o"), work)
            self.run("archive-fixture", (self.zig, "ar", "rcs", directory / "libanswer.a", directory / "archive.o"), work)
        write(native / "package.toml", config)
        self.run("ios-fixture", (self.zig, "cc", "-target", "aarch64-ios", "-c", work / "explicit.c", "-o", work / "ios.o"), work)
        self.run("ios-archive", (self.zig, "ar", "rcs", work / "libios.a", work / "ios.o"), work)

    def lane(self, name, driver, runtime, work, library_fixture, review_controls):
        destination = work / name
        destination.mkdir()

        def build(label, source, output, *args, cc=None, status=0):
            flags = ("--runtime-root", runtime) if runtime is not None else ()
            return self.run(name + "-" + label, (driver, "build", source, "-o", output, *flags, *args), work, status, cc or self.cc)

        for target, overlay, _, _, expected in TARGETS:
            manifest = work / "app/package.toml"
            output = destination / target
            cache = destination / "cache"
            flags = ("--native-target", target, "--profile", "shipping", "--cache-dir", cache, "--explain")
            obj = work / "native/src" / overlay / "explicit.o"
            build("cold-" + target, manifest, output, *flags, "--link-input", obj)
            verify_image(output, target)
            warm = build("warm-" + target, manifest, output, *flags, "--link-input", obj)
            assert b"native reuse disabled" in warm.stderr and b"objects 0 reused" in warm.stderr
            if HOST == target:
                self.run(name + "-native-exit", (output,), work, expected)
            else:
                assert (cache / "targets" / target / "generated").is_dir()
            wrong = next(case[1] for case in TARGETS if case[0] != target)
            before = output.read_bytes()
            result = build("wrong-" + target, manifest, output, *flags, "--link-input", work / "native/src" / wrong / "explicit.o", status=1)
            assert b"target-matching native object" in result.stderr and output.read_bytes() == before

        source = work / "input.zeo"
        library = work / "library.zeo"
        write(source, "fn main() -> i32 { return 42; }\n")
        write(library, "export C fn marker() -> i32 { return 1; }\n")
        shared_source, archive_source = library, library
        if library_fixture == "manifest":
            shared_source = package(work / "shared", "shared-library", library.read_text(encoding="utf-8"))
            archive_source = package(work / "archive", "static-library", library.read_text(encoding="utf-8"))
        uncached = destination / "uncached/program"
        build("uncached", source, uncached, "--native-target", "aarch64-linux", "--no-cache")
        verify_image(uncached, "aarch64-linux")
        assert not (uncached.parent / ".zeo-cache").exists()
        pie = destination / "pie"
        linux = ("--native-target", "x86_64-linux", "--no-cache")
        build("pie", source, pie, *linux, cc=self.cc + " -pie")
        before = pie.read_bytes()
        assert before[16:18] == b"\x03\x00"
        wrong = build("shared-as-exe", source, pie, *linux, cc=self.cc + " -shared", status=1)
        assert b"found an ELF shared library" in wrong.stderr and pie.read_bytes() == before
        shared_options = (*linux, "--kind", "shared-library") if library_fixture == "loose" else linux[:2]
        build("shared", shared_source, destination / "libmarker.so", *shared_options)

        mac = ("--native-target", "aarch64-macos", "--no-cache")
        archive_options = (*mac, "--kind", "static-library") if library_fixture == "loose" else mac[:2]
        archive = destination / "libmarker.a"
        obj = work / "native/src/macos-arm64/explicit.o"
        build("archive", archive_source, archive, *archive_options, "--link-input", obj)
        before = archive.read_bytes()
        wrong = build("ios-object", archive_source, archive, *archive_options, "--link-input", work / "ios.o", status=1)
        assert b"expected macOS Mach-O platform" in wrong.stderr and archive.read_bytes() == before
        write(source, "extern C fn from_object() -> i32; fn main() -> i32 { unsafe { return from_object(); } }\n")
        consumer_source = source
        if library_fixture == "manifest":
            consumer_source = package(work / "consumer", "executable", source.read_text(encoding="utf-8"))
        consumer_options = mac if library_fixture == "loose" else mac[:2]
        consumer = destination / "consumer"
        build("archive-consumer", consumer_source, consumer, *consumer_options, "--link-input", archive)
        before = consumer.read_bytes()
        wrong = build("ios-member", consumer_source, consumer, *consumer_options, "--link-input", archive, "--link-input", work / "libios.a", status=1)
        assert b"archive member 'ios.o" in wrong.stderr and consumer.read_bytes() == before

        foreign = linux if HOST != "x86_64-linux" else mac
        wrong = build("incompatible-driver", source, consumer, *foreign, cc="cc", status=1)
        assert b"zig cc" in wrong.stderr and consumer.read_bytes() == before
        self.run(name + "-reject-cross-run", (driver, "run", source, *foreign), work, 1, self.cc)
        self.run(name + "-reject-cross-test", (driver, "test", source, "--native-target", foreign[1]), work, 1, self.cc)
        self.run(name + "-reject-cache-conflict", (driver, "build", source, *foreign, "--cache-dir", cache), work, 1, self.cc)
        if name == "candidate":
            overlap = destination / "overlap"
            wrong = build("reject-cache-overlap", source, overlap, "--native-target", "aarch64-linux", "--cache-dir", overlap, status=1)
            assert b"cache directory and output path must not overlap" in wrong.stderr and not overlap.exists()
        before = obj.read_bytes()
        wrong = build("reject-output-alias", source, obj, *mac, "--link-input", obj, status=1)
        assert b"link input" in wrong.stderr and obj.read_bytes() == before
        write(source, "fn main() -> i32 { return 42; }\n")
        host = destination / ("host.exe" if os.name == "nt" else "host")
        build("host-zig", source, host, "--no-cache")
        self.run(name + "-host-exec", (host,), work, 42)
        before = host.read_bytes()
        wrong = build("wrong-host-kind", source, host, "--no-cache", cc=self.cc + " -shared", status=1)
        assert b"requested Executable kind" in wrong.stderr and host.read_bytes() == before
        if review_controls:
            self.review_controls(name, driver, runtime, work, destination, build)
        if os.name != "nt":
            fake = destination / "zig"
            host_elf = bytearray(32)
            host_elf[:8] = b"\x7fELF\x02\x01\x01\x00"
            host_elf[16] = 2
            host_elf[18] = 62
            wrong_image = destination / "wrong-image"
            wrong_image.write_bytes(host_elf)
            write(fake, f'''#!/bin/sh
set -eu
test "$1" = cc
while [ "$#" -gt 0 ]; do
    if [ "$1" = -o ]; then
        cp "{wrong_image}" "$2"
        exit
    fi
    shift
done
exit 1
''')
            fake.chmod(0o700)
            target = "aarch64-macos" if HOST == "aarch64-linux" else "aarch64-linux"
            wrong = build("wrong-link-image", source, host, "--native-target", target, "--no-cache", cc=f'"{fake}" cc', status=1)
            assert b"does not match native target" in wrong.stderr and host.read_bytes() == before


    def review_controls(self, name, driver, runtime, work, destination, build):
        target = "x86_64-linux"
        linux = ("--native-target", target)
        fixture = work / "ordered-c"
        manifest = package(fixture, "executable", "fn main() -> i32 { return 42; }\n")
        with manifest.open("a", encoding="utf-8") as out:
            out.write("""
[c.linux-x64]
include-dirs = ['src/target']
[c]
include-dirs = ['src/base']
sources = ['src/check.c']
language-standard = 'c17'
defines = { EMPTY = "" }
""")
        write(fixture / "src/base/order.h", "#define BASE 1\n")
        write(fixture / "src/target/order.h", "#define BASE 0\n")
        write(fixture / "src/check.c", """
#include <order.h>
#if BASE != 1 || __STDC_VERSION__ != 201710L
#error incorrect C include order or language standard
#endif
#ifndef EMPTY
#error expected EMPTY macro
#endif
#define STRINGIFY_INNER(value) #value
#define STRINGIFY(value) STRINGIFY_INNER(value)
_Static_assert(sizeof(STRINGIFY(EMPTY)) == 1, "expected empty macro replacement");
int reviewed_value(void) { return 42; }
""")
        build("ordered-c", manifest, destination / "ordered-c", *linux, "--linker", "auto")
        self.cache_collision(name, work, destination, build, target, hardlink=False)
        if name == "candidate":
            self.cache_collision(name, work, destination, build, target, hardlink=True)
            if os.name == "nt":
                self.cache_collision(name, work, destination, build, target, hardlink=True, uppercase=True)
        self.header_controls(name, work, destination, build, target)
        tuple_standard = package(work / "tuple-standard", "executable", "fn main() -> i32 { return 42; }\n")
        with tuple_standard.open("a", encoding="utf-8") as out:
            out.write("\n[c.linux-x64]\nlanguage-standard = 'c99'\n")
        build("reject-tuple-c-standard", tuple_standard, destination / "tuple-standard", *linux, status=1)
        inactive_standard = package(work / "inactive-standard", "executable", "fn main() -> i32 { return 42; }\n")
        with inactive_standard.open("a", encoding="utf-8") as out:
            out.write("\n[c.linux-arm64]\nlanguage-standard = 'c99'\n")
        build("reject-inactive-c-standard", inactive_standard, destination / "inactive-standard", *linux, status=1)

        shared = work / "shared/package.toml"
        if not shared.exists():
            shared = package(work / "shared", "shared-library", "export C fn marker() -> i32 { return 1; }\n")
        library = destination / "libmarker.so"
        before = library.read_bytes()
        missing = package(work / "missing", "shared-library", """
extern C fn missing_fn() -> i32;
export C fn marker() -> i32 { unsafe { return missing_fn(); } }
""")
        result = build("undefined-shared", missing, library, *linux, status=1)
        assert b"missing_fn" in result.stderr and library.read_bytes() == before
        assert elf_exports(library) == {b"marker"}

        dylib = destination / "libmarker.dylib"
        build("dylib-name", shared, dylib, "--native-target", "aarch64-macos")
        assert mach_id(dylib) == b"@loader_path/libmarker.dylib"
        if os.name == "nt":
            dll = destination / "final-marker.dll"
            build("dll-name", shared, dll)
            assert pe_exports(dll) == (b"final-marker.dll", {b"marker"})

        source = work / "target-guard.zeo"
        write(source, "fn main() -> i32 { return 42; }\n")
        generated = destination / "guard.c"
        matching = "aarch64-linux-gnu" if HOST != "aarch64-linux" else "x86_64-linux-gnu"
        wrong_arch = "x86_64-linux-gnu" if matching == "aarch64-linux-gnu" else "aarch64-linux-gnu"
        wrong_os = "aarch64-macos" if matching == "aarch64-linux-gnu" else "x86_64-windows-gnu"
        tuple_name = matching.removesuffix("-gnu")
        self.run(name + "-emit-guard", (driver, "emit-c", source, "-o", generated, "--native-target", tuple_name), work)
        support = ("-I", runtime / "compiler/src/native", "-I", runtime / "src/codegen/runtime") if runtime else ()
        compile_args = ("-c", generated, *support, "-o", destination / "guard.o")
        self.run(name + "-correct-guard", (self.zig, "cc", "-target", matching, *compile_args), work)
        for wrong in (wrong_arch, wrong_os):
            result = self.run(name + "-wrong-guard", (self.zig, "cc", "-target", wrong, *compile_args), work, 1)
            assert b"Zeo target" in result.stderr

        for macro in ("__ANDROID__", "_M_ARM64EC", "__arm64ec__"):
            result = self.run(name + "-wrong-abi-" + macro, (self.zig, "cc", "-target", matching,
                              f"-D{macro}=1", *compile_args), work, 1)
            assert b"Zeo target" in result.stderr

        if HOST in ("x86_64-windows", "aarch64-windows"):
            explicit = destination / "host-guard.c"
            self.run(name + "-emit-explicit-host", (driver, "emit-c", source, "-o", explicit, "--native-target", HOST), work)
            wrong_host = "aarch64-windows-gnu" if HOST == "x86_64-windows" else "x86_64-windows-gnu"
            result = self.run(name + "-explicit-host-wrong-arch", (self.zig, "cc", "-target", wrong_host,
                              "-c", explicit, *support, "-o", destination / "host-guard.o"), work, 1)
            assert b"Zeo target" in result.stderr

    def header_controls(self, name, work, destination, build, target):
        root = work / "c-header-closure"
        app = package(root / "app", "executable", "fn main() -> i32 { return 42; }\n")
        lib = package(root / "lib", "static-library", "export C fn marker() -> i32 { return 1; }\n")
        for manifest in (app, lib):
            write(manifest.parent / "src/native.c", '#include "wrapper.h"\nint support(void) { return C_VALUE; }\n')
            write(manifest.parent / "src/wrapper.h", "#include <leaf #$ value.h>\n")
            write(manifest.parent / "src/headers/leaf #$ value.h", "#define C_VALUE 42\n")
            with manifest.open("a", encoding="utf-8") as file:
                file.write("\n[c]\nsources = ['src/native.c']\ninclude-dirs = ['src/headers']\n")
        target_args = ("--native-target", target)
        cache = app.parent / "src/headers" / "compiler-cache"
        output = destination / "include-cache"
        for step in ("cold", "warm"):
            build(step + "-cache-under-include", app, output, *target_args, "--cache-dir", cache)
        if name != "candidate":
            return
        for manifest, artifact in ((app, "executable"), (lib, "archive")):
            header = manifest.parent / "src/headers/leaf #$ value.h"
            original = header.read_bytes()
            result = build("reject-" + artifact + "-header-output", manifest, header, *target_args, status=1)
            assert b"included header" in result.stderr and header.read_bytes() == original
            alias = destination / f"{artifact}-header-alias"
            os.link(header, alias)
            result = build("reject-" + artifact + "-header-alias", manifest, alias, *target_args, status=1)
            assert b"included header" in result.stderr and alias.read_bytes() == original
        self.missing_dependencies(work, destination, build, target)

    def missing_dependencies(self, work, destination, build, target):
        # A test C driver produces a valid existing fixture image but writes no depfile.
        fake = destination / "fake-dependencies"
        fake.mkdir()
        driver = fake / ("zig.exe" if os.name == "nt" else "zig")
        source = fake / "fake.c"
        write(source, r"""
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
    if (argc < 3 || strcmp(argv[1], "cc") != 0) return 1;
    for (int i = 3; i + 1 < argc; i++) {
        if (strcmp(argv[i], "-o") != 0) continue;
        FILE *in = fopen(argv[2], "rb");
        FILE *out = fopen(argv[i + 1], "wb");
        if (!in || !out) return 1;
        unsigned char buffer[1024];
        size_t count;
        while ((count = fread(buffer, 1, sizeof buffer, in)) != 0) {
            if (fwrite(buffer, 1, count, out) != count) return 1;
        }
        return ferror(in) || fclose(in) || fclose(out);
    }
    return 1;
}
""")
        self.run("compile-missing-dependency-driver", (self.zig, "cc", source, "-o", driver), work)
        fixture = destination / target
        input_source = fake / "app.zeo"
        write(input_source, "fn main() -> i32 { return 0; }\n")
        output = fake / "protected"
        original = b"prior output"
        output.write_bytes(original)
        result = build("reject-missing-dependencies", input_source, output, "--native-target", target,
                       "--no-cache", cc=f'"{driver}" cc "{fixture}"', status=1)
        assert b"dependency output" in result.stderr and output.read_bytes() == original

    def cache_collision(self, name, work, destination, build, target, hardlink, uppercase=False):
        suffix = "-upper-alias" if uppercase else "-alias" if hardlink else ""
        fixture = work / f"collision-{name}{suffix}"
        manifest = package(fixture, "executable", "fn main() -> i32 { return 42; }\n")
        cache = fixture / "src/cache"
        generated = cache / "generated" if target == HOST else cache / "targets" / target / "generated"
        collide = generated / ("ZEO_ENTRY.C" if uppercase else "zeo_entry.c")
        input_path = fixture / "src/original.c" if hardlink else collide
        original = "int reviewed_value(void) { return 123; }\n"
        write(input_path, original)
        if hardlink:
            collide.parent.mkdir(parents=True)
            os.link(input_path, collide)
        with manifest.open("a", encoding="utf-8") as out:
            out.write(f"\n[c]\nsources = ['{input_path.relative_to(fixture).as_posix()}']\n")
        output = destination / f"collision{suffix}" / "image"
        if name == "seed":
            output.parent.mkdir()
        before = {path.relative_to(cache) for path in cache.rglob("*")}
        build("cache-source-collision" + suffix, manifest, output, "--native-target", target,
              "--cache-dir", cache, status=0 if name == "seed" else 1)
        assert input_path.read_text(encoding="utf-8") == original
        if name == "candidate":
            assert not output.parent.exists()
            assert before == {path.relative_to(cache) for path in cache.rglob("*")}


def c_string(data, offset):
    return data[offset:data.index(0, offset)]


def elf_exports(path):
    data = path.read_bytes()
    start = struct.unpack_from("<Q", data, 40)[0]
    count = struct.unpack_from("<H", data, 60)[0]
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, start + index * 64) for index in range(count)]
    table = next(section for section in sections if section[1] == 11)
    strings = sections[table[6]][4]
    names = set()
    for entry in range(table[4], table[4] + table[5], 24):
        name, info, _, section = struct.unpack_from("<IBBH", data, entry)
        if name and section and info >> 4 != 0:
            names.add(c_string(data, strings + name))
    return names


def mach_id(path):
    data = path.read_bytes()
    offset = 32
    for _ in range(struct.unpack_from("<I", data, 16)[0]):
        command, size = struct.unpack_from("<II", data, offset)
        if command == 0xD:
            return c_string(data, offset + struct.unpack_from("<I", data, offset + 8)[0])
        offset += size
    raise AssertionError("missing LC_ID_DYLIB")


def pe_exports(path):
    data = path.read_bytes()
    pe = struct.unpack_from("<I", data, 60)[0]
    section_count = struct.unpack_from("<H", data, pe + 6)[0]
    option_size = struct.unpack_from("<H", data, pe + 20)[0]

    def offset(rva):
        for index in range(section_count):
            start = pe + 24 + option_size + index * 40 + 8
            _, address, size, raw = struct.unpack_from("<IIII", data, start)
            if address <= rva < address + size:
                return raw + rva - address
        raise AssertionError(f"unmapped RVA {rva}")

    export = offset(struct.unpack_from("<I", data, pe + 24 + 112)[0])
    name = c_string(data, offset(struct.unpack_from("<I", data, export + 12)[0]))
    count = struct.unpack_from("<I", data, export + 24)[0]
    table = offset(struct.unpack_from("<I", data, export + 32)[0])
    names = {c_string(data, offset(struct.unpack_from("<I", data, table + index * 4)[0])) for index in range(count)}
    return name, names


def package(root, kind, source):
    write(root / "src/fixture/main.zeo", source)
    manifest = root / "package.toml"
    write(
        manifest,
        f"""manifest-version = 1
[package]
name = 'fixture'
version = '0.1.0'
source-root = 'src'
[targets.fixture]
kind = '{kind}'
root-module = 'fixture'
""",
    )
    return manifest


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def verify_image(path, target):
    header = path.read_bytes()[:20]
    if target == "aarch64-macos":
        assert header[:8] == bytes.fromhex("cffaedfe0c000001")
        assert header[12:16] == b"\x02\x00\x00\x00"
    else:
        assert header[:7] == b"\x7fELF\x02\x01\x01"
        assert header[18] == (62 if target == "x86_64-linux" else 183)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--runtime-root", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--zig", default="zig")
    parser.add_argument("--library-fixture", choices=("loose", "manifest"), default="loose")
    parser.add_argument("--review-controls", action="store_true")
    args = parser.parse_args()
    zig = shutil.which(args.zig)
    if zig is None:
        parser.error(f"Zig is unavailable: {args.zig}")
    replay = Replay(args.out.resolve(), Path(zig).resolve())
    work = replay.out / "workspace"
    replay.prepare(work)
    replay.run("fixture-lock", (args.seed.resolve(), "lock", work / "app/package.toml"), work)
    for lane, executable, runtime in (
        ("seed", args.seed.resolve(), None),
        ("candidate", args.candidate.resolve(), args.runtime_root.resolve()),
    ):
        print(f"{lane}: sha256 {hashlib.sha256(executable.read_bytes()).hexdigest()}", flush=True)
        replay.lane(lane, executable, runtime, work, args.library_fixture, args.review_controls)
    print(f"Passed {replay.count} commands. Evidence: {replay.evidence}")


if __name__ == "__main__":
    main()
