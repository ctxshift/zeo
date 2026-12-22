"""Qualify checked proof workflows on the self-built frontend and Rust oracle."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
FOUNDATION = ROOT / "examples" / "verified-parity"
PAIRED = ROOT / "verification" / "lean" / "tests" / "paired-laws"
EXTERNAL = ROOT / "verification" / "lean" / "tests" / "law-inputs"
CONDITIONAL = ROOT / "verification" / "lean" / "tests" / "native-contracts"
VERIFY = Path(__file__).with_name("zeo_verify.py")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def load(path):
    return json.loads(path.read_bytes())


def qualify(args):
    out = args.out.resolve()
    out.mkdir(parents=True)
    env = os.environ.copy()
    require(shutil.which("lean", path=env.get("PATH")) is None, "start with Lean off PATH")
    oracle_env = {**env, "PATH": str(args.lean.parent) + os.pathsep + env["PATH"]}

    def run(label, argv, expected=0, environment=env):
        command = list(map(str, argv))
        result = subprocess.run(command, cwd=ROOT, env=environment, capture_output=True, timeout=600)
        receipt = {"command": command, "exit_code": result.returncode,
                   "stdout": result.stdout.decode(errors="replace"),
                   "stderr": result.stderr.decode(errors="replace")}
        (out / f"{label}.json").write_text(json.dumps(receipt, indent=2), encoding="utf-8")
        require(result.returncode == expected, f"{label}: see {out / (label + '.json')}")
        return receipt

    def verify(label, action, file, *opts, expected=0, oracle=False, reuse=None):
        output = out / (reuse or label)
        command = ([args.oracle] if oracle else [args.frontend] if args.installed_verifier
                   else [sys.executable, "-B", VERIFY, "--frontend", args.frontend])
        if not oracle and action != "export":
            opts = (*opts, "--lean", args.lean)
        verifier_env = env
        if args.installed_verifier and not oracle:
            verifier_env = {**env, "PATH": os.path.join(os.environ["SystemRoot"], "System32") if os.name == "nt" else ""}
            verifier_env.pop("ZEO_VERIFY_SEMANTICS", None)
            require(shutil.which("python", path=verifier_env["PATH"]) is None, "Python on restricted verifier PATH")
            require(shutil.which("lean", path=verifier_env["PATH"]) is None, "Lean on restricted verifier PATH")
        run(label, [*command, "verify", action, file, *opts, "-o", output], expected,
            oracle_env if oracle and action != "export" else verifier_env)
        report = load(output / "report.json")
        if expected:
            require(report["state"] == "failed" and report["used_axioms"] is None
                    and not report.get("theorem_axioms"), f"{label}: failed check published an audit")
            return report
        manifest = output / "manifest.json"
        require(report["manifest_sha256"] == sha256(manifest.read_bytes()).hexdigest(),
                f"{label}: report does not match its manifest")
        return load(manifest), report

    run("proof-input-tests", [sys.executable, "-B", "-m", "unittest", "discover", "-s",
                              ROOT / "tools" / "self-hosted", "-p", "test_proof_inputs.py"])

    def check_contract_modes(path, label, expected=0, message=None):
        for mode in ("check", "checked", "emit-c", "checked-proof"):
            destination = out / f"{label}-{mode}-units"
            options = []
            if mode == "emit-c":
                destination.mkdir()
                options = [destination]
            receipt = run(f"{label}-{mode}", [args.frontend, mode, path, *options], expected)
            if message:
                require(message in receipt["stderr"], f"{label}-{mode}: expected contract diagnostic")

    regressions = out / "regressions"
    regressions.mkdir()
    for label, clause, message in (
            ("missing", "requires(missing == 0)", "contract references"),
            ("nonboolean", "ensures(1)", "contract predicate must be boolean"),
            ("double-separator", "ensures(result < 1__0)", "unsupported expression"),
            ("trailing-separator", "ensures(result < 10_)", "unsupported expression"),
            ("prefix-separator", "ensures(result < 0x_ff)", "unsupported expression"),
            ("global", "ensures(ALWAYS)", "contract references"),
            ("local", "ensures(body_local == result)", "contract references"),
            ("call", "ensures(ghost())", "unsupported expression")):
        path = regressions / f"{label}.zeo"
        path.write_text(f"const ALWAYS: bool = true;\nfn f() -> u2 {clause} "
                        "{ const body_local: u2 = 0; return body_local; }\n"
                        "fn main() -> i32 { if f() == 0 { return 0; } return 1; }\n", encoding="utf-8")
        check_contract_modes(path, label, 1, message)
        verify(label + "-proof", "export", path, "--contracts", expected=1)
    reserved = regressions / "reserved.zeo"
    reserved.write_text("fn f(result: u2) -> u2 ensures(result == 0) { return result; }\n"
                        "fn main() -> i32 { _ = f(0); return 0; }\n", encoding="utf-8")
    check_contract_modes(reserved, "reserved", 1, "result is reserved")
    math = regressions / "math.zeo"
    math.write_text("fn bound(x: u2, y: u8, z: u16) -> u2 "
                    "requires(x < 4 && y < 256 && x <= y && y <= z && x > -1) "
                    "ensures(result == x && result + y * z < 340282366920938463463374607431768211456) "
                    "{ return x; }\nfn main() -> i32 { _ = bound(0, 1, 2); return 0; }\n"
                    "law unrelated() ensures(ghost());\n", encoding="utf-8")
    # Source proof mode deliberately includes the bad inline law. The other
    # three modes erase it, and contract export selects proof functions only.
    for mode in ("check", "checked", "emit-c"):
        destination = out / "math-c"
        destination.mkdir(exist_ok=True)
        run("math-" + mode, [args.frontend, mode, math, *([destination] if mode == "emit-c" else [])])
    verify("math-contracts", "export", math, "--contracts", "--total")
    verify("math-laws", "export", math, expected=1)

    def prepare_proofs(manifest, destination):
        destination.mkdir()
        for law in manifest["laws"]:
            name = law["selector"]["declaration"]
            for suffix in (".lean", ".witness.lean"):
                shutil.copyfile(FOUNDATION / "proofs" / (name + suffix),
                                destination / ("law-" + law["id"] + suffix))
        for contract in manifest["contracts"]:
            template = f"{contract['selector']['declaration']}.{contract['kind']}.lean"
            shutil.copyfile(FOUNDATION / "proofs" / template, destination / contract["proof"])

    def audited(manifest, report):
        targets = {entry[key] for entry in manifest["laws"] for key in ("theorem", "witness_theorem")}
        targets.update(entry["theorem"] for entry in manifest.get("contracts", []))
        require(report["state"] == "verified" and set(report["theorem_axioms"]) == targets,
                "missing source theorem audit")
        covered = manifest["translation_validation"]["covered"]
        require(set(report["translation_theorem_axioms"]) == {entry["theorem"] for entry in covered},
                "missing checked IR audit")

    def coverage(manifest):
        return {(row["function"]["source"], row["function"]["declaration"], row["input_bits"])
                for row in manifest["translation_validation"]["covered"]}

    def compare(label, actual, reference):
        require(coverage(actual) == coverage(reference), f"{label}: checked IR coverage differs")
        require({(e["id"], e["mode"]) for e in actual["laws"]} ==
                {(e["id"], e["mode"]) for e in reference["laws"]}, f"{label}: law identities differ")
        def kinds(result):
            return {(entry["kind"], entry["selector"]["source"], entry["selector"]["declaration"],
                     tuple(sorted(entry.get("callee", {}).items())))
                    for entry in result.get("contracts", [])}

        require(kinds(actual) == kinds(reference), f"{label}: contract obligations differ")
        require(not actual["c_translation_validation"]["covered"]
                and not actual["backend_preservation"]["covered"], f"{label}: overstated native coverage")

    package = out / "package"
    shutil.copytree(FOUNDATION / "src", package / "src")
    shutil.copyfile(FOUNDATION / "package.toml", package / "package.toml")
    manifest = package / "package.toml"
    image = out / ("foundation.exe" if os.name == "nt" else "foundation")
    run("native-build", [args.frontend, "build", manifest, "--target", "app", "--runtime-root", ROOT, "-o", image])
    run("native-run", [image])
    (out / "native-c").mkdir()
    run("native-emit", [args.frontend, "emit-c", manifest, out / "native-c", "--target", "app"])
    require(b"#define ZDEV_CHECKS 1" in (out / "native-c" / "zeo_program.h").read_bytes()
            and list((out / "native-c").glob("zeo_unit_*.c")), "checked native C output is missing")
    stripped = out / "stripped"
    shutil.copytree(package, stripped, ignore=shutil.ignore_patterns("*_law.zeo", "laws", "wire_spec"))
    stripped_manifest = stripped / "package.toml"
    stripped_manifest.write_bytes(stripped_manifest.read_bytes().split(b"[law-targets.roundtrip]")[0])
    encoder = stripped / "src" / "encode" / "flag.zeo"
    encoder.write_bytes(encoder.read_bytes().split(b"law inline_bit_is_binary")[0].replace(
        b" requires(value <= 1) ensures(result == value + 1)", b""))
    (out / "stripped-c").mkdir()
    run("stripped-emit", [args.frontend, "emit-c", stripped_manifest, out / "stripped-c", "--target", "app"])

    def native_units(directory):
        units = {path.name: path.read_bytes() for path in sorted(directory.iterdir())}
        names = {}

        def rename(match):
            return names.setdefault(match[0], match[0][:2] + str(len(names)).encode())

        return {file: re.sub(rb"\b(?:zf[0-9]+_0|zl[0-9]+)\b", rename, text) for file, text in units.items()}

    require(native_units(out / "native-c") == native_units(out / "stripped-c"),
            "checked native C changed beyond resolved function and binding names after erasing proof declarations")

    for label, options in (("foundation", ()), ("contracts", ("--contracts", "--total"))):
        exported, _ = verify(label + "-export", "export", manifest, *options)
        reference, _ = verify(label + "-oracle", "export", manifest, *options, oracle=True)
        compare(label, exported, reference)
        proofs = out / (label + "-proofs")
        prepare_proofs(exported, proofs)
        checked, report = verify(label + "-check", "check", manifest, *options, "--proofs", proofs)
        audited(checked, report)
        oracle_checked, oracle_report = verify(label + "-oracle-check", "check", manifest, *options,
                                               "--proofs", proofs, oracle=True)
        audited(oracle_checked, oracle_report)
        suggested, report = verify(label + "-suggest", "suggest", manifest, *options)
        require(report["state"] == "suggested" and report["candidates"], f"{label}: no audited candidates")
        require(coverage(suggested) == coverage(exported), f"{label}: suggestion changed coverage")

    source = PAIRED / "input.zeo"
    exported, _ = verify("paired-export", "export", source)
    reference, _ = verify("paired-oracle", "export", source, oracle=True)
    compare("paired", exported, reference)
    checked, report = verify("paired-check", "check", source, "--proofs", PAIRED / "proofs")
    audited(checked, report)
    _, report = verify("paired-suggest", "suggest", source)
    require(len(report["candidates"]) == 4, "expected candidates for both paired obligations and witnesses")
    candidates = out / "paired-suggest" / "candidates"
    checked, report = verify("candidate-check", "check", source, "--proofs", candidates)
    audited(checked, report)

    history = out / "paired-suggest"
    previous_manifest = (history / "manifest.json").read_bytes()
    proof = next(candidates.glob("*.lean"))
    original = proof.read_bytes()
    manual = original + b"\n-- reviewed by hand\n"
    proof.write_bytes(manual)
    protected = verify("edited-candidate", "suggest", source, expected=1, reuse="paired-suggest")
    require("edited or removed" in protected["failure"]["message"] and proof.read_bytes() == manual
            and (history / "manifest.json").read_bytes() == previous_manifest,
            "suggestion overwrote a hand-edited candidate or artifacts")
    proof.write_bytes(original)
    unowned = candidates / "law-manual.lean"
    unowned.write_bytes(b"by trivial\n")
    protected = verify("unowned-candidate", "suggest", source, expected=1, reuse="paired-suggest")
    require("not owned" in protected["failure"]["message"] and unowned.read_bytes() == b"by trivial\n"
            and proof.read_bytes() == original, "suggestion overwrote a nonowned candidate")
    unowned.unlink()
    for label, header, message in (
            ("moved-stale", b"-- zeo-candidate-v1 " + b"0" * 64, "stale candidate"),
            ("moved-malformed", b"-- zeo-candidate-v2 zero", "malformed candidate header"),
            ("moved-duplicate", original.splitlines()[0], "multiple candidate headers")):
        body = original if label == "moved-duplicate" else original.split(b"\n", 1)[1]
        proof.write_bytes(body + b"\n" + header + b"\n")
        rejected = verify(label, "check", source, "--proofs", candidates, expected=1)
        require(message in rejected["failure"]["message"], f"{label}: trailing header was ignored")
    proof.write_bytes(original)

    changed = out / "paired-changed"
    shutil.copytree(PAIRED, changed)
    paired_source = changed / "input_law.zeo"
    paired_source.write_bytes(paired_source.read_bytes() + b"\n")
    failed = verify("stale", "check", changed / "input.zeo", "--proofs", candidates, expected=1)
    require("stale candidate" in failed["failure"]["message"], "stale candidate was not identified")
    paired_source.write_bytes(paired_source.read_bytes().replace(b"ensures(enabled())", b"ensures(!enabled())"))
    false = verify("false", "check", changed / "input.zeo", "--proofs", changed / "proofs", expected=1)
    require("Proofs.lean:" in false["failure"]["message"], "the false paired claim did not reach Lean")
    temporary = paired_source.with_name("temporary")
    paired_source.rename(temporary)
    temporary.rename(paired_source.with_name("Input_law.zeo"))
    mismatch = verify("pair-case", "export", changed / "input.zeo", expected=1)
    require("exact case" in mismatch["failure"]["message"], "paired filename case mismatch was not identified")
    alias = regressions / "alias.zeo"
    alias.write_text("law alias() ensures(true);\n", encoding="utf-8")
    os.link(alias, alias.with_name("alias_law.zeo"))
    aliased = verify("pair-hardlink", "export", alias, expected=1)
    require("same physical file" in aliased["failure"]["message"], "standalone hardlink alias was accepted")

    unmet = out / "unmet"
    shutil.copytree(package, unmet)
    caller = unmet / "src" / "encode" / "flag.zeo"
    caller.write_bytes(caller.read_bytes().replace(b"next_code(bit(value))", b"next_code(2)"))
    failed = verify("unmet-call", "check", unmet / "package.toml", "--contracts", "--total",
                    "--proofs", out / "contracts-proofs", expected=1)
    message = failed["failure"]["message"]
    require("_call0.lean" in message and "ContractObservation.unmet" in message and "is false" in message,
            "unmet call did not fail its caller obligation in Lean")

    unlocked = load(out / "foundation-export" / "manifest.json")
    root = unlocked["laws"][0]["selector"]["source"].rsplit(":", 1)[0]
    lock = manifest.with_name("package.lock")
    lock.write_text(f'lock-version = 1\nroot = "{root}"\n[[packages]]\nid = "{root}"\n'
                    'name = "verified-parity"\nversion = "0.1.0"\nsource = "path"\npath = "."\n'
                    '[packages.dependencies]\n', encoding="utf-8")
    locked, _ = verify("lock-added", "export", manifest)
    appended = lock.read_bytes() + b"\n# lock annotation\n"
    lock.write_bytes(appended)
    commented, _ = verify("lock-comment", "export", manifest)
    require(unlocked["inputs"]["package_lock"] is None and
            locked["inputs"]["package_lock"] != commented["inputs"]["package_lock"] == sha256(appended).hexdigest(),
            "lock presence and comment bytes were not captured")
    failed = verify("lock-stale", "check", manifest, "--proofs", out / "foundation-suggest" / "candidates", expected=1)
    require("stale candidate" in failed["failure"]["message"], "added lock did not make the candidates stale")
    lock.unlink()
    _, unlocked_again = verify("lock-removed", "export", manifest)
    require(unlocked_again["manifest_sha256"] == load(out / "foundation-export" / "report.json")["manifest_sha256"],
            "lock removal failed to reproduce the unlocked export")

    # Select the scalar obligations from the existing fixture. The enum law
    # still exercises the fail-closed boundary when its table is included.
    spec = (EXTERNAL / "demo.toml").read_bytes().split(b"[[law]]")
    scalar = out / "scalar.toml"
    scalar.write_bytes(b"[[law]]".join(section for section in spec if b'id = "choice"' not in section))
    options = ("--laws", scalar)
    external = out / "external"
    external.mkdir()
    source = external / "input.zeo"
    # The Rust oracle loads external-law inputs as executable sources.
    source.write_bytes((EXTERNAL / source.name).read_bytes() + b"\nfn main() -> i32 { return 0; }\n")
    reference, _ = verify("external-oracle", "export", source, *options, oracle=True)
    exported, _ = verify("external-export", "export", source, *options)
    compare("external", exported, reference)
    source.write_bytes(source.read_bytes() + b"law unrelated() ensures(ghost());\n")
    checked, report = verify("external-check", "check", source, *options, "--proofs", EXTERNAL)
    audited(checked, report)
    verify("external-suggest", "suggest", source, *options)
    verify("external-enum", "export", source, "--laws", EXTERNAL / "demo.toml", expected=1)
    for label, old, replacement in (("blank-requires", b'"toInt x < 127"', b'"  "'),
                                    ("numeric-requires", b'"toInt x < 127"', b'42'),
                                    ("uppercase-id", b'id = "bump"', b'id = "Bump"'),
                                    ("extra-parameter-key", b'name = "x", type = "i8"', b'name = "x", type = "i8", extra = true')):
        invalid = out / (label + ".toml")
        invalid.write_bytes(scalar.read_bytes().replace(old, replacement, 1))
        verify(label, "export", source, "--laws", invalid, expected=1)

    checked, report = verify("conditional-check", "check", CONDITIONAL / "input.zeo", "--contracts",
                             "--proofs", CONDITIONAL / "proofs")
    audited(checked, report)
    reference, _ = verify("conditional-oracle", "export", CONDITIONAL / "input.zeo", "--contracts", oracle=True)
    compare("conditional", checked, reference)
    names = {("clamp", "requires_witness", "requires"), ("clamp", "postcondition", "ensures"),
             ("clamp", "success_witness", "success"), ("bump", "postcondition", "ensures"),
             ("bump", "success_witness", "success"), ("positive", "requires_witness", "requires"),
             ("guarded", "caller_precondition", "call0")}
    expected = {(name, kind, f"contract-{b'input.zeo'.hex()}_{name.encode().hex()}_{suffix}.lean")
                for name, kind, suffix in names}
    for result in (checked, reference):
        actual = {(entry["selector"]["declaration"], entry["kind"], entry["proof"])
                  for entry in result["contracts"]}
        require(actual == expected and not coverage(result), "conditional obligations or coverage changed")
    print(f"Proof qualification receipts in {out}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("frontend", "oracle", "lean", "out"):
        parser.add_argument(f"--{option}", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--installed-verifier", action="store_true",
                        help="run the compiled verifier with a PATH excluding Python and Lean")
    qualify(parser.parse_args())


if __name__ == "__main__":
    main()
