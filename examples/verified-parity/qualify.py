"""Replay hosted native and Lean qualification in an empty evidence directory."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess


EXAMPLE = Path(__file__).resolve().parent
ENCODER = "src/encode/flag.zeo"
ROUNDTRIP = "src/laws/roundtrip/check.zeo"
LAWS = {
    ("encode/flag.zeo", "inline_bit_is_binary"),
    ("encode/flag_law.zeo", "paired_true_bit"),
    ("laws.roundtrip/check.zeo", "flag_round_trip"),
    ("laws.wire/check.zeo", "flag_wire_codes"),
}
CASES = {
    "public flag round trip",
    "returning array takes the true branch",
    "returning array takes the false branch",
}
CHECKED_APP = ("--target", "app", "--runtime-checks", "on")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def replace(path, old, new):
    # Work on bytes to retain the line endings in either checkout format.
    source = path.read_bytes()
    require(source.count(old) == 1, f"Expected one edit of {old!r} in {path}")
    path.write_bytes(source.replace(old, new))


def selector(item):
    return item["source"].rsplit(":", 1)[-1], item["declaration"]


def inspect_export(manifest, mode):
    require(manifest["configuration"]["runtime_checks"], "Expected checked semantics")
    if mode == "laws":
        laws = manifest["laws"]
        require(len(laws) == len(LAWS) and {selector(law["selector"]) for law in laws} == LAWS,
                "Expected each inline, paired and cross-module law exactly once")
        require(len({law["id"] for law in laws}) == len(LAWS), "Duplicate law proof IDs")
        return {
            law[key]: (law["selector"]["declaration"] + suffix, f"law-{law['id']}{suffix}")
            for law in laws
            for key, suffix in (("theorem", ".lean"), ("witness_theorem", ".witness.lean"))
        }

    contracts = manifest["contracts"]
    require(manifest["contract_mode"] == "total" and not manifest["laws"],
            "Expected a separate total contract run")
    expected = {
        ("requires_witness", ("encode/flag.zeo", "next_code")),
        ("total_correctness", ("encode/flag.zeo", "next_code")),
        ("caller_precondition", ("encode/flag.zeo", "flag")),
    }
    require(len(contracts) == len(expected)
            and {(entry["kind"], selector(entry["selector"])) for entry in contracts} == expected,
            "Expected one requirement witness, total guarantee and call obligation")
    caller = next(entry for entry in contracts if entry["kind"] == "caller_precondition")
    require(selector(caller["callee"]) == ("encode/flag.zeo", "next_code"),
            "Caller obligation must target next_code")
    return {
        entry["theorem"]: (f"{entry['selector']['declaration']}.{entry['kind']}.lean", entry["proof"])
        for entry in contracts
    }


def check_failure(report, package, file, token, message):
    source = (package / file).read_text(encoding="utf-8")
    prefix = source[:source.index(token)]
    line, column = 1 + prefix.count("\n"), 1 + len(prefix.rsplit("\n", 1)[-1])
    diagnostics = [d for d in report["failure"]["diagnostics"] if d["primary"]]
    require(len(diagnostics) == 1, f"Expected one source diagnostic, got {diagnostics}")
    diagnostic = diagnostics[0]
    span = diagnostic["primary"]
    source_path = Path(file).relative_to("src")
    logical = ".".join(source_path.parts[:-1]) + "/" + source_path.name
    require(diagnostic["message"].startswith(message)
            and span["path"].startswith("verified-parity@editable:")
            and span["path"].rsplit(":", 1)[-1] == logical
            and (span["line"], span["column"]) == (line, column),
            f"Expected {message!r} at {file}:{line}:{column}, got {diagnostic}")
    require(report["used_axioms"] is None and not report.get("theorem_axioms"),
            "Failed check published a proof audit")
    print(f"{file}:{line}:{column} rejected as expected")
    return diagnostic["message"]


def qualify(zeo, out, lean_bin, crlf):
    env = os.environ.copy()
    require(shutil.which("lean", path=env.get("PATH")) is None,
            "Start with Lean off PATH and pass its pinned bin directory via --lean-bin")
    out.mkdir(parents=True)
    print(f"Evidence in {out}", flush=True)

    def run(label, package, *args, expected=0, executable=zeo):
        command = [str(executable), *map(str, args)]
        result = subprocess.run(command, cwd=package, env=env, capture_output=True,
                                encoding="utf-8", errors="replace", timeout=600)
        record = dict(command=command, cwd=str(package), exit_code=result.returncode,
                      stdout=result.stdout, stderr=result.stderr)
        (out / f"{label}.json").write_text(json.dumps(record, indent=2), encoding="utf-8")
        require(result.returncode == expected,
                f"{label}: expected exit {expected}, got {result.returncode}. "
                f"See {out / (label + '.json')}")
        return result.stdout

    def verify(package, label, mode, action, expected=0, *args):
        evidence = out / label
        options = ("--contracts", "--total") if mode == "contracts" else ()
        proofs = ("--proofs", "proofs") if action == "check" else ()
        output = run(label, package, "verify", action, "package.toml", *options, *proofs,
                     *args, "-o", evidence, expected=expected)
        manifest = evidence / "manifest.json"
        report = load(evidence / "report.json")
        state = "failed" if expected else ("verified" if action == "check" else "exported")
        require(report["state"] == state, f"{label}: expected {state} report")
        if expected:
            require("verified:" not in output, f"{label}: failed check announced success")
            return report
        require(report["manifest_sha256"] == hashlib.sha256(manifest.read_bytes()).hexdigest(),
                f"{label}: report does not match its manifest")
        inputs = load(manifest)
        terms = inspect_export(inputs, mode)
        if action == "export":
            for source, destination in terms.values():
                text = (EXAMPLE / "proofs" / source).read_text(encoding="utf-8")
                (package / "proofs" / destination).write_text(
                    text, encoding="utf-8", newline="\r\n" if crlf else "\n")
        else:
            require(report["lean"]["version"].startswith("Lean (version 4.24.0, ")
                    and report["dependencies"]["lean_commit"] == "797c613eb9b6d4ec95db23e3e00af9ac6657f24b",
                    f"{label}: expected the pinned Lean installation")
            covered = inputs["translation_validation"]["covered"]
            require(len(terms) == {"laws": 8, "contracts": 3}[mode]
                    and set(report["theorem_axioms"]) == terms.keys(),
                    f"{label}: incomplete proof audit")
            require(len(covered) == {"laws": 10, "contracts": 3}[mode]
                    and not inputs["translation_validation"]["uncovered"]
                    and set(report["translation_theorem_axioms"]) == {row["theorem"] for row in covered},
                    f"{label}: incomplete translation audit")
            print(f"{label}: {len(terms)} audited proof theorems, "
                  f"{len(covered)} certified translations", flush=True)

    package = out / "package"
    shutil.copytree(EXAMPLE / "src", package / "src")
    (package / "proofs").mkdir()
    shutil.copyfile(EXAMPLE / "package.toml", package / "package.toml")
    if crlf:
        for path in package.rglob("*"):
            if path.is_file():
                path.write_bytes(path.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))

    run("format", package, "fmt", "package.toml", "--check")
    graph = json.loads(run("graph", package, "check", "package.toml", "--target", "app",
                           "--emit-graph=json"))
    targets = graph["targets"]
    require(len(targets) == 1 and {
        (module["path"], tuple(module["files"])) for module in targets[0]["modules"]
    } == {
        ("app", ("src/app/main.zeo",)),
        ("decode", ("src/decode/flag.zeo",)),
        ("encode", (ENCODER,)),
    }, "Unexpected source or dependency in the production target")

    exe = out / ("app.exe" if os.name == "nt" else "app")
    run("build", package, "build", "package.toml", "-o", exe, *CHECKED_APP)
    run("execute", package, executable=exe)
    tests = run("test", package, "test", "package.toml", "--target", "app")
    require("3 passed; 0 failed" in tests.splitlines() and all(
        sum(line.startswith("PASS ") and case in line for line in tests.splitlines()) == 1
        for case in CASES
    ), "Expected all three native tests to pass exactly once")

    stripped = out / "production-only"
    shutil.copytree(package / "src", stripped / "src",
                    ignore=shutil.ignore_patterns("*_law.zeo", "laws", "wire_spec"))
    manifest = (package / "package.toml").read_bytes()
    (stripped / "package.toml").write_bytes(manifest.split(b"[law-targets.roundtrip]")[0])
    encoder = stripped / ENCODER
    replace(encoder, b" requires(value <= 1) ensures(result == value + 1)", b"")
    encoder.write_bytes(encoder.read_bytes().split(b"law inline_bit_is_binary")[0])
    for label, source in (("emitted", package), ("stripped", stripped)):
        run(label, source, "emit-c", "package.toml", "-o", out / label, *CHECKED_APP)
    emitted, baseline = (
        {p.name: p.read_bytes() for p in (out / label).iterdir()}
        for label in ("emitted", "stripped")
    )
    require(len(emitted) == 3 and emitted == baseline
            and all(b"#define ZEO_CHECKED 1" in unit for unit in emitted.values()),
            "Expected three identical checked C units with and without proof sources")
    print("Without Lean: build and execution passed, 3 tests passed, 3 C units identical", flush=True)
    verify(package, "export-laws", "laws", "export")
    verify(package, "export-contracts", "contracts", "export")
    if lean_bin is None:
        return

    env["PATH"] = str(lean_bin) + os.pathsep + env["PATH"]
    env.pop("ZEO_VERIFY_TIMEOUT_MS", None)
    verify(package, "checked-laws", "laws", "check")
    verify(package, "checked-contracts", "contracts", "check")

    false_law = out / "false-law-input"
    unmet = out / "unmet-precondition-input"
    for control in (false_law, unmet):
        shutil.copytree(package, control, ignore=shutil.ignore_patterns("build", ".zeo-cache"))
    replace(false_law / ROUNDTRIP, b"== value", b"!= value")
    failed = verify(false_law, "false-law", "laws", "check", 1, "--target", "roundtrip")
    check_failure(failed, false_law, ROUNDTRIP, "ensures(",
                  'law "flag_round_trip": unresolved law property')
    replace(unmet / ENCODER, b"next_code(bit(value))", b"next_code(2)")
    failed = verify(unmet, "unmet-precondition", "contracts", "check", 1)
    message = check_failure(failed, unmet, ENCODER, "next_code(2)",
                            "unresolved caller precondition for 'flag' calling '")
    require(message.endswith(":encode/flag.zeo#next_code'"), "Expected next_code as the callee")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--zeo", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="new evidence directory")
    parser.add_argument("--lean-bin", type=Path, help="pinned Lean bin directory for proof checks")
    parser.add_argument("--crlf", action="store_true", help="replay against a CRLF package copy")
    options = parser.parse_args()
    qualify(options.zeo.resolve(strict=True), options.out.resolve(),
            options.lean_bin.resolve(strict=True) if options.lean_bin else None, options.crlf)
