"""Check integer laws and their negative controls with the pinned Zeo verifier."""

import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


EXAMPLE = Path(__file__).resolve().parent
ROOT = EXAMPLE.parents[1]
ALGORITHMS = EXAMPLE / "src/app/algorithms.zeo"
LAWS = EXAMPLE / "laws.toml"
PROOFS = EXAMPLE / "proofs"
CONTROLS = EXAMPLE / "controls"
NAIVE = CONTROLS / "naive.zeo"
NAIVE_LAW = CONTROLS / "naive.toml"


def mutate(source, destination, old, new):
    text = source.read_text(encoding="utf-8")
    if text.count(old) != 1:
        raise SystemExit(f"Expected exactly one {old!r} in {source}")
    destination.write_text(text.replace(old, new), encoding="utf-8")
    return destination


def with_control_proof(scratch, name):
    proofs = shutil.copytree(PROOFS, scratch / "proofs")
    shutil.copyfile(CONTROLS / name, proofs / name)
    return proofs


def check(zeo, scratch, source, laws, proofs, rejected=None):
    out = scratch / "check"
    command = [zeo, "verify", "check", source, "--laws", laws, "--proofs", proofs, "-o", out]
    run = subprocess.run(command, cwd=ROOT, capture_output=True, encoding="utf-8", timeout=180)
    log = scratch / "check.log"
    log.write_text(
        f"{subprocess.list2cmdline(command)}\nexit {run.returncode}\n"
        f"stdout:\n{run.stdout}\nstderr:\n{run.stderr}",
        encoding="utf-8",
    )
    expected_exit, expected_state = (1, "failed") if rejected else (0, "verified")
    report_path = out / "report.json"
    report = json.loads(report_path.read_text(encoding="utf-8")) if report_path.is_file() else {}
    if (run.returncode, report.get("state")) != (expected_exit, expected_state):
        raise SystemExit(f"{scratch.name}: expected exit {expected_exit} and report {expected_state}. See {log}")
    if rejected:
        diagnostics = (report.get("failure") or {}).get("diagnostics", [])
        proposition = re.escape(rejected)
        expected = (
            r"Lean Proofs\.lean failed \(exit (?:code|status): 1\)\s+"
            rf"Proofs\.lean:\d+:\d+: error: Type mismatch\s+refutation\s+has type\s+"
            rf"¬\s*{proposition}\s+but is expected to have type\s+{proposition}"
        )
        if len(diagnostics) != 1 or not re.fullmatch(expected, diagnostics[0]["message"]):
            raise SystemExit(f"{scratch.name}: expected one Lean error with a checked refutation of {rejected}. See {log}")
    print(f"{scratch.name}: {expected_state}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--zeo", default="zeo", help="Zeo executable (default: zeo on PATH)")
    parser.add_argument("--output-dir", type=Path, default=ROOT / "target", help="parent for retained runs")
    args = parser.parse_args()
    args.output_dir.mkdir(parents=True, exist_ok=True)
    evidence = Path(tempfile.mkdtemp(prefix="verified-integers-", dir=args.output_dir.resolve()))
    print(f"Evidence directory {evidence}", flush=True)

    positive = evidence / "total-integers"
    positive.mkdir()
    check(args.zeo, positive, ALGORITHMS, LAWS, PROOFS)

    conditional = evidence / "conditional-naive"
    conditional.mkdir()
    check(args.zeo, conditional, NAIVE, NAIVE_LAW, PROOFS)

    overflow = evidence / "total-naive"
    overflow.mkdir()
    total_law = mutate(NAIVE_LAW, overflow / "laws.toml", 'mode = "conditional"', 'mode = "total"')
    check(args.zeo, overflow, NAIVE, total_law, with_control_proof(overflow, "law-naive.lean"),
          "ZeoLaws.law_naive.property")

    wrong = evidence / "wrong-clamp"
    wrong.mkdir()
    wrong_source = mutate(ALGORITHMS, wrong / ALGORITHMS.name, "if value > upper", "if value > lower")
    check(args.zeo, wrong, wrong_source, LAWS, with_control_proof(wrong, "law-clamp.lean"),
          "ZeoLaws.law_clamp.property")

    vacuous = evidence / "vacuous-average"
    vacuous.mkdir()
    vacuous_law = mutate(LAWS, vacuous / "laws.toml", 'requires = "True"', 'requires = "False"')
    check(args.zeo, vacuous, ALGORITHMS, vacuous_law, with_control_proof(vacuous, "law-average.witness.lean"),
          "ZeoLaws.law_average.hasInput")


if __name__ == "__main__":
    main()
