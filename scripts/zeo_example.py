"""Run a Zeo example with the checkout's compiler and native toolchain."""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tomllib

from fetch_vendor import clean


ROOT = Path(__file__).resolve().parent.parent
WINDOWS = os.name == "nt"
EXE = ".exe" if WINDOWS else ""


def run_native(command, cwd, env):
    if WINDOWS:
        wrapper = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                   ROOT / "scripts/with-msvc.ps1"]
    else:
        wrapper = ["sh", ROOT / "scripts/with-toolchain.sh"]
    subprocess.run([*wrapper, *command], cwd=cwd, env=env, check=True)


def zeo_binary(env):
    if override := env.get("ZEO_BIN"):
        return Path(override).resolve()
    target = ROOT / "target"
    for profile in ("debug", "release"):
        candidate = target / profile / f"zeo{EXE}"
        if candidate.is_file():
            return candidate
    subprocess.run(["cargo", "build", "--locked", "--bin", "zeo"], cwd=ROOT,
                   env={**env, "CARGO_TARGET_DIR": str(target)}, check=True)
    return target / "debug" / f"zeo{EXE}"


def example_environment(cwd, needs_clang):
    env = os.environ.copy()
    if WINDOWS:
        with (cwd / "package.toml").open("rb") as stream:
            package = tomllib.load(stream)
        clang = env.get("LIBCLANG_PATH", "").lower()
        if (needs_clang or "c" in package or "cpp" in package) and (not clang or "esp-clang" in clang):
            llvm = Path(env.get("ProgramFiles", r"C:\Program Files")) / "LLVM/bin"
            if (llvm / "libclang.dll").is_file():
                env["LIBCLANG_PATH"] = str(llvm)
    return env


def host_test(zeo, native, action, run_only):
    if action in (None, "check") and not run_only:
        zeo("fmt", "--check", "src")
        zeo("lint", "--deny-warnings", "--target", "packetlib")
        for target in ("packetlib", "packetlib_shared"):
            zeo("check", "package.toml", "--target", target)
    if action in (None, "test") and not run_only:
        zeo("test")

    hosts = ("host_c", "host_cpp", "host_c_shared")
    if action in (None, "build", "run") and not run_only:
        static = "build/packetlib.lib" if WINDOWS else "build/libpacketlib.a"
        shared = "build/packetlib_shared.dll" if WINDOWS else "build/libpacketlib_shared.so"
        zeo("build", "package.toml", "--target", "packetlib", "-o", static)
        zeo("build", "package.toml", "--target", "packetlib_shared", "-o", shared)

        for name in hosts:
            cpp = name == "host_cpp"
            dynamic = name == "host_c_shared"
            standard = "c++17" if cpp else "c11"
            source = "host/host_main.cpp" if cpp else "host/host_main.c"
            output = f"build/{name}{EXE}"
            if WINDOWS:
                library = "build/packetlib_shared.lib" if dynamic else static
                cpp_flags = ["/EHsc"] if cpp else []
                native("cl", "/nologo", f"/std:{standard}", *cpp_flags, "/W4", "/Iinclude",
                       f"/Fo:build/{name}.obj", source, library, f"/Fe:{output}")
            else:
                library = shared if dynamic else static
                link_flags = ["-Wl,-rpath,$ORIGIN"] if dynamic else []
                native("c++" if cpp else "cc", f"-std={standard}", "-Wall", "-Wextra",
                       "-Iinclude", source, library, *link_flags, "-o", output)

    if action in (None, "run"):
        for name in hosts:
            native(Path.cwd() / "build" / f"{name}{EXE}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libclang", action="store_true", help="configure libclang on Windows")
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("check", "test", "run", "build"):
        actions.add_parser(action).add_argument("--target", default="app")
    actions.add_parser("fmt")
    actions.add_parser("clean")
    host = actions.add_parser("host-test")
    host.add_argument("step", nargs="?", choices=("check", "test", "build", "run", "clean"))
    host.add_argument("--run-only", action="store_true", help="run already built host executables")
    for command in actions.choices.values():
        command.add_argument("--libclang", action="store_true", default=argparse.SUPPRESS,
                             help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.action == "host-test" and args.run_only and args.step not in (None, "run"):
        parser.error("--run-only can only be used with host-test or host-test run")

    cwd = Path.cwd()
    try:
        if args.action == "clean" or (args.action == "host-test" and args.step == "clean"):
            clean(cwd)
            return 0
        env = example_environment(cwd, args.libclang)

        def native(*command):
            run_native(command, cwd, env)

        if args.action == "host-test" and args.run_only:
            host_test(None, native, args.step, True)
            return 0
        binary = zeo_binary(env)

        def zeo(*command):
            native(binary, *command)

        if args.action == "host-test":
            host_test(zeo, native, args.step, False)
        elif args.action == "fmt":
            zeo("fmt", "src")
        else:
            zeo(args.action, "package.toml", "--target", args.target)
    except subprocess.CalledProcessError as error:
        return error.returncode
    except (OSError, ValueError) as error:
        print(f"zeo_example: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
