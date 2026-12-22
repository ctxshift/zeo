"""Replay hosted Zig cross-build controls against the seed and compiled Zeo."""

import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import shutil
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

    def lane(self, name, driver, runtime, work, library_fixture):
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
        replay.lane(lane, executable, runtime, work, args.library_fixture)
    print(f"Passed {replay.count} commands. Evidence: {replay.evidence}")


if __name__ == "__main__":
    main()
