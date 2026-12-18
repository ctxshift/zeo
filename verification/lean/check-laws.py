"""Check exported law fixtures with the pinned Lean; run under `lake env`."""

import os
import tempfile
from pathlib import Path

from check import PACKAGE, ROOT, require, run


CASES = {
    "true": (None, None),
    "false": ("Proofs", "ZeoLaws.law_bump.post"),
    "changed": ("Proofs", "unsolved goals"),
    "vacuous": ("Proofs", "law-done.witness.lean"),
    "total-failure": ("Proofs", "ZeoLaws.law_fails.run"),
    "ill-typed": ("Obligations", "Type mismatch"),
    "capture": ("Obligations", "Unknown identifier `args`"),
    "clause-trailing": ("Obligations", "expected end of input"),
    "proof-trailing": ("Proofs", "expected end of input"),
}


def main():
    target = ROOT / "target"
    fixtures = target / "lean-law-tests"
    evidence = Path(tempfile.mkdtemp(prefix="lean-law-evidence-", dir=target))
    print(f"Evidence directory {evidence}", flush=True)

    log = evidence / "lean-version.log"
    version = run(["lean", "--version"], PACKAGE, log)
    require(version, 0, log)
    pin = (PACKAGE / "lean-toolchain").read_text(encoding="utf-8").strip().split(":v")[1]
    if not version.stdout.startswith(f"Lean (version {pin},"):
        raise SystemExit(f"Expected Lean {pin}. See {log}")

    for case, (failure, diagnostic) in CASES.items():
        sources = fixtures / case
        output = evidence / case
        output.mkdir()
        paths = os.pathsep.join([str(output), os.environ.get("LEAN_PATH", "")])
        env = {**os.environ, "LEAN_PATH": paths}
        for module in ("Model", "Obligations", "Proofs"):
            log = output / f"{module}.log"
            result = run(
                ["lean", f"--root={sources}", "-o", output / f"{module}.olean", sources / f"{module}.lean"],
                PACKAGE, log, env,
            )
            require(result, int(module == failure), log)
            if module == failure:
                if diagnostic not in result.stdout + result.stderr:
                    raise SystemExit(f"{case}: expected {diagnostic!r}. See {log}")
                break
        if case == "total-failure":
            refutation = PACKAGE / "tests" / "law-inputs" / "RefuteTotal.lean"
            log = output / "RefuteTotal.log"
            require(run(["lean", refutation], PACKAGE, log, env), 0, log)
        print(f"{case}: {'checked' if failure is None else 'rejected in ' + failure}")


if __name__ == "__main__":
    main()
