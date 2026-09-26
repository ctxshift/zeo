"""Check the two-host WASI 0.3.1 preview budgets against raw benchmark reports."""

import argparse
import json
from pathlib import Path


BUDGET = {
    "windows": {
        "command": {"cold": (5.0, 4.5), "warm": (0.75, 0.75),
                    "edit": (5.0, 4.5), "bytes": (900_000, 650_000),
                    "startup": 0.08, "peak": 30_000},
        "custom": {"cold": 2.0, "warm": 0.6, "edit": 2.0,
                   "bytes": 220_000, "startup": 0.08, "peak": 30_000},
        "http": {"build": 2.0, "bytes": 130_000, "startup": 0.6,
                 "peak": 40_000, "rate": 40_000, "ratio": 0.8},
    },
    "wsl": {
        "command": {"cold": (8.0, 6.0), "warm": (2.5, 2.5),
                    "edit": (8.0, 6.0), "bytes": (900_000, 650_000),
                    "startup": 0.05, "peak": 30_000},
        "custom": {"cold": 2.0, "warm": 0.8, "edit": 2.0,
                   "bytes": 220_000, "startup": 0.05, "peak": 30_000},
        "http": {"build": 2.5, "bytes": 130_000, "startup": 0.2,
                 "peak": 45_000, "rate": 20_000, "ratio": 0.8},
    },
}


def report(path: Path, host: str) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    expected = "Windows" if host == "windows" else "Linux"
    if not data["host"].startswith(expected) or "failure" in data:
        raise ValueError(f"{path}: wrong host or failed benchmark")
    if not data.get("notes") or not data.get("compiler", {}).get("sha256"):
        raise ValueError(f"{path}: missing notes or compiler hash")
    for profile in ("iteration", "shipping"):
        if sum(row["profile"] == profile for row in data["samples"]) < 3:
            raise ValueError(f"{path}: fewer than three {profile} samples")
    return data


def check(host: str, command: dict, custom: dict, http: dict) -> list[str]:
    failures = []
    limits = BUDGET[host]

    def ceiling(label: str, value: float, limit: float) -> None:
        if value > limit:
            failures.append(f"{label}: {value:.3f} exceeds {limit:.3f}")

    def floor(label: str, value: float, limit: float) -> None:
        if value < limit:
            failures.append(f"{label}: {value:.3f} below {limit:.3f}")

    if command.get("world_version") != "0.3.1":
        failures.append("command must select WASI 0.3.1")
    for index, profile in enumerate(("iteration", "shipping")):
        for name, data in (("command", command), ("custom", custom)):
            row = data["summary"][profile]
            budget = limits[name]
            for key, field in (("cold", "zeo_cold_seconds"),
                               ("warm", "zeo_unchanged_seconds"),
                               ("edit", "zeo_edit_seconds"),
                               ("bytes", "zeo_bytes"),
                               ("startup", "zeo_startup_seconds"),
                               ("peak", "zeo_peak_kib")):
                limit = budget[key]
                ceiling(f"{name}/{profile}/{key}", row[field],
                        limit[index] if isinstance(limit, tuple) else limit)
        row = http["summary"][profile]
        zeo, c = row["zeo"], row["c"]
        budget = limits["http"]
        for key, value in (("build", row["zeo_build_seconds"]),
                           ("bytes", zeo["bytes"]),
                           ("startup", zeo["startup_seconds"]),
                           ("peak", zeo["peak_kib"])):
            ceiling(f"http/{profile}/{key}", value, budget[key])
        floor(f"http/{profile}/rate", zeo["requests_per_second"], budget["rate"])
        floor(f"http/{profile}/C ratio",
              zeo["requests_per_second"] / c["requests_per_second"], budget["ratio"])
    if any(row["artifacts"][name]["errors"] for row in http["samples"]
           for name in ("zeo", "c")):
        failures.append("HTTP load reported errors")
    return failures


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", choices=("windows", "wsl"), required=True)
    for name in ("command", "custom", "http"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    try:
        inputs = [report(getattr(args, name), args.host)
                  for name in ("command", "custom", "http")]
        failures = check(args.host, *inputs)
    except (OSError, KeyError, TypeError, ValueError, ZeroDivisionError) as error:
        failures = [str(error)]
    for failure in failures:
        print(f"FAIL {failure}")
    if not failures:
        print(f"PASS {args.host} WASI 0.3.1 budgets")
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
