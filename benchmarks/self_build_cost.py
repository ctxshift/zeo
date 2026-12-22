"""Measure two native compiler builds from one committed source snapshot."""

import argparse
from importlib import import_module
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

from compiler_differential import capture, inventory, save_report
from run import digest, environment


ROOT = Path(__file__).resolve().parents[1]
sys.path.append(str(ROOT / "scripts"))
release_sources = import_module("package-self-hosted-release")
SOURCE_SCOPES = ("compiler", "src/codegen/runtime", "verification/lean")


def measure_build(driver, command, source, image, receipt, timeout):
    result, _, stderr = capture((driver, *command), source, receipt, timeout, measure=True)
    sample = {key: result.get(key) for key in ("exit", "wall_seconds", "compiler_peak_bytes")}
    sample.update(cache_hits=stderr.count(b"native cache hit "), native_compiles=stderr.count(b"native compile "))
    if result["exit"] != 0:
        lines = stderr.decode("utf-8", errors="replace").splitlines()
        diagnosis = next((line.partition("error:")[2].strip() for line in lines if "error:" in line), "")
        sample["failure"] = result.get("launch_error") or diagnosis or (
            f"build timed out after {result['timeout_seconds']} seconds" if "timeout_seconds" in result
            else lines[-1].strip() if lines else f"build exited with status {result['exit']}"
        )
    if result["exit"] == 0 and image.is_file() and not image.is_symlink():
        sample.update(image_bytes=image.stat().st_size, image_sha256=digest(image))
        info, _, _ = capture((image, "--build-info"), source, receipt / "image", timeout)
        sample["image_build_info_exit"] = info["exit"]
    return sample


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", required=True, type=Path, help="installed self-hosted compiler from --revision")
    parser.add_argument("--revision", required=True, help="Git revision for the self-hosted compiler")
    parser.add_argument("--seed", required=True, type=Path, help="pinned Rust reference compiler")
    parser.add_argument("--seed-source-revision", required=True, help="operator-declared source commit for the seed")
    parser.add_argument("--package-cache", required=True, type=Path, help="hydrated locked package inputs")
    parser.add_argument("--out", required=True, type=Path, help="new directory for receipts and results")
    parser.add_argument("--notes", required=True, help="background load, disk and power conditions")
    parser.add_argument("--timeout", type=int, default=1200, help="seconds allowed per invocation")
    parser.add_argument("--require-identical-images", action="store_true",
                        help="verify equal image bytes when the linker environment is reproducible")
    args = parser.parse_args()
    if args.timeout < 1 or not args.notes.strip():
        parser.error("a positive timeout and host notes are required")
    if not re.fullmatch(r"[0-9a-fA-F]{40}", args.seed_source_revision):
        parser.error("--seed-source-revision requires a full Git commit ID")

    driver = args.driver.resolve(strict=True)
    seed = args.seed.resolve(strict=True)
    package_cache = args.package_cache.resolve(strict=True)
    revision = subprocess.check_output(
        [*release_sources.GIT, "rev-parse", "--verify", "--end-of-options", args.revision + "^{commit}"],
        cwd=ROOT, text=True,
    ).strip()
    out = args.out.resolve()
    out.mkdir()
    source = out / "source"
    source.mkdir()
    archive = out / "source.tar"
    release_sources.copy_revision_sources(revision, source, scopes=SOURCE_SCOPES)
    sources = inventory(source, directories=True)
    release_sources.snapshot.archive(source, archive)
    packages = out / "packages"
    package_inputs = inventory(package_cache, directories=True)
    shutil.copytree(package_cache, packages, symlinks=True)
    if inventory(packages, directories=True) != package_inputs:
        raise SystemExit("Locked package inputs changed while copying")

    manifest = source / "compiler/package.toml"
    flags = ("--target", "zeo-dev", "--package-cache", packages, "--locked", "--profile", "iteration",
             "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", "--explain")
    exe = "zeo-dev.exe" if os.name == "nt" else "zeo-dev"
    report = {
        "source_revision": revision, "source_archive_sha256": digest(archive),
        "source_archive_bytes": archive.stat().st_size, "compiler_sha256": digest(driver),
        "seed_sha256": digest(seed), "operator_declared_seed_revision": args.seed_source_revision.lower(),
        "lock_sha256": digest(source / "compiler/package.lock"), "source_inputs": sources,
        "package_inputs": package_inputs, "require_identical_images": args.require_identical_images,
        "environment": environment(driver, args.notes),
        "measurement": "wall time through executable publication and compiler-process peak working set",
        "samples": {}, "passed": False,
    }
    summary = out / "summary.json"
    for name, compiler in (("reference", seed), ("candidate", driver)):
        info, _, _ = capture((compiler, "--build-info"), source, out / (name + "-info"), args.timeout)
        if info["exit"] != 0:
            raise SystemExit(f"{name} --build-info failed; see {out}")
    seed_image = out / ("seed-" + exe)
    seed_command = ("build", manifest, "-o", seed_image, *flags, "--cache-dir", out / "seed-cache")
    report["seed_attempt"] = measure_build(seed, seed_command, source, seed_image, out / "seed", args.timeout)
    save_report(summary, report)
    if inventory(source, directories=True) != sources or inventory(packages, directories=True) != package_inputs:
        raise SystemExit(f"The seed modified its recorded inputs; see {summary}")

    image = out / "output" / exe
    image.parent.mkdir()
    cache = out / "cache"
    command = ("build", manifest, "-o", image, *flags, "--runtime-root", source, "--cache-dir", cache)
    for label in ("clean", "warm"):
        if label == "warm":
            # Move the successful output aside so the warm build must publish a fresh image.
            image.rename(out / "clean" / exe)
        sample = measure_build(driver, command, source, image, out / label, args.timeout)
        sample["cache_bytes"] = sum(path.stat().st_size for path in cache.rglob("*") if path.is_file())
        report["samples"][label] = sample
        save_report(summary, report)
        if sample["exit"] != 0 or sample.get("image_build_info_exit") != 0:
            raise SystemExit(f"{label} self-build failed; see {summary}")
        if inventory(source, directories=True) != sources or inventory(packages, directories=True) != package_inputs:
            raise SystemExit(f"A build modified its recorded inputs; see {summary}")
    clean, warm = (report["samples"][label] for label in ("clean", "warm"))
    report["images_identical"] = clean["image_sha256"] == warm["image_sha256"]
    save_report(summary, report)
    if args.require_identical_images and not report["images_identical"]:
        raise SystemExit(f"Clean and warm compiler images differ; see {summary}")
    if os.name == "nt" and (clean["native_compiles"] == 0 or clean["cache_hits"] != 0 or
                            warm["native_compiles"] != 0 or warm["cache_hits"] != clean["native_compiles"]):
        raise SystemExit(f"Windows object reuse was incomplete; see {summary}")
    report["passed"] = True
    save_report(summary, report)
    print(summary)


if __name__ == "__main__":
    main()
