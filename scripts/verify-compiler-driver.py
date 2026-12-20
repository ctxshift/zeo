"""Compare the native Zeo development driver's source stage with the Rust seed."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess


JSON_FORMAT = "--diagnostic-format=json"
SPAN_FIELDS = ("byte_start", "byte_end", "line", "column", "end_line", "end_column")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def fingerprint(path):
    return sha256(path.read_bytes()).hexdigest()


def inventory(root):
    return {
        str(path.relative_to(root)): None if path.is_dir() else fingerprint(path)
        for path in root.rglob("*")
    }


class Run:
    def __init__(self, output, seed, driver):
        self.output = output
        self.inputs = output / "workspace"
        self.inputs.mkdir()
        self.evidence = output / "evidence"
        self.evidence.mkdir()
        self.seed = seed
        # Run a copy of just the native driver with an empty executable search path.
        # Neither the Rust reference nor any build artifact shares its directory.
        self.standalone = output / "standalone"
        self.standalone.mkdir()
        self.driver = self.standalone / driver.name
        shutil.copyfile(driver, self.driver)
        self.driver.chmod(0o755)
        empty_path = output / "empty-path"
        empty_path.mkdir()
        self.isolated_env = {"PATH": str(empty_path)}
        if os.name == "nt":
            self.isolated_env["SYSTEMROOT"] = os.environ["SYSTEMROOT"]
        self.commands = 0

    def command(self, name, program, *args, status, cwd=None):
        cwd = self.inputs if cwd is None else cwd
        argv = [str(program), *map(str, args)]
        env = self.isolated_env if program == self.driver else None
        result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=60)
        (self.evidence / f"{name}.stdout").write_bytes(result.stdout)
        (self.evidence / f"{name}.stderr").write_bytes(result.stderr)
        (self.evidence / f"{name}.json").write_text(
            json.dumps({"command": argv, "cwd": str(cwd), "exit": result.returncode}, indent=2)
            + "\n",
            encoding="utf-8",
        )
        self.commands += 1
        require(result.returncode == status, f"{name} exited {result.returncode}. See {self.evidence}")
        return result

    def rejection(self, name, program, *args, cwd=None):
        result = self.command(name, program, *args, JSON_FORMAT, status=1, cwd=cwd)
        require(not result.stdout, f"{name} wrote to stdout")
        [diagnostic] = json.loads(result.stderr)["diagnostics"]
        require(diagnostic["severity"] == "error", f"{name} did not report an error")
        return diagnostic

    def expect_error(self, name, args, message, *, cwd=None):
        diagnostic = self.rejection(name, self.driver, *args, cwd=cwd)
        require(diagnostic["code"] == "E9000", f"{name} used an unexpected code")
        require(diagnostic["message"] == message, f"{name} reported {diagnostic['message']!r}")
        require(diagnostic["primary"] is None, f"{name} unexpectedly has a source location")


def verify_loads(run, inputs):
    for index, (path, data) in enumerate(inputs.items()):
        if path == "invalid.zeo":
            continue
        result = run.command(f"load-{index}", run.driver, "source", path, status=0)
        require(result.stdout == data and not result.stderr, f"source bytes changed for {path}")

    for index, path in enumerate(("valid.zeo", "bom.zeo")):
        result = run.command(f"rust-valid-{index}", run.seed, "check", path, status=0)
        require(not result.stderr, f"Rust rejected source bytes from {path}")

    invalid = run.rejection("rust-invalid-encoding", run.seed, "check", "invalid.zeo")
    require(invalid["code"] == "E9000" and invalid["primary"] is None, "Rust invalid UTF-8 changed")
    for stage in ("source", "check"):
        run.expect_error(f"{stage}-invalid-encoding", (stage, "invalid.zeo"), invalid["message"])

    for index, path in enumerate(("missing.zeo", "absent/source.zeo")):
        reference = run.rejection(f"rust-missing-{index}", run.seed, "check", path)
        message = reference["message"]
        missing_codes = ("(os error 2)", "(os error 3)") if os.name == "nt" else ("(os error 2)",)
        require(
            reference["code"] == "E9000" and reference["primary"] is None
            and message.startswith(f"{path}:")
            and message.endswith(missing_codes),
            f"Rust did not report a missing source for {path}",
        )
        for stage in ("source", "check"):
            run.expect_error(f"{stage}-missing-{index}", (stage, path), f"{path}: source file not found")


def verify_locations(run):
    cases = (
        ("café dir/source.zeo", "E0301", (59, 63, 1, 56, 1, 60)),
        ("other dir/source.zeo", "E0301", (41, 45, 2, 27, 2, 31)),
        ("eof.zeo", "E0001", (20, 20, 2, 1, 2, 1)),
        ("empty.zeo", "E0001", (0, 0, 1, 1, 1, 1)),
    )
    for index, (path, code, expected) in enumerate(cases):
        reference = run.rejection(f"rust-span-{index}", run.seed, "check", path)
        location = reference["primary"]
        require(reference["code"] == code and location["path"].replace("\\", "/") == path, "Rust fixture changed")
        require(tuple(location[key] for key in SPAN_FIELDS) == expected, f"Rust coordinates changed for {path}")
        args = ("diagnostic", path, location["byte_start"], location["byte_end"])
        actual = run.rejection(f"zeo-span-{index}", run.driver, *args)
        require(
            actual["code"] == "EDEV" and actual["message"] == "requested source span",
            "unexpected diagnostic from the span stage",
        )
        require(actual["primary"] == {"path": path, **dict(zip(SPAN_FIELDS, expected))}, f"wrong range for {path}")
        human = run.command(f"zeo-human-{index}", run.driver, *args, status=1)
        expected_header = f"{path}:{location['line']}:{location['column']}: error: requested source span [EDEV]"
        require(human.stdout == b"" and human.stderr.decode().splitlines() == [expected_header],
                f"wrong human location for {path}")


def extended(path):
    spelling = str(path)
    if spelling.startswith("\\\\"):
        return "\\\\?\\UNC\\" + spelling[2:]
    return "\\\\?\\" + spelling


def utf16_units(path):
    return len(str(path).encode("utf-16-le")) // 2


def windows_fixtures(workspace, data):
    root = workspace / "long"
    files = {}
    # Keep each working directory below CreateProcessW's limit even when the
    # caller supplies just the filename and its resolved path exceeds MAX_PATH.
    for length, name in ((259, "input.zeo"), (260, "input.zeo"), (280, "b" * 18 + "café-🙂.zeo")):
        padding = length - utf16_units(root / name) - 1
        require(0 < padding <= 255, "choose a shorter --out directory for Windows path fixtures")
        path = root / ("a" * padding) / name
        require(utf16_units(path) == length, "incorrect Windows fixture path length")
        disk = Path(extended(path))
        disk.parent.mkdir(parents=True, exist_ok=True)
        disk.write_bytes(data)
        files[length] = path
    return files


def windows_boundary_fixtures(workspace, data):
    root = workspace / "boundary"
    normalized = {}
    for units in (257, 258, 259, 260):
        padding = units - utf16_units(root / "input.zeo") - 1
        require(0 < padding <= 255, "choose a shorter --out directory for Windows path fixtures")
        path = root / ("a" * padding) / "input.zeo"
        disk = Path(extended(path))
        disk.parent.mkdir(parents=True)
        disk.write_bytes(data)
        normalized[units] = path

    long = {}
    root = root / "wide"
    # Include input spellings up to the 4096-byte argument capacity and relative
    # inputs whose absolute paths exceed it. Wide characters separate the byte
    # boundary from the MAX_PATH boundary.
    longest_relative = len(str(workspace).encode()) + 1 + 4096
    for size in (4091, 4092, 4095, 4096, 4120, longest_relative):
        folder = root
        component = "漢" * 60
        while len(str(folder / component).encode()) + 6 < size:
            folder /= component
        name = "x" * (size - len(str(folder / ".zeo").encode())) + ".zeo"
        path = folder / name
        require(len(str(path).encode()) == size, "incorrect Windows fixture byte length")
        disk = Path(extended(path))
        disk.parent.mkdir(parents=True, exist_ok=True)
        disk.write_bytes(data)
        long[size] = path
    return normalized, long


def verify_windows_path(run, name, cwd, identity, data, span=(0, 2, 1, 1, 1, 3)):
    seed = run.command(f"{name}-rust", run.seed, "check", identity, cwd=cwd, status=0)
    require(not seed.stderr, f"Rust rejected {name}")
    result = run.command(f"{name}-source", run.driver, "source", identity, cwd=cwd, status=0)
    require(result.stdout == data and not result.stderr, f"{name} changed the source bytes")
    diagnostic = run.rejection(f"{name}-diagnostic", run.driver, "diagnostic", identity, *span[:2], cwd=cwd)
    require(
        diagnostic["code"] == "EDEV" and diagnostic["primary"] == {
            "path": identity, **dict(zip(SPAN_FIELDS, span)),
        },
        f"{name} changed the supplied path or diagnostic location",
    )


def verify_windows_missing(run, name, cwd, identity):
    seed = run.rejection(f"{name}-rust", run.seed, "check", identity, cwd=cwd)
    require(
        seed["code"] == "E9000" and seed["primary"] is None
        and seed["message"].startswith(f"{identity}:") and seed["message"].endswith(("(os error 2)", "(os error 3)")),
        f"Rust did not report a missing file for {name}",
    )
    for stage, span in (("source", ()), ("diagnostic", (0, 2))):
        run.expect_error(
            f"{name}-{stage}", (stage, identity, *span), f"{identity}: source file not found", cwd=cwd,
        )


def verify_windows_sharing(run, data):
    import ctypes
    from ctypes import wintypes

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    open_file = kernel.CreateFileW
    open_file.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                          wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE)
    open_file.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
    # Hold DELETE access as an editor preparing an atomic replacement might do.
    delete_access, share_all, open_existing = 0x10000, 7, 3
    handle = open_file(str(run.inputs / "valid.zeo"), delete_access, share_all, None, open_existing, 0, None)
    if handle == wintypes.HANDLE(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        verify_windows_path(run, "shared-delete", run.inputs, "valid.zeo", data)
    finally:
        if not kernel.CloseHandle(handle):
            raise ctypes.WinError(ctypes.get_last_error())


def verify_windows_paths(run, files, data):
    verify_windows_sharing(run, data)
    for length, path in files.items():
        cases = [
            ("absolute", run.inputs, str(path)),
            ("relative", run.inputs, str(path.relative_to(run.inputs))),
            ("extended", run.inputs, extended(path)),
        ]
        if length >= 260:
            cases.append(("short-relative", path.parent, path.name))
        if length == 280:
            identity = f"long/./{path.parent.name}/../{path.parent.name}/{path.name}"
            cases.append(("normalized-relative", run.inputs, identity))
        for kind, cwd, identity in cases:
            verify_windows_path(run, f"path-{length}-{kind}", cwd, identity, data)

    missing = files[280].with_name("absent-🙂.zeo")
    for kind, cwd, identity in (
        ("absolute", run.inputs, str(missing)),
        ("extended", run.inputs, extended(missing)),
        ("relative", missing.parent, missing.name),
    ):
        verify_windows_missing(run, f"path-missing-{kind}", cwd, identity)


def verify_windows_boundaries(run, normalized, long, data):
    for units, path in normalized.items():
        for kind, cwd, identity in (
            ("plain", path.parent, path.name),
            ("dot", path.parent, ".\\" + path.name),
            ("parent", path.parent, "unused\\..\\" + path.name),
            ("absolute-dot", run.inputs, f"{path.parent}\\.\\{path.name}"),
            ("duplicate", run.inputs, f"{path.parent}\\\\{path.name}"),
            ("relative-dot", run.inputs, ".\\" + str(path.relative_to(run.inputs))),
        ):
            verify_windows_path(run, f"normalize-{units}-{kind}", cwd, identity, data)

    for count in (130, 500, 1990):
        verify_windows_path(run, f"normalize-short-{count}", run.inputs, ".\\" * count + "valid.zeo", data)
    verify_windows_path(run, "normalize-short-parent", run.inputs, "unused\\..\\" * 70 + "valid.zeo", data)

    for size, path in long.items():
        span = (3, 15, 1, 4, 2, 1)
        verify_windows_path(run, f"wide-{size}-relative", run.inputs, str(path.relative_to(run.inputs)), data, span)
        if size <= 4096:
            verify_windows_path(run, f"wide-{size}-absolute", run.inputs, str(path), data, span)
        verbatim = extended(path)
        if len(verbatim.encode()) <= 4096:
            verify_windows_path(run, f"wide-{size}-extended", run.inputs, verbatim, data, span)

    missing = long[4092].with_name("m" + long[4092].name[1:])
    for kind, cwd, identity in (
        ("normalized", normalized[258].parent, ".\\missing.zeo"),
        ("wide-absolute", run.inputs, str(missing)),
        ("wide-relative", run.inputs, str(missing.relative_to(run.inputs))),
        ("wide-extended", run.inputs, extended(missing)),
    ):
        verify_windows_missing(run, f"boundary-missing-{kind}", cwd, identity)


def verify_rejections(run):
    for index, (start, end, message) in enumerate((
        (1, 0, "byte span must be ordered and within the source"),
        (0, 9999, "byte span must be ordered and within the source"),
        (7, 8, "byte span endpoints must lie on UTF-8 scalar boundaries"),
        ("-1", 0, "expected a nonnegative decimal byte offset"),
        ("999999999999999999999999999", 0, "expected a nonnegative decimal byte offset"),
    )):
        run.expect_error(f"bad-span-{index}", ("diagnostic", "valid.zeo", start, end), message)

    run.expect_error("empty-command", (), "expected a command (see --help)")
    run.expect_error("missing-argument", ("source",), "wrong number of arguments for command (see --help)")
    run.expect_error("extra-argument", ("source", "valid.zeo", "extra"), "wrong number of arguments for command (see --help)")
    run.expect_error("package", ("check", "package.toml"), "package.toml: only loose .zeo sources are supported")
    run.expect_error("directory", ("source", "directory.zeo"), "directory.zeo: source path must be a regular file")
    run.command("check-valid", run.driver, "check", "valid.zeo", status=0)
    eof = run.rejection("check-eof", run.driver, "check", "eof.zeo")
    require(eof["code"] == "E0001" and "expected" in eof["message"], "check did not report the parse error")
    for command in ("emit-c", "build", "run", "test", "fmt", "lint", "fetch", "verify"):
        args = (command, "valid.zeo", "-o", "must-not-publish")
        run.expect_error(f"unsupported-{command}", args, "command is unsupported in the development driver (see --help)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True, type=Path, help="independently reconstructed Rust seed")
    parser.add_argument("--driver", required=True, type=Path, help="native zeo-dev built from compiler/package.lock")
    parser.add_argument("--out", required=True, type=Path, help="new directory for receipts and isolated inputs")
    args = parser.parse_args()
    seed = args.seed.resolve(strict=True)
    driver = args.driver.resolve(strict=True)
    require(fingerprint(seed) != fingerprint(driver), "the driver must be distinct from the Rust seed")
    output = args.out.resolve()
    output.mkdir(parents=True)
    run = Run(output, seed, driver)

    inputs = {
        "valid.zeo": "// café 🙂\r\nfn main() -> i32 { return 0; }\r\n".encode(),
        "bom.zeo": b"\xef\xbb\xbffn main() -> i32 { return 0; }",
        "café dir/source.zeo": 'fn main() -> i32 { const name: Text = "café 🙂"; return true; }\r\n'.encode(),
        "other dir/source.zeo": "// café 🙂\r\nfn main() -> i32 { return true; }\r\n".encode(),
        "eof.zeo": b"fn main() -> i32 {\r\n",
        "empty.zeo": b"",
        "invalid.zeo": b"\xff",
    }
    for name, data in inputs.items():
        path = run.inputs / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    (run.inputs / "directory.zeo").mkdir()
    (run.inputs / "package.toml").write_bytes(b"manifest-version = 1\n")
    scan_root = Path(extended(run.inputs)) if os.name == "nt" else run.inputs
    windows_files = windows_fixtures(run.inputs, inputs["valid.zeo"]) if os.name == "nt" else {}
    if windows_files:
        normalized, long = windows_boundary_fixtures(run.inputs, inputs["valid.zeo"])
    before = inventory(scan_root)
    verify_loads(run, inputs)
    verify_locations(run)
    verify_rejections(run)
    if windows_files:
        verify_windows_paths(run, windows_files, inputs["valid.zeo"])
        verify_windows_boundaries(run, normalized, long, inputs["valid.zeo"])
    help_result = run.command("help", run.driver, "--help", status=0)
    require(b"Zeo compiler development driver" in help_result.stdout and not help_result.stderr, "unexpected help")
    require(inventory(scan_root) == before, "a driver or oracle command changed or published files")
    require(inventory(run.standalone) == {driver.name: fingerprint(driver)}, "standalone binary directory changed")
    summary = {"observations": run.commands, "seed_sha256": fingerprint(seed), "driver_sha256": fingerprint(driver)}
    (output / "report.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(f"{run.commands} driver and Rust observations passed. Evidence in {run.evidence}")


if __name__ == "__main__":
    main()
