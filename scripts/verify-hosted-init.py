"""Check the hosted quickstart against the published standard library."""

import argparse
from pathlib import Path
import subprocess
import tempfile


def run(zeo, directory, *args):
    result = subprocess.run(
        [zeo, *args], cwd=directory, capture_output=True, text=True, timeout=300
    )
    if result.returncode:
        raise SystemExit(
            f"zeo {' '.join(args)} exited {result.returncode}\n"
            f"{result.stdout}{result.stderr}"
        )
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--zeo", type=Path, required=True)
    zeo = parser.parse_args().zeo.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="zeo-hosted-init-") as directory:
        project = Path(directory) / "hello"
        run(zeo, directory, "init", "hello")
        run(zeo, project, "fetch")
        tests = run(zeo, project, "test", "--locked")
        if "1 passed; 0 failed" not in tests.splitlines():
            raise SystemExit(f"Unexpected quickstart test summary:\n{tests}")
        greeting = run(zeo, project, "run", "--locked")
        if greeting.splitlines() != ["Hello from Zeo!"]:
            raise SystemExit(f"Unexpected quickstart output: {greeting!r}")
        print(tests, end="")
        print(greeting, end="")


if __name__ == "__main__":
    main()
