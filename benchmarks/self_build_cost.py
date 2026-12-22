"""Measure two native compiler builds from one committed source snapshot."""

import argparse
from collections import Counter
from importlib import import_module
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys

from c_emission_replay import SEED_REVISION
from compiler_differential import capture, inventory, save_report, unique_object
from run import command as probe_command, digest, environment


ROOT = Path(__file__).resolve().parents[1]
sys.path.append(str(ROOT / "scripts"))
release_sources = import_module("package-self-hosted-release")
SOURCE_SCOPES = ("compiler", "src/codegen/runtime", "verification/lean")


def native_activity(stderr, windows):
    if not windows:
        return {"cache_hits": None, "native_compiles": None}
    lines = stderr.decode("utf-8", errors="surrogateescape").splitlines()
    compiled = [line.removeprefix("native compile ") for line in lines if line.startswith("native compile ")]
    hits = [line.removeprefix("native cache hit ") for line in lines if line.startswith("native cache hit ")]
    return {"cache_hits": len(hits), "native_compiles": len(compiled),
            "compiled_units": compiled, "reused_units": hits}


def verified_windows_reuse(clean, warm):
    compiled = Counter(clean["compiled_units"])
    reused = Counter(warm["reused_units"])
    return (bool(compiled) and all(unit for unit in compiled) and all(count == 1 for count in compiled.values())
            and not clean["reused_units"] and not warm["compiled_units"] and reused == compiled)


def measure_build(driver, command, source, image, receipt, timeout):
    result, stdout, stderr = capture((driver, *command), source, receipt, timeout, measure=True)
    sample = {key: result.get(key) for key in ("exit", "wall_seconds", "compiler_peak_bytes")}
    sample.update(native_activity(stderr, os.name == "nt"))
    if result["exit"] != 0:
        if "launch_error" in result:
            sample["failure"] = result["launch_error"]
        elif "timeout_seconds" in result:
            sample["failure"] = f"build timed out after {result['timeout_seconds']} seconds"
        else:
            diagnostic = located_error(stdout, stderr, source)
            if diagnostic is not None:
                sample["failure_diagnostic"] = diagnostic
                sample["failure"] = diagnostic["message"]
            else:
                lines = stderr.decode("utf-8", errors="replace").splitlines()
                sample["failure"] = next((line[:512] for line in lines if line.strip()),
                                         f"build exited with status {result['exit']}")
    if result["exit"] == 0 and image.is_file() and not image.is_symlink():
        sample.update(image_bytes=image.stat().st_size, image_sha256=digest(image))
    return sample


def parse_diagnostics(stderr):
    def reject_constant(value):
        raise ValueError(f"invalid JSON constant {value}")

    return json.loads(stderr.decode("utf-8"), object_pairs_hook=unique_object, parse_constant=reject_constant)


def located_error(stdout, stderr, source):
    if stdout:
        return None
    try:
        envelope = parse_diagnostics(stderr)
        if not isinstance(envelope, dict) or set(envelope) != {"diagnostics"}:
            return None
        diagnostics = envelope["diagnostics"]
        if not isinstance(diagnostics, list) or len(diagnostics) != 1:
            return None
        diagnostic = diagnostics[0]
        if not isinstance(diagnostic, dict) or diagnostic.get("severity") != "error":
            return None
        if not isinstance(diagnostic.get("code"), str) or not isinstance(diagnostic.get("message"), str):
            return None
        primary = diagnostic["primary"]
        path = Path(primary["path"]).resolve(strict=True)
        if path.suffix != ".zeo" or not any(parent.samefile(source) for parent in path.parents):
            return None
        data = path.read_bytes()
        start, end = primary["byte_start"], primary["byte_end"]
        if type(start) is not int or type(end) is not int or not 0 <= start < end <= len(data):
            return None
        if any(type(primary[field]) is not int for field in ("line", "column", "end_line", "end_column")):
            return None
        prefix = data[:start].decode("utf-8")
        selected = data[start:end].decode("utf-8")
        position = (prefix.count("\n") + 1, len(prefix.rsplit("\n", 1)[-1]) + 1)
        finish = prefix + selected
        end_position = (finish.count("\n") + 1, len(finish.rsplit("\n", 1)[-1]) + 1)
        if position != (primary["line"], primary["column"]) or end_position != (primary["end_line"], primary["end_column"]):
            return None
        return diagnostic
    except (KeyError, TypeError, ValueError, OSError):
        return None


def known_seed_limit(sample, image, seed_revision):
    diagnostic = sample.get("failure_diagnostic", {})
    return (seed_revision == SEED_REVISION and sample["exit"] == 1 and not os.path.lexists(image)
            and diagnostic.get("code") == "E0001" and diagnostic.get("message") == "generic specialization limit exceeded (256)")


def valid_build_info(result, stdout, *, self_hosted):
    if result["exit"] != 0:
        return False
    info = stdout.decode("utf-8", errors="replace").splitlines()
    if self_hosted:
        return "manifest parser: compiled Zeo" in info
    return (any(re.fullmatch(r"zeo [0-9]+\.[0-9]+\.[0-9]+[^\s]*", line) for line in info)
            and any(re.fullmatch(r"manifest parser: [a-f0-9]+", line) for line in info)
            and any(re.fullmatch(r"language surface: [a-f0-9]+", line) for line in info))


def verify_image(image, runtime, receipt, timeout):
    if not image.is_file() or image.is_symlink():
        return False
    info, stdout, _ = capture((image, "--build-info"), runtime, receipt / "image-info", timeout)
    if not valid_build_info(info, stdout, self_hosted=True):
        return False
    fixture = receipt / "smoke"
    fixture.mkdir()
    positive = fixture / "positive.zeo"
    positive.write_text("fn main() -> i32 { return 42; }\n", encoding="utf-8")
    negative = fixture / "negative.zeo"
    negative.write_text('fn main() -> i32 { return "text"; }\n', encoding="utf-8")
    exe = ".exe" if os.name == "nt" else ""
    positive_image = fixture / ("positive" + exe)
    negative_image = fixture / ("negative" + exe)
    flags = ("--runtime-root", runtime, "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system")
    build, _, _ = capture((image, "build", positive, "-o", positive_image, *flags), fixture,
                          receipt / "positive-build", timeout)
    if build["exit"] != 0 or not positive_image.is_file() or positive_image.is_symlink():
        return False
    run, stdout, stderr = capture((positive_image,), fixture, receipt / "positive-run", timeout)
    if run["exit"] != 42 or stdout or stderr:
        return False
    build, stdout, stderr = capture((image, "build", negative, "-o", negative_image, *flags,
                                     "--diagnostic-format=json"), fixture, receipt / "negative-build", timeout)
    if build["exit"] != 1 or stdout or os.path.lexists(negative_image):
        return False
    try:
        diagnostics = parse_diagnostics(stderr).get("diagnostics", [])
        return (len(diagnostics) == 1 and diagnostics[0]["code"] == "E0301" and diagnostics[0]["severity"] == "error"
                and diagnostics[0]["message"] == "expected i32, found Text")
    except (ValueError, TypeError, KeyError, AttributeError):
        return False


def native_host(out):
    host = {"output_volume": {"anchor": out.anchor, "drive": out.drive or None, "device": out.stat().st_dev,
                              "bytes": shutil.disk_usage(out).total}}
    if os.name == "nt":
        for item in os.environ.get("PATH", "").split(os.pathsep):
            if not re.match(r"^[A-Za-z]:[/\\]", item):
                continue
            compiler, linker = (Path(item) / name for name in ("cl.exe", "link.exe"))
            if compiler.is_file() and linker.is_file():
                host["actual_native_compiler"] = {"path": str(compiler), "sha256": digest(compiler),
                                                  "version": probe_command([compiler, "/Bv"])}
                host["actual_linker"] = {"path": str(linker), "sha256": digest(linker)}
                return host
        raise SystemExit("No Windows MSVC directory with both cl.exe and link.exe")
    return host


def peak_description():
    if os.name == "nt":
        return "compiler-process peak working set from GetProcessMemoryInfo"
    if platform.system() == "Linux":
        return "wait4 maximum RSS including waited-for descendants"
    return "OS-reported wait4 maximum RSS"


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
             "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system")
    exe = "zeo-dev.exe" if os.name == "nt" else "zeo-dev"
    report = {
        "source_revision": revision, "source_archive_sha256": digest(archive),
        "source_archive_bytes": archive.stat().st_size, "compiler_sha256": digest(driver),
        "seed_sha256": digest(seed), "operator_declared_seed_revision": args.seed_source_revision.lower(),
        "lock_sha256": digest(source / "compiler/package.lock"), "source_inputs": sources,
        "package_inputs": package_inputs, "require_identical_images": args.require_identical_images,
        "environment": environment(driver, args.notes), "native_host": native_host(out),
        "measurement": "wall time through executable publication",
        "peak_memory_scope": peak_description(),
        "second_sample": "warm object cache" if os.name == "nt" else "uncached repeat",
        "samples": {}, "passed": False,
    }
    summary = out / "summary.json"
    save_report(summary, report)
    for name, compiler in (("reference", seed), ("candidate", driver)):
        info, stdout, _ = capture((compiler, "--build-info"), source, out / (name + "-info"), args.timeout)
        if not valid_build_info(info, stdout, self_hosted=name == "candidate"):
            raise SystemExit(f"{name} did not report its compiler identity; see {out}")
    seed_image = out / ("seed-" + exe)
    seed_command = ("build", manifest, "-o", seed_image, *flags, "--cache-dir", out / "seed-cache",
                    "--diagnostic-format=json")
    seed_receipt = out / "seed"
    seed_sample = measure_build(seed, seed_command, source, seed_image, seed_receipt, args.timeout)
    report["seed_attempt"] = seed_sample
    save_report(summary, report)
    if seed_sample["exit"] == 0 and verify_image(seed_image, source, seed_receipt, args.timeout):
        seed_sample["status"] = "verified image"
    elif known_seed_limit(seed_sample, seed_image, args.seed_source_revision.lower()):
        seed_sample["status"] = "known specialization limit; no comparable self-build"
    else:
        raise SystemExit(f"Unexpected Rust seed failure or invalid output; see {summary}")
    save_report(summary, report)
    if inventory(source, directories=True) != sources or inventory(packages, directories=True) != package_inputs:
        raise SystemExit(f"The seed modified its recorded inputs; see {summary}")

    image = out / "output" / exe
    image.parent.mkdir()
    cache = out / "cache"
    command = ("build", manifest, "-o", image, *flags, "--runtime-root", source, "--cache-dir", cache, "--explain")
    repeat = "warm" if os.name == "nt" else "uncached-repeat"
    for label in ("clean", repeat):
        if label == repeat:
            # Move the successful output aside so the warm build must publish a fresh image.
            image.rename(out / "clean" / exe)
        receipt = out / label
        sample = measure_build(driver, command, source, image, receipt, args.timeout)
        sample["cache_bytes"] = (sum(path.stat().st_size for path in cache.rglob("*") if path.is_file())
                                 if os.name == "nt" else None)
        sample["verified_image"] = sample["exit"] == 0 and verify_image(image, source, receipt, args.timeout)
        report["samples"][label] = sample
        save_report(summary, report)
        if not sample["verified_image"]:
            raise SystemExit(f"{label} self-build failed; see {summary}")
        if inventory(source, directories=True) != sources or inventory(packages, directories=True) != package_inputs:
            raise SystemExit(f"A build modified its recorded inputs; see {summary}")
    clean, warm = (report["samples"][label] for label in ("clean", repeat))
    report["images_identical"] = clean["image_sha256"] == warm["image_sha256"]
    save_report(summary, report)
    if args.require_identical_images and not report["images_identical"]:
        raise SystemExit(f"Clean and warm compiler images differ; see {summary}")
    if os.name == "nt" and not verified_windows_reuse(clean, warm):
        raise SystemExit(f"Windows object reuse was incomplete; see {summary}")
    if digest(driver) != report["compiler_sha256"] or digest(seed) != report["seed_sha256"]:
        raise SystemExit(f"An input compiler changed during measurement; see {summary}")
    report["passed"] = True
    save_report(summary, report)
    print(summary)


if __name__ == "__main__":
    main()
