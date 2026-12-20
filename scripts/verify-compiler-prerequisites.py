"""Run the pinned Zeo compiler workload probes on the current native host."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
import shlex
import shutil
import subprocess
import urllib.request


FIXTURE = Path("tests/fixtures/compiler-prerequisites")
STDLIB = "https://github.com/ctxshift/zeo-stdlib"
STDLIB_COMMIT = "59df92b73078f87db49562b3c1d2c3d0cb1ee43c"
ARCHIVES = (
    ("zeo-std", "0.2.11", "9cc9a310c79bf79b70ec1ab40b5334b404a3dc6b130e38e50022aaa9698ff351"),
    ("zeo-core", "0.2.7", "4bc2a5af51f8ff9e250432a8b59246268a9a546015fb6bc668d51e7a5110d0e9"),
)
REJECTIONS = (
    ("missing_module", "E0204", "not found"),
    ("integer_width", "E0001", "outside u24 range"),
    ("incomplete_match", "E0302", "non-exhaustive match"),
    ("recursive_value", "E0001", "recursive value type has no finite layout"),
    ("borrowed_node", "E0302", "owner slots require a type without borrowed fields"),
    ("missing_cleanup", "E0302", "unreleased resource owner 'source'"),
    ("live_region", "E0302", "live borrow"),
)
SOURCE = "café+38+-3\n".encode()
EMITTED = b"int folded(void) { return 42; }\n"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


class Evidence:
    def __init__(self, directory):
        self.directory = directory
        self.directory.mkdir()

    def record(self, name, value):
        (self.directory / f"{name}.json").write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def run(self, name, *argv, cwd, codes=(0,), env=None):
        print(name, flush=True)
        try:
            result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=300)
        except subprocess.TimeoutExpired as error:
            (self.directory / f"{name}.stdout").write_bytes(error.stdout or b"")
            (self.directory / f"{name}.stderr").write_bytes(error.stderr or b"")
            self.record(name, {"command": list(map(os.fspath, argv)), "cwd": str(cwd), "timeout": 300})
            raise SystemExit(f"{name} timed out. See {self.directory}") from error
        (self.directory / f"{name}.stdout").write_bytes(result.stdout)
        (self.directory / f"{name}.stderr").write_bytes(result.stderr)
        self.record(name, {"command": list(map(os.fspath, argv)), "cwd": str(cwd), "exit": result.returncode})
        require(result.returncode in codes, f"{name} exited {result.returncode}. See {self.directory}")
        return result


def verify_archives(evidence, cwd):
    tags = [f"refs/tags/{name}-v{version}" for name, version, _ in ARCHIVES]
    result = evidence.run("stdlib-tags", "git", "ls-remote", STDLIB, *tags, cwd=cwd)
    refs = {tag: commit for commit, tag in map(str.split, result.stdout.decode().splitlines())}
    require(refs == dict.fromkeys(tags, STDLIB_COMMIT), "Std/Core source revision mismatch")
    receipts = []
    for name, version, expected in ARCHIVES:
        url = f"{STDLIB}/releases/download/{name}-v{version}/{name}-{version}.tar.gz"
        with urllib.request.urlopen(url, timeout=60) as response:
            archive = response.read(64 * 1024 * 1024 + 1)
        actual = sha256(archive).hexdigest()
        require(actual == expected, f"Archive SHA-256 mismatch for {name} {version}: {actual}")
        receipts.append({"url": url, "sha256": actual, "source_commit": STDLIB_COMMIT})
    evidence.record("archives", receipts)


def record_toolchain(evidence, root):
    evidence.run("source", "git", "rev-parse", "HEAD", "HEAD:Cargo.lock", "HEAD:editors/vscode/package-lock.json", cwd=root)
    evidence.run("rustc", "rustc", "-vV", cwd=root)
    evidence.run("cargo", "cargo", "-V", cwd=root)
    if os.name == "nt":
        evidence.run("c-compiler", "cl.exe", "/Bv", cwd=root, codes=(0, 2))
        evidence.run("linker", "link.exe", "/?", cwd=root, codes=(0, 1100))
        evidence.run("archiver", "lib.exe", "/?", cwd=root, codes=(0, 1100))
    else:
        evidence.run("c-compiler", *shlex.split(os.environ.get("CC") or "cc"), "-v", cwd=root)
        evidence.run("linker", "ld", "-v", cwd=root, codes=(0, 1))
        if platform.system() == "Darwin":
            evidence.run("sdk", "xcrun", "--show-sdk-version", cwd=root)
            evidence.run("archiver", "xcrun", "--find", "ar", cwd=root)
        else:
            evidence.run("sdk", "getconf", "GNU_LIBC_VERSION", cwd=root)
            evidence.run("archiver", "ar", "--version", cwd=root)


def verify_rejections(evidence, zeo, work):
    for name, code, message in REJECTIONS:
        path = Path("reject") / f"{name}.zeo"
        diagnostics = []
        for command in ("check", "emit-c", "build"):
            step = f"{command}-{name}"
            output = Path(step + (".exe" if os.name == "nt" else ".out"))
            args = ("-o", output) if command != "check" else ()
            result = evidence.run(step, zeo, command, path, *args, "--diagnostic-format=json", cwd=work, codes=(1,))
            require(result.stdout == b"", f"Unexpected stdout in {step}")
            [diagnostic] = json.loads(result.stderr)["diagnostics"]
            primary = diagnostic["primary"]
            require(
                diagnostic["severity"] == "error" and diagnostic["code"] == code
                and message in diagnostic["message"] and Path(primary["path"]).name == path.name,
                f"Unexpected diagnostic in {step}. See {evidence.directory}",
            )
            require(not (work / output).exists(), f"{step} published output")
            diagnostics.append(diagnostic)
        require(diagnostics[0] == diagnostics[1] == diagnostics[2], f"Diagnostic differs across CLI commands for {name}")


def verify_workload(evidence, binary, output):
    cases = (
        ("fold", SOURCE, "compile module", None),
        ("different-input", "café+-4\r\n".encode(), "compile module", None),
        ("syntax-error", b"7++35\n", "compile module", "invalid expression"),
        ("literal-range", b"2147483648\n", "compile module", "integer out of range"),
        ("fold-overflow", b"2147483647+1\n", "compile module", "integer out of range"),
        ("unknown-symbol", b"undefined+1\n", "compile module", "unknown symbol"),
        ("invalid-utf8", b"\xff+1\n", "compile module", "invalid source UTF-8"),
        ("missing-source", None, "compile module", "source file missing"),
        ("missing-assembler", SOURCE, "missing assembler", "child spawn"),
    )
    env = dict(os.environ, ZEO_PROBE_PROFILE="checked")
    env.pop("ZEO_PROBE_MISSING", None)
    for name, source, argument, error in cases:
        case = output / name
        source_dir = case / "source files"
        source_dir.mkdir(parents=True)
        if source is not None:
            (source_dir / "module.zeo").write_bytes(source)
        result = evidence.run(name, binary, argument, cwd=case, codes=(1,) if error else (0,), env=env)
        require(result.stdout == b"", f"Unexpected stdout in {name}")
        expected_stderr = (error + "\n").encode() if error else b""
        require(result.stderr.replace(b"\r\n", b"\n") == expected_stderr, f"Unexpected stderr in {name}")
        generated = case / "output"
        if error:
            require(not generated.exists(), f"Failed workload {name} left output behind")
        else:
            expected = EMITTED if name == "fold" else b"int folded(void) { return 3; }\n"
            require(sorted(p.name for p in generated.iterdir()) == ["module.c"], f"Unexpected files in {name}")
            require((generated / "module.c").read_bytes() == expected, f"Wrong C output in {name}")
            evidence.record(f"{name}-output", {"module.c": expected.decode(), "sha256": digest(generated / "module.c")})
    return len(cases)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--zeo", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="a new directory for work and evidence")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    zeo = args.zeo.resolve(strict=True)
    output = args.out.resolve()
    output.mkdir(parents=True)
    evidence = Evidence(output / "evidence")
    evidence.record("host", {
        "system": platform.system(), "machine": platform.machine(), "release": platform.release(),
        "compiler_sha256": digest(zeo),
        "sdk": {key: os.environ[key] for key in ("WindowsSDKVersion", "VCToolsVersion", "SDKROOT") if key in os.environ},
    })
    record_toolchain(evidence, root)
    verify_archives(evidence, root)
    work = output / "package"
    shutil.copytree(root / FIXTURE, work, ignore=shutil.ignore_patterns(".zeo-cache", ".zeo-packages", "build"))
    manifest = Path("package.toml")
    lock = work / "package.lock"
    before = digest(lock)
    evidence.run("build-info", zeo, "--build-info", cwd=work)
    packages = ("--package-cache", work / ".zeo-packages")
    evidence.run("fetch", zeo, "fetch", manifest, *packages, cwd=work)
    require(digest(lock) == before, "fetch changed package.lock")
    evidence.record("package-lock", {"sha256": before, "contents": lock.read_text(encoding="utf-8")})
    evidence.run("fmt", zeo, "fmt", manifest, "--check", cwd=work)
    evidence.run("check", zeo, "check", manifest, "--locked", *packages, cwd=work)
    tests = evidence.run("test", zeo, "test", manifest, "--locked", *packages, cwd=work)
    require(b"1 passed; 0 failed" in tests.stdout.splitlines(), "Unexpected Zeo test summary")
    binary = output / ("compiler probe.exe" if os.name == "nt" else "compiler probe")
    evidence.run(
        "build", zeo, "build", manifest, "--locked", *packages,
        "--profile", "iteration", "--runtime-checks", "on", "--linker", "system",
        "-o", binary, cwd=work,
    )
    workload_count = verify_workload(evidence, binary, output)
    verify_rejections(evidence, zeo, work)
    require(digest(lock) == before, "Qualification changed package.lock")
    print(f"PASS: 1 Zeo test, {workload_count} native workloads, {len(REJECTIONS) * 3} compiler rejections")


if __name__ == "__main__":
    main()
