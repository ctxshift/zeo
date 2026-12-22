"""Record a Rust reference and compare an independently supplied Zeo CLI."""

import argparse
from dataclasses import dataclass, replace
from hashlib import sha256
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import statistics
import subprocess
import time

import run as benchmark
import report_paths
from report_paths import path_pattern


ROOT = Path(__file__).resolve().parents[1]
MATRIX = 1
MANIFEST = "package.toml"
EXE = "app.exe" if os.name == "nt" else "app"
CHECKED = ("--runtime-checks", "on", "--float-mode", "strict")
NATIVE = (*CHECKED, "--linker", "system")
LOCKED = ("--locked", "--package-cache", "../packages")
ANSI = re.compile(rb"\x1b\[[0-9;]*m")
REJECTIONS = {
    "missing_module": "E0204",
    "integer_width": "E0001",
    "incomplete_match": "E0302",
    "recursive_value": "E0001",
    "borrowed_node": "E0302",
    "missing_cleanup": "E0302",
    "live_region": "E0302",
}


def save(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def report_bytes(value):
    return (report_paths.dumps(value) + "\n").encode("utf-8")


def save_report(path, value):
    path.write_bytes(report_bytes(value))


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON member {key!r}")
        result[key] = value
    return result


def parse_json(data):
    return json.loads(data, object_pairs_hook=unique_object)


def canonical_json(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def file_inventory_sha256(files):
    return sha256(canonical_json(files).encode("utf-8")).hexdigest()


def inventory(root, *, exclude=None, directories=False):
    if root.is_symlink():
        raise ValueError(f"Symlink in fixture or output: {root}")
    files = {}
    for path in sorted(root.rglob("*")):
        if exclude and path.is_relative_to(root / exclude):
            continue
        if path.is_symlink():
            raise ValueError(f"Symlink in fixture or output: {path}")
        if path.is_file():
            data = path.read_bytes()
            files[path.relative_to(root).as_posix()] = {"bytes": len(data), "sha256": sha256(data).hexdigest()}
        elif directories and path.is_dir():
            files[path.relative_to(root).as_posix() + "/"] = None
    return files


def copy_fixture(source, destination):
    shutil.copytree(source, destination, ignore=shutil.ignore_patterns(
        "build", ".zeo-cache", ".zeo-packages", "__pycache__",
    ), symlinks=True)
    return inventory(destination)


def prepare_fixtures(directory):
    directory.mkdir()
    sources = {
        "valid": "tests/fixtures/test_layout",
        "verification": "examples/verified-parity",
        "probe": "tests/fixtures/compiler-prerequisites",
    }
    for name, path in sources.items():
        copy_fixture(ROOT / path, directory / name)
    invalid = directory / "invalid"
    (invalid / "src/app").mkdir(parents=True)
    (invalid / MANIFEST).write_bytes(b'''manifest-version = 1
[package]
name = "invalid"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
''')
    (invalid / "src/app/main.zeo").write_bytes(
        '// café\r\nfn main() -> i32 { return "é"; }\r\n'.encode("utf-8"),
    )
    runtime = directory / "runtime"
    runtime.mkdir()
    (runtime / "trap.zeo").write_bytes(
        b"fn divide(x: i32) -> i32 {\n    return 42 / x;\n}\n"
        b"fn main() -> i32 { return 84 / divide(0); }\n",
    )
    return {path.name: inventory(path) for path in sorted(directory.iterdir())}


def compiler_peak_bytes(process):
    from ctypes import POINTER, Structure, WinDLL, byref, c_size_t, sizeof
    from ctypes.wintypes import BOOL, DWORD, HANDLE

    class Counters(Structure):
        _fields_ = [("cb", DWORD), ("faults", DWORD), ("peak_working_set", c_size_t),
                    ("remaining_counters", c_size_t * 7)]

    counters = Counters(cb=sizeof(Counters))
    query = WinDLL("psapi", use_last_error=True).GetProcessMemoryInfo
    query.argtypes = [HANDLE, POINTER(Counters), DWORD]
    query.restype = BOOL
    return counters.peak_working_set if query(int(process._handle), byref(counters), counters.cb) else None


def wait(process, timeout, measure):
    if not measure or os.name == "nt":
        process.wait(timeout=timeout)
        return compiler_peak_bytes(process) if measure else None
    deadline = time.monotonic() + timeout
    while True:
        pid, status, usage = os.wait4(process.pid, os.WNOHANG)
        if pid:
            process.returncode = os.waitstatus_to_exitcode(status)
            return usage.ru_maxrss * (1 if platform.system() == "Darwin" else 1024)
        if time.monotonic() >= deadline:
            raise subprocess.TimeoutExpired(process.args, timeout)
        time.sleep(0.001)


def capture(command, cwd, receipt, timeout, measure=False, env=None):
    receipt.mkdir(parents=True)
    with (receipt / "stdout").open("wb") as out, (receipt / "stderr").open("wb") as err:
        start = time.perf_counter()
        result = {"command": list(map(str, command)), "cwd": str(cwd), "exit": None}
        try:
            with subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                  stdout=out, stderr=err, start_new_session=os.name != "nt") as process:
                result["launch_seconds"] = time.perf_counter() - start
                try:
                    peak = wait(process, timeout, measure)
                except subprocess.TimeoutExpired:
                    if os.name == "nt":
                        subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                                       capture_output=True, check=False, timeout=15)
                        process.kill()
                    else:
                        os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                    result["timeout_seconds"] = timeout
                else:
                    result["exit"] = process.returncode
                    if measure:
                        result["compiler_peak_bytes"] = peak
        except OSError as error:
            result["launch_error"] = str(error)
        result["wall_seconds"] = time.perf_counter() - start
    save(receipt / "command.json", result)
    return result, (receipt / "stdout").read_bytes(), (receipt / "stderr").read_bytes()


def map_paths(text, paths):
    for path, label in paths:
        pattern = path_pattern(path)
        if os.name == "nt":
            # Windows canonicalized diagnostic paths may carry the verbatim prefix.
            pattern = re.compile(r"(?:\\\\\?\\)?" + pattern.pattern, pattern.flags)
        text = pattern.sub(label, text)
    return text


def normalize(data, paths):
    # Only presentation differences in compiler streams and designated trap stderr.
    # surrogateescape allows comparison without losing malformed bytes.
    text = ANSI.sub(b"", data).replace(b"\r\n", b"\n").decode("utf-8", "surrogateescape")
    return map_paths(text, paths)


def normalize_stdout(data, paths, stream):
    text = normalize(data, paths)
    if stream == "test-list":
        # Test listings end in a known fixture location, with line/column.
        pattern = r"(?m)(?<=\()(<fixture:[^>\n]+>[\\/][^\n]*?)(:\d+:\d+\)$)"
        return re.sub(pattern, lambda match: match[1].replace("\\", "/") + match[2], text)
    if stream == "verification-export":
        # Export reports publish this relative path under the requested output.
        pattern = r"(?m)^(exported \(unchecked\): )(\.\.[\\/]outputs[\\/]verify-[\w-]+[\\/]proof[\\/]report\.json)$"
        return re.sub(pattern, lambda match: match[1] + match[2].replace("\\", "/"), text)
    return text


def diagnostic_value(value, paths, field=None):
    if isinstance(value, dict):
        return {key: diagnostic_value(item, paths, key) for key, item in value.items()}
    if isinstance(value, list):
        return [diagnostic_value(item, paths, field) for item in value]
    if isinstance(value, str):
        if field == "path":
            value = map_paths(value, paths)
            if os.name == "nt":
                value = value.replace("\\", "/")
        elif field in ("message", "label", "notes"):
            value = map_paths(value, paths)
    return value


@dataclass(frozen=True)
class Observation:
    exit: int | None
    stdout: bytes | str
    stderr: bytes | str | dict
    files: dict
    proof_payload: dict | None = None


def observe(result, stdout, stderr, files, paths=(), stream="compiler"):
    if stream == "program":
        return Observation(result["exit"], stdout, stderr, files)
    if stream == "trap":
        text = normalize(stderr, paths)
        if os.name == "nt":
            text = re.sub(r"(?m)^  at .+$", lambda match: match[0].replace("\\", "/"), text)
        return Observation(result["exit"], stdout, text, files)
    diagnostics = parse_json(stderr) if stream == "diagnostic" and stderr.strip() else None
    if diagnostics is not None and (not isinstance(diagnostics, dict)
                                    or not isinstance(diagnostics.get("diagnostics"), list)
                                    or any(not isinstance(item, dict) for item in diagnostics["diagnostics"])):
        raise ValueError("expected a JSON diagnostics object containing records")
    err = diagnostic_value(diagnostics, paths) if diagnostics is not None else normalize(stderr, paths)
    return Observation(result["exit"], normalize_stdout(stdout, paths, stream), err, files)


def differences(reference, candidate, compare_files=True):
    fields = [name for name in ("exit", "stdout", "stderr")
              if getattr(reference, name) != getattr(candidate, name)]
    # JSON numbers, booleans and floats have different serialized types.
    if isinstance(reference.stderr, dict) and isinstance(candidate.stderr, dict):
        if "stderr" not in fields and canonical_json(reference.stderr) != canonical_json(candidate.stderr):
            fields.append("stderr")
    if compare_files and reference.files != candidate.files:
        fields.append("files")
    return fields


def proof_payload(output, files, compiler_sha256):
    manifest_name, report_name = "proof/manifest.json", "proof/report.json"
    raw_manifest = (output / manifest_name).read_bytes()
    manifest = parse_json(raw_manifest)
    report = parse_json((output / report_name).read_bytes())
    if (manifest.get("zeo_executable_sha256") != compiler_sha256
            or canonical_json(report.get("inputs")) != canonical_json(manifest) or report.get("state") != "exported"
            or report.get("manifest_sha256") != sha256(raw_manifest).hexdigest()):
        raise ValueError("verification export provenance does not match the manifest or executable")
    # These fields identify the actual exporter, with the raw values retained
    # and compared on repeat. Compare all other metadata across compilers.
    manifest.pop("zeo_executable_sha256")
    report["inputs"] = manifest
    report.pop("manifest_sha256")
    return {**files, manifest_name: canonical_json(manifest), report_name: canonical_json(report)}


@dataclass(frozen=True)
class Step:
    name: str
    fixture: str
    args: tuple
    exit: int = 0
    stream: str = "compiler"
    artifact: str | None = None
    expected: bytes | str | None = None


def corpus():
    yield Step("valid-check", "valid", ("check", MANIFEST, "--target", "app"))
    yield Step("valid-tests", "valid", ("test", MANIFEST, "--list"), stream="test-list")
    yield Step("valid-emit", "valid", ("emit-c", MANIFEST, "--target", "app", *CHECKED), artifact="c")
    for profile in ("debug", "iteration", "shipping"):
        yield Step(f"valid-{profile}", "valid", ("build", MANIFEST, "--target", "app", "--profile", profile, *NATIVE), artifact="native")
        yield Step(f"trap-{profile}", "runtime", ("build", "trap.zeo", "--profile", profile, *NATIVE), artifact="native")
    yield Step("valid-unchecked", "valid", ("build", MANIFEST, "--target", "app", "--profile", "iteration",
                                         "--runtime-checks", "off", "--float-mode", "strict", "--linker", "system"), artifact="native")
    for command in ("check", "emit-c", "build"):
        artifact = {"emit-c": "c", "build": "native"}.get(command)
        yield Step(f"invalid-{command}", "invalid", (command, MANIFEST, "--diagnostic-format=json"), 1, "diagnostic", artifact, "E0301")
        for name, code in REJECTIONS.items():
            yield Step(f"{name}-{command}", "probe", (command, f"reject/{name}.zeo", "--diagnostic-format=json"),
                       1, "diagnostic", artifact, code)
    for name, options in (("laws", ()), ("contracts", ("--contracts", "--total"))):
        yield Step(f"verify-{name}", "verification", ("verify", "export", MANIFEST, *options),
                   stream="verification-export", artifact="proof")
    yield Step("verify-tests", "verification", ("test", MANIFEST), expected=b"3 passed; 0 failed")
    yield Step("probe-check", "probe", ("check", MANIFEST, "--target", "probe", *LOCKED))
    yield Step("probe-tests", "probe", ("test", MANIFEST, *LOCKED), expected=b"1 passed; 0 failed")
    yield Step("probe-emit", "probe", ("emit-c", MANIFEST, "--target", "probe", *LOCKED, *CHECKED), artifact="c")
    yield Step("probe-build", "probe", ("build", MANIFEST, "--target", "probe", *LOCKED, "--profile", "iteration", *NATIVE), artifact="native")


def program(binary, cwd, receipt, timeout, paths, name, probe=False, trap=False, profile="", folded=42, env=None):
    cwd.mkdir(parents=True)
    args = ()
    if probe:
        sources = cwd / "source files"
        sources.mkdir()
        source = {"fold": "café+38+-3\n".encode(), "missing-assembler": "café+38+-3\n".encode(),
                  "unknown-symbol": b"undefined+1\n"}.get(name)
        if source is not None:
            (sources / "module.zeo").write_bytes(source)
        args = ("missing assembler" if name == "missing-assembler" else "compile module",)
        env = dict(os.environ if env is None else env, ZEO_PROBE_PROFILE="checked")
        env.pop("ZEO_PROBE_MISSING", None)
    inputs = inventory(cwd)
    result, stdout, stderr = capture((binary, *args), cwd, receipt, timeout, env=env)
    files = inventory(cwd / "output" if probe else cwd)
    value = observe(result, stdout, stderr, files, paths, "trap" if trap else "program")
    if trap:
        lines = value.stderr.splitlines()
        expected = value.exit == 101 and value.stdout == b"" and lines[:1] == ["Zeo panic: division by zero"]
        if profile == "debug":
            expected = expected and len(lines) == 2 and lines[1].startswith("  at ") and lines[1].endswith("trap.zeo:2")
        else:
            expected = expected and len(lines) == 1
    elif probe and name != "fold":
        message = {"unknown-symbol": b"unknown symbol", "missing-assembler": b"child spawn",
                   "missing-source": b"source file missing"}[name]
        expected = value.exit == 1 and stdout == b"" and stderr.replace(b"\r\n", b"\n") == message + b"\n" and not (cwd / "output").exists()
    else:
        expected = value.exit == 0 and stdout == stderr == b""
        if probe:
            generated = f"int folded(void) {{ return {folded}; }}\n".encode()
            expected = expected and list(files) == ["module.c"] and (cwd / "output/module.c").read_bytes() == generated
    save(receipt / "files.json", files)
    return value, expected and (not probe or inventory(cwd, exclude="output") == inputs)


def run_corpus(compiler, directory, fixtures, inputs, packages, timeout, *, env=None, adapt_args=None,
               extra_paths=()):
    directory.mkdir()
    dependency_input = inventory(packages)
    shutil.copytree(packages, directory / "packages", symlinks=True)
    if inventory(directory / "packages") != dependency_input:
        raise ValueError("Locked package inputs changed before execution")
    for fixture, hashes in inputs.items():
        if copy_fixture(fixtures / fixture, directory / fixture) != hashes:
            raise ValueError(f"Fixture bytes changed before execution: {fixture}")
    results, failures, artifact_kinds = {}, [], {}
    immutable = {directory / fixture: (hashes, None) for fixture, hashes in inputs.items()}
    immutable.update({fixtures / fixture: (hashes, None) for fixture, hashes in inputs.items()})
    immutable.update({root: (dependency_input, None) for root in (packages, directory / "packages")})
    publications = {}
    expected_children = {directory / "outputs": set(), directory / "runtime-cases": set()}
    compiler_sha256 = benchmark.digest(compiler)
    paths = [(directory / fixture, f"<fixture:{fixture}>") for fixture in inputs]
    paths.extend([(directory / "packages", "<packages>"), (directory / "outputs", "<outputs>")])
    paths.extend(extra_paths)
    for step in corpus():
        workspace = directory / step.fixture
        is_test = step.args[0] == "test"
        step_paths = paths
        if is_test:
            # `zeo test` owns build/tests in its package copy. Keep this away
            # from the other commands so failed builds cannot hide output there.
            test_workspace = directory / step.name
            copy_fixture(workspace, test_workspace)
            workspace = test_workspace
            immutable[workspace] = (inputs[step.fixture], "build/tests")
            step_paths = [(workspace, f"<fixture:{step.fixture}>"), *paths]
        output = directory / "outputs" / step.name
        output.mkdir(parents=True)
        expected_children[output.parent].add(output.name)
        args = list(step.args)
        if step.args[0] in ("build", "emit-c"):
            args.extend(("--cache-dir", f"../cache/{step.name}"))
        if step.artifact:
            destination = {"c": "unit.c", "native": EXE, "proof": "proof"}[step.artifact]
            position = len(args) if step.artifact == "proof" else 2
            args[position:position] = ("-o", f"../outputs/{step.name}/{destination}")
        if adapt_args is not None:
            args = adapt_args(args, output)
        receipt = directory / "evidence" / step.name
        result, stdout, stderr = capture((compiler, *args), workspace, receipt, timeout, env=env)
        files = inventory(output)
        publications[output] = inventory(output, directories=True)
        if is_test:
            test_images = workspace / "build/tests"
            publications[test_images] = inventory(test_images, directories=True) if test_images.is_dir() else None
        save(receipt / "files.json", files)
        try:
            observation = observe(result, stdout, stderr, files, step_paths, step.stream)
        except (ValueError, UnicodeError) as error:
            failures.append(f"{step.name}: invalid structured diagnostics ({error})")
            observation = observe(result, stdout, stderr, files, step_paths)
        artifact_kinds[step.name] = step.artifact
        diagnostic = observation.stderr if isinstance(observation.stderr, dict) else {}
        expected = result["exit"] == step.exit
        if step.stream == "diagnostic":
            expected = expected and any(d.get("code") == step.expected and d.get("severity") == "error"
                                        and isinstance(d.get("primary"), dict)
                                        for d in diagnostic.get("diagnostics", []))
            if step.fixture == "invalid" and expected:
                entries = diagnostic["diagnostics"]
                expected = len(entries) == 1 and bool(entries[0].get("related")) and (
                    entries[0]["primary"].get("byte_start"), entries[0]["primary"].get("byte_end")
                ) == (36, 40)
        elif isinstance(step.expected, bytes):
            expected = expected and step.expected in stdout.splitlines()
        if step.exit:
            expected = expected and not any(output.iterdir()) and stdout == b""
        elif step.artifact == "native":
            expected = expected and (output / destination).is_file()
        elif step.artifact == "c":
            expected = expected and any(path.endswith(".c") for path in files)
        elif step.artifact == "proof":
            expected = expected and "proof/manifest.json" in files and "proof/report.json" in files
            if expected:
                try:
                    observation = replace(observation, proof_payload=proof_payload(output, files, compiler_sha256))
                except (ValueError, AttributeError) as error:
                    failures.append(f"{step.name}: {error}")
                    expected = False
        results[step.name] = observation
        if not expected:
            failures.append(f"{step.name}: expected status, diagnostic or artifact missing; see {receipt.name}")
        test_output = "build/tests" if is_test else None
        if inventory(workspace, exclude=test_output) != inputs[step.fixture]:
            raise ValueError(f"{step.name}: compiler changed the fixture tree")
        if not expected or step.artifact != "native" or step.exit:
            continue
        probe = step.fixture == "probe"
        cases = ("fold", "unknown-symbol", "missing-source", "missing-assembler") if probe else ("run",)
        for case in cases:
            name = f"{step.name}-{case}"
            runtime = directory / "runtime-cases" / name
            value, expected = program(output / EXE, runtime, directory / "evidence" / name, timeout,
                                      paths, name=case, probe=probe, trap=step.fixture == "runtime",
                                      profile=step.name.removeprefix("trap-"), env=env)
            results[name] = value
            artifact_kinds[name] = None
            expected_children[runtime.parent].add(name)
            publications[runtime] = inventory(runtime, directories=True)
            if not expected:
                failures.append(f"{name}: runtime oracle failed")
    for root, (expected, exclude) in immutable.items():
        if not root.is_dir() or inventory(root, exclude=exclude) != expected:
            failures.append(f"{root}: immutable inputs changed before lane completion")
    for root, expected in publications.items():
        actual = inventory(root, directories=True) if root.is_dir() else None
        if actual != expected or root.is_symlink() or (root.exists() and not root.is_dir()):
            failures.append(f"{root}: publication changed after its receipt")
    for root, names in expected_children.items():
        actual = {path.name for path in root.iterdir()} if root.is_dir() else set()
        if actual != names:
            failures.append(f"{root}: unexpected or missing publication directories")
    return results, failures, artifact_kinds


def replay(compiler, output, name, fixtures, inputs, packages, timeout):
    # The verification manifest hashes resolved absolute package paths. Reuse
    # the logical location with fresh inputs and caches so those digests still
    # participate in exact comparison. Archive each completed lane separately.
    active = output / "active"
    try:
        return run_corpus(compiler, active, fixtures, inputs, packages, timeout)
    finally:
        if active.is_dir():
            active.rename(output / name)


def compare(reference, other, kinds, *, cross_implementation=False):
    mismatches, c_differences = {}, []
    for name in sorted(reference.keys() | other.keys()):
        if name not in reference or name not in other:
            mismatches[name] = ["missing observation"]
            continue
        kind = kinds[name]
        left, right = reference[name], other[name]
        if cross_implementation and kind == "proof" and left.proof_payload is not None and right.proof_payload is not None:
            left = replace(left, files=left.proof_payload)
            right = replace(right, files=right.proof_payload)
        fields = differences(left, right, compare_files=(kind != "native"))
        if kind == "native" and left.files.keys() != right.files.keys():
            fields.append("files")
        if kind == "c" and "files" in fields:
            c_differences.append(name)
        if fields:
            mismatches[name] = fields
    return {"mismatches": mismatches, "c_layout_differences": c_differences}


def nonnegative_seconds(value):
    return (type(value) is int or type(value) is float and math.isfinite(value)) and value >= 0


def measured_timings(stderr, receipt):
    lines = (line.lstrip(b" \t\r") for line in stderr.splitlines())
    events = [parse_json(line) for line in lines if line.startswith(b"{")]
    timings = [event for event in events if event.get("kind") == "zeo.timings.v1"]
    if len(timings) == 1:
        event = timings[0]
        total = event.get("total_seconds")
        phases = event.get("phases_seconds")
        if (event.get("success") is True and nonnegative_seconds(total) and total > 0
                and isinstance(phases, dict) and all(map(nonnegative_seconds, phases.values()))
                and any(phases.values())):
            return timings
    raise ValueError(f"{receipt}: missing or invalid successful build timing evidence")


def validate_measurement_outputs(directory, records):
    samples = directory / "samples.json"
    if samples.is_symlink() or not samples.is_file() or samples.read_bytes() != report_bytes(records):
        raise ValueError(f"{directory}: retained sample records differ from the measured builds")
    for record in records:
        index, case = record["sample"], record["case"]
        receipt = directory / f"sample-{index}-{case}"
        image = (receipt if case == "clean" else directory) / f"sample-{index}-{EXE}"
        if (image.is_symlink() or not image.is_file()
                or image.stat().st_size != record["executable_bytes"]
                or benchmark.digest(image) != record["executable_sha256"]):
            raise ValueError(f"{receipt}: retained executable differs from the measured image")
        if inventory(receipt / "runtime/output") != record["runtime_output"]:
            raise ValueError(f"{receipt}: retained C output differs from the verified result")


def measure_probe(compiler, directory, fixture, packages, samples, timeout, *, retained=None):
    records = []
    directory.mkdir()
    shutil.copytree(packages, directory / "packages", symlinks=True)
    dependency_input = inventory(directory / "packages")
    for index in range(1, samples + 1):
        workspace = directory / f"sample-{index}"
        copy_fixture(fixture, workspace)
        source = workspace / "src/expression/tree.zeo"
        image = directory / f"sample-{index}-{EXE}"
        command = (compiler, "build", MANIFEST, "-o", f"../{image.name}", "--target", "probe", *LOCKED, *NATIVE,
                   "--profile", "iteration", "--explain", "--timings", "--cache-dir",
                   f"../cache-{index}")
        for case in ("clean", "private-edit"):
            if case == "private-edit":
                original = source.read_bytes()
                before = 'core.map.insert(&mut symbols, "café", 7)'.encode()
                if original.count(before) != 1:
                    raise ValueError("Probe edit anchor no longer matches")
                source.write_bytes(original.replace(before, before.replace(b", 7)", b", 8)")))
                # Preserve the primed cache and output path, but require this
                # invocation to publish an image before it can be run.
                image.rename(directory / f"sample-{index}-clean" / image.name)
            inputs = inventory(workspace)
            receipt = directory / f"sample-{index}-{case}"
            if os.path.lexists(image):
                raise ValueError(f"{receipt}: preexisting executable at build destination")
            result, _, stderr = capture(command, workspace, receipt, timeout, measure=True)
            if result["exit"] != 0:
                raise ValueError(f"{receipt}: measured build failed")
            if not image.is_file() or image.is_symlink():
                raise ValueError(f"{receipt}: measured build did not publish a fresh executable")
            timings = measured_timings(stderr, receipt)
            if inventory(workspace) != inputs:
                raise ValueError(f"{receipt}: measured build changed its inputs")
            folded = 42 if case == "clean" else 43
            executable_bytes = image.stat().st_size
            executable_digest = benchmark.digest(image)
            runtime, passed = program(image, receipt / "runtime", receipt / "run", timeout, (), "fold", probe=True,
                                      folded=folded)
            if not passed:
                raise ValueError(f"{receipt}: measured binary failed its runtime oracle")
            records.append({**result, "sample": index, "case": case, "inputs": inputs,
                            "executable_bytes": executable_bytes, "executable_sha256": executable_digest,
                            "phase_timings": timings, "evidence": str(receipt), "runtime_output": runtime.files})
            save_report(directory / "samples.json", records)
    if inventory(directory / "packages") != dependency_input:
        raise ValueError(f"{directory.name}: measured compiler changed locked package inputs")
    validate_measurement_outputs(directory, records)
    if retained is not None:
        retained[directory] = records
    summary = {}
    for case in ("clean", "private-edit"):
        rows = [record for record in records if record["case"] == case]
        summary[case] = {}
        for metric in ("wall_seconds", "compiler_peak_bytes", "executable_bytes"):
            values = [row[metric] for row in rows if row[metric] is not None]
            summary[case][metric] = {"median": statistics.median(values), "max": max(values)} if values else None
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True, type=Path, help="operator-supplied Rust reference executable")
    parser.add_argument("--seed-source-revision", help="operator-declared Git source revision for --seed")
    parser.add_argument("--candidate", type=Path, help="prebuilt candidate from an independent source")
    parser.add_argument("--output", required=True, type=Path, help="new evidence directory")
    parser.add_argument("--package-cache", type=Path, help="offline, already hydrated Std/Core package cache")
    parser.add_argument("--strict-c", action="store_true", help="accepted for compatibility; C byte agreement is required")
    parser.add_argument("--samples", type=int, default=0, help="clean/private-edit benchmark pairs per compiler (0 skips timing)")
    parser.add_argument("--notes", help="operator load, disk and power notes, required for measurements")
    parser.add_argument("--timeout", type=float, default=300, help="per-command timeout in seconds")
    args = parser.parse_args()
    if args.seed_source_revision is not None and not re.fullmatch(r"[0-9a-fA-F]{40}", args.seed_source_revision):
        parser.error("--seed-source-revision requires a full Git commit ID")
    if args.samples < 0 or not math.isfinite(args.timeout) or args.timeout <= 0 or (args.samples and not (args.notes or "").strip()):
        parser.error("samples must be nonnegative, timeout positive, and measurements need operator notes")
    seed = args.seed.resolve(strict=True)
    candidate = args.candidate.resolve(strict=True) if args.candidate else None
    output = args.output.resolve()
    try:
        output.mkdir(parents=True)
    except OSError as error:
        parser.error(f"could not create a new output directory: {error}")
    compilers = {"rust": seed}
    if candidate:
        compilers["candidate"] = candidate
    hashes = {name: benchmark.digest(binary) for name, binary in compilers.items()}
    report = {"matrix": MATRIX, "seed_source": {"operator_declared_revision": args.seed_source_revision},
              "compiler_sha256": hashes,
              "mode": ("reference" if not candidate else "seed-replay" if hashes["rust"] == hashes["candidate"]
                       else "candidate-comparison"), "strict_c": True,
              "scope": "compiler prerequisite probe; no self-hosted compiler build or bootstrap gate",
              "failures": {}, "comparisons": {}, "measurements": {}, "c_inventory_sha256": {}}
    try:
        fixtures = output / "fixtures"
        inputs = prepare_fixtures(fixtures)
        report["inputs"] = inputs
        packages = output / "packages"
        if args.package_cache:
            shutil.copytree(args.package_cache.resolve(strict=True), packages, symlinks=True)
        else:
            workspace = output / "hydrate"
            copy_fixture(fixtures / "probe", workspace)
            result, _, _ = capture((seed, "fetch", MANIFEST, "--package-cache", packages), workspace,
                                   output / "fetch", args.timeout)
            if result["exit"] != 0 or inventory(workspace) != inputs["probe"]:
                raise ValueError("Package hydration failed or changed locked inputs; see fetch evidence")
        report["package_inputs"] = inventory(packages)
        for name, binary in compilers.items():
            info, _, _ = capture((binary, "--build-info"), output, output / f"{name}-info", args.timeout)
            if info["exit"] != 0:
                raise ValueError(f"{name} --build-info failed")
        if args.samples:
            report["host"] = benchmark.environment(seed, args.notes)
            for tool, flags in (("rustc", ("-vV",)), ("cargo", ("-V",)),
                                ("link.exe", ("/?",)) if os.name == "nt" else ("ld", ("-v",))):
                capture((tool, *flags), output, output / f"tool-{tool}", args.timeout)
            report["sdk"] = {key: os.environ.get(key) for key in ("WindowsSDKVersion", "VCToolsVersion", "SDKROOT")}
        reference = None
        if inventory(packages) != report["package_inputs"]:
            raise ValueError("Compiler setup changed the locked package inputs")
        for name, binary in compilers.items():
            first, failures, kinds = replay(binary, output, name, fixtures, inputs, packages, args.timeout)
            repeat, repeat_failures, _ = replay(binary, output, f"{name}-repeat", fixtures, inputs, packages, args.timeout)
            report["failures"][name] = failures + repeat_failures
            report["comparisons"][f"{name}-repeat"] = compare(first, repeat, kinds)
            for lane, observations in ((name, first), (f"{name}-repeat", repeat)):
                report["c_inventory_sha256"][lane] = {
                    case: file_inventory_sha256(result.files) for case, result in observations.items() if kinds[case] == "c"
                }
            report.setdefault("observations", {})[name] = len(first)
            if reference is None:
                reference = first
            else:
                report["comparisons"]["candidate"] = compare(reference, first, kinds, cross_implementation=True)
        if (args.samples and not any(report["failures"].values())
                and not any(c["mismatches"] for c in report["comparisons"].values())):
            retained = {}
            for name, binary in compilers.items():
                report["measurements"][name] = measure_probe(binary, output / f"bench-{name}", fixtures / "probe",
                                                              packages, args.samples, args.timeout, retained=retained)
            for directory, records in retained.items():
                validate_measurement_outputs(directory, records)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        report["error"] = str(error)
    failed = "error" in report or any(report["failures"].values()) or any(
        comparison["mismatches"] for comparison in report["comparisons"].values())
    report["passed"] = not failed
    save_report(output / "report.json", report)
    print(f"{'FAIL' if failed else 'PASS'} {report['mode']}: {output / 'report.json'}")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
