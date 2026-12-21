"""Shared native compiler prerequisite workload and evidence recording."""

from hashlib import sha256
import json
import os
import subprocess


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

    def run(self, name, *argv, cwd, codes=(0,), env=None, timeout=300):
        print(name, flush=True)
        try:
            result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired as error:
            (self.directory / f"{name}.stdout").write_bytes(error.stdout or b"")
            (self.directory / f"{name}.stderr").write_bytes(error.stderr or b"")
            self.record(name, {"command": list(map(os.fspath, argv)), "cwd": str(cwd), "timeout": timeout})
            raise SystemExit(f"{name} timed out. See {self.directory}") from error
        (self.directory / f"{name}.stdout").write_bytes(result.stdout)
        (self.directory / f"{name}.stderr").write_bytes(result.stderr)
        self.record(name, {"command": list(map(os.fspath, argv)), "cwd": str(cwd), "exit": result.returncode})
        require(result.returncode in codes, f"{name} exited {result.returncode}. See {self.directory}")
        return result


def verify_workload(evidence, binary, output, *, env=None):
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
    env = dict(os.environ if env is None else env, ZEO_PROBE_PROFILE="checked")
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
