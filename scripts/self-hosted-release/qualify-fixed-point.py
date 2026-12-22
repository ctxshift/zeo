"""Qualify the two current compilers from a retained self-hosted release replay."""

import argparse
from dataclasses import replace
from hashlib import file_digest, sha256
import math
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "benchmarks"))
import compiler_differential as corpus

EXE = "zeo-dev.exe" if os.name == "nt" else "zeo-dev"
HOSTS = {
    "windows-x64": "Windows", "windows-arm64": "Windows",
    "linux-x64": "Linux", "linux-arm64": "Linux", "macos-arm64": "Darwin",
}
COUNT = 52
HEX = r"[0-9a-f]{64}"
GENERATED = re.compile(r"zeo_(?:entry\.c|program\.h|unit_[0-9]+\.c)")
FLAGS = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict",
         "--target", "zeo-dev", "--locked", "--package-cache"]
METADATA = "emission.json"
MANIFEST = "proof/manifest.json"
REPORT = "proof/report.json"
PRODUCER = "zeo_executable_sha256"
PROOF_CASES = {step.name for step in corpus.corpus() if step.artifact == "proof"}
PROVENANCE_CONTROLS = ("manifest-producer", "report-producer", "manifest-digest")
PROOF_CONTROLS = (*PROVENANCE_CONTROLS, "proof-metadata", "proof-json-bytes", "lean-bytes")
ERRORS = (OSError, ValueError, subprocess.SubprocessError)
PROOF_ERRORS = (*ERRORS, AttributeError)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def checked_copy(source, destination, expected):
    require(source.is_file() and not source.is_symlink() and digest(source) == expected,
            f"Digest mismatch or missing regular file: {source}")
    shutil.copy2(source, destination)
    require(digest(destination) == expected, f"Copied bytes changed: {source}")


def read_receipt(path):
    receipt = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        key, equal, value = line.partition("=")
        require(equal and key and value and key not in receipt, f"Invalid receipt line in {path.name}")
        receipt[key] = value
    require(re.fullmatch(r"[0-9a-f]{40}", receipt.get("revision", "")), "Invalid source revision in receipt")
    require(receipt.get("host") in HOSTS, "Missing or invalid host in receipt")
    for key in ("source_archive_sha256", "stage0_archive_sha256", "compiler_lock_sha256",
                "fixed_point_sha256", "stage0_sha256", "stage1_sha256", "stage2_sha256"):
        require(re.fullmatch(HEX, receipt.get(key, "")), f"Invalid receipt digest: {key}")
    return receipt


def generated_files(directory):
    require(directory.is_dir(), f"Missing generated directory: {directory}")
    files = corpus.inventory(directory, directories=True)
    names = files.keys()
    require({"zeo_entry.c", "zeo_program.h"} <= names and any(n.startswith("zeo_unit_") for n in names)
            and all(GENERATED.fullmatch(n) and files[n]["bytes"] > 0 for n in names),
            f"Unexpected generated C inputs: {directory}")
    return files


def stage_inventory(path, files):
    expected = "".join(f"{files[name]['sha256']}  {name}\n" for name in sorted(files))
    data = path.read_bytes()
    require(data.decode("utf-8").replace("\r\n", "\n") == expected, f"C inventory does not match {path.name}")
    return sha256(data).hexdigest()


def emission_commands(path):
    # install.cmake logs the actual argv as a CMake list. Keep its original
    # root coherent even when the completed replay is transferred elsewhere.
    commands = [line[3:].split(";") for line in path.read_text(encoding="utf-8", errors="replace").splitlines()
                if line.startswith("-- ") and ";emit-c;" in line]
    require(len(commands) == 3, "Expected three current-source emissions in install.stdout")
    seed = Path(commands[0][0])
    require(seed.is_absolute() and len(seed.parents) >= 3, "Installer did not log absolute emission paths")
    original_build = seed.parents[2]
    normalized = {}
    for producer, command in enumerate(commands):
        expected = [str(original_build / f"stage{producer}/bin" / EXE), "emit-c",
                    str(original_build / "bundle/compiler/package.toml"),
                    str(original_build / f"stage{producer + 1}-c"), *FLAGS,
                    str(original_build / "bundle/packages")]
        if os.name == "nt":
            command = [os.path.normcase(arg) if index in (0, 2, 3, len(expected) - 1) else arg
                       for index, arg in enumerate(command)]
            expected = [os.path.normcase(arg) if index in (0, 2, 3, len(expected) - 1) else arg
                        for index, arg in enumerate(expected)]
        require(command == expected, f"Unexpected Stage {producer} emission command")
        normalized[producer] = ["<producer>", command[1], "bundle/compiler/package.toml", "<generated>",
                                *command[4:-1], "bundle/packages"]
    return normalized


def mismatches(reference, candidate):
    left = corpus.inventory(reference, directories=True)
    right = corpus.inventory(candidate, directories=True)
    return [name for name in sorted(left.keys() | right.keys()) if left.get(name) != right.get(name)
            or (name in left) != (name in right)]


def controls(reference, candidate, evidence):
    scratch = evidence.parent / "control-work"
    shutil.copytree(candidate, scratch)
    unit = min((scratch / "generated-c").glob("zeo_unit_*.c"),
               key=lambda path: (path.stat().st_size, path.name))
    checks = {}
    for label, path in (("c-unit", unit), ("header", scratch / "generated-c/zeo_program.h"),
                        ("metadata", scratch / METADATA)):
        relative = path.relative_to(scratch).as_posix()
        original = path.read_bytes()
        if label == "metadata":
            # Change a valid deterministic field without corrupting JSON syntax.
            altered = corpus.parse_json(original)
            altered["argv"][altered["argv"].index("--runtime-checks") + 1] = "off"
            path.write_bytes(corpus.report_bytes(altered))
        else:
            path.write_bytes(original + b"\n/* deliberate qualification mismatch */\n")
        shutil.copy2(path, evidence / f"control-{path.name}")
        actual = mismatches(reference, scratch)
        checks[label] = {"changed": relative, "mismatches": actual, "rejected": actual == [relative]}
        path.write_bytes(original)
    return checks


def verify_emissions(build, replay_evidence, evidence, receipt, package_inputs, report):
    argv = emission_commands(replay_evidence / "install.stdout")
    shutil.copy2(replay_evidence / "install.stdout", evidence / "install.stdout")
    for producer in (1, 2):
        stage = f"stage{producer}"
        emitted = f"stage{producer + 1}-c"
        source = build / emitted
        inventory = build / f"{emitted}.sha256"
        files = generated_files(source)
        retained_inventory = evidence / inventory.name
        shutil.copy2(inventory, retained_inventory)
        inventory_hash = stage_inventory(retained_inventory, files)
        report["stages"][stage]["inventory_sha256"] = inventory_hash
        require(inventory_hash == receipt["fixed_point_sha256"],
                f"{inventory.name} raw digest does not match fixed_point_sha256 in receipt")
        destination = evidence / f"{stage}-emission"
        destination.mkdir()
        shutil.copytree(source, destination / "generated-c")
        require(generated_files(destination / "generated-c") == files, f"{emitted}: copy changed emitted files")
        metadata = {key: receipt[key] for key in ("revision", "host", "source_archive_sha256",
                                                    "stage0_archive_sha256", "compiler_lock_sha256")}
        metadata.update(argv=argv[producer], package_inventory_sha256=corpus.file_inventory_sha256(package_inputs),
                        source_manifest_sha256=digest(build / "bundle/compiler/package.toml"))
        (destination / METADATA).write_bytes(corpus.report_bytes(metadata))
        report["stages"][stage].update(
            emitted_tree=emitted, files=files,
            metadata_sha256=digest(destination / METADATA),
        )
    first, second = (evidence / f"stage{number}-emission" for number in (1, 2))
    report["emission_mismatches"] = mismatches(first, second)
    if not report["emission_mismatches"]:
        report["corruption_controls"] = controls(first, second, evidence)


def mask_digest(data, field, identity, count):
    field_value = rb'("' + field.encode() + rb'"\s*:\s*")' + identity.encode() + rb'(")'
    masked, matches = re.subn(field_value, lambda match: match[1] + b"x" * 64 + match[2], data)
    require(matches == count, f"Unexpected number of proof provenance fields: {field}")
    return masked


def verify_proof(output, observation, identity):
    files = corpus.inventory(output)
    require(files == observation.files, "Retained proof files differ from the corpus observation")
    # Reuse the strict corpus's manifest and report validation. The current
    # report can also carry the executable digest in its outer envelope.
    payload = corpus.proof_payload(output, files, identity)
    canonical_report = corpus.parse_json(payload[REPORT])
    has_envelope_sha = PRODUCER in canonical_report
    require(not has_envelope_sha or canonical_report.pop(PRODUCER) == identity,
            "Proof report producer provenance mismatch")
    manifest = (output / MANIFEST).read_bytes()
    report = (output / REPORT).read_bytes()
    masked_report = mask_digest(report, PRODUCER, identity, 1 + has_envelope_sha)
    masked_report = mask_digest(masked_report, "manifest_sha256", digest(output / MANIFEST), 1)
    payload[MANIFEST] = (payload[MANIFEST], mask_digest(manifest, PRODUCER, identity, 1))
    payload[REPORT] = (corpus.canonical_json(canonical_report), masked_report)
    return replace(observation, proof_payload=payload)


def verify_proof_controls(output, baseline, identity, evidence, name):
    checks = {}
    wrong = ("1" if identity[0] == "0" else "0") * 64
    for label in PROOF_CONTROLS:
        altered = evidence / "proof-controls" / name / label
        shutil.copytree(output, altered)
        manifest = altered / MANIFEST
        report = altered / REPORT
        document = corpus.parse_json(report.read_bytes())
        if label == "manifest-producer":
            inputs = corpus.parse_json(manifest.read_bytes())
            inputs[PRODUCER] = wrong
            corpus.save(manifest, inputs)
            document["inputs"] = inputs
            document["manifest_sha256"] = digest(manifest)
        elif label == "report-producer":
            document[PRODUCER] = wrong
        elif label == "manifest-digest":
            document["manifest_sha256"] = "0" * 64
        elif label == "proof-metadata":
            document["qualification_control"] = True
        if label in (*PROVENANCE_CONTROLS, "proof-metadata"):
            corpus.save(report, document)
        elif label == "proof-json-bytes":
            report.write_bytes(report.read_bytes() + b"\n")
        else:
            lean = altered / "proof/Obligations.lean"
            lean.write_bytes(lean.read_bytes() + b"\n")
        candidate = replace(baseline, files=corpus.inventory(altered))
        try:
            candidate = verify_proof(altered, candidate, identity)
        except (ValueError, AttributeError) as error:
            checks[label] = {"rejected": label in PROVENANCE_CONTROLS and "provenance" in str(error),
                             "error": str(error)}
        else:
            comparison = corpus.compare({name: baseline}, {name: candidate}, {name: "proof"},
                                        cross_implementation=True)
            checks[label] = {"rejected": label not in PROVENANCE_CONTROLS
                             and comparison["mismatches"] == {name: ["files"]},
                             "mismatches": comparison["mismatches"]}
    return checks


def compare_lanes(observations, evidence, receipt, report):
    first, kinds_first = observations["stage1"]
    second, kinds_second = observations["stage2"]
    kinds = {**kinds_first, **kinds_second}
    report["raw_corpus"] = corpus.compare(first, second, kinds)
    proof_errors = report["proof_errors"] = {}
    checks = report["proof_controls"] = {}
    validated = {}
    for stage, values in (("stage1", first), ("stage2", second)):
        validated[stage] = dict(values)
        identity = receipt[f"{stage}_sha256"]
        for name in sorted(PROOF_CASES & values.keys()):
            if values[name].proof_payload is None:
                proof_errors[f"{stage}/{name}"] = "Corpus did not validate the proof export"
                continue
            output = evidence / f"{stage}-corpus/outputs" / name
            try:
                checked = verify_proof(output, values[name], identity)
                validated[stage][name] = checked
                if stage == "stage2":
                    checks[name] = verify_proof_controls(output, checked, identity, evidence, name)
            except PROOF_ERRORS as error:
                proof_errors[f"{stage}/{name}"] = str(error)
    different_producers = receipt["stage1_sha256"] != receipt["stage2_sha256"]
    report["corpus"] = corpus.compare(validated["stage1"], validated["stage2"], kinds,
                                      cross_implementation=different_producers and not proof_errors)
    report["corpus"]["artifact_kinds_match"] = kinds_first == kinds_second


def run_lanes(output, evidence, build, payload, receipt, report, timeout):
    fixtures = output / "fixtures"
    inputs = corpus.prepare_fixtures(fixtures)
    report["fixtures"] = inputs
    runtime = output / "tool/share/zeo"
    shutil.copytree(payload / "source", runtime / "source")
    shutil.copytree(payload / "packages", runtime / "packages")
    shutil.copy2(payload / "distribution.json", runtime)
    require(corpus.inventory(runtime / "packages", directories=True) == report["packages"], "Copied offline packages changed")
    runtime_inputs = corpus.inventory(runtime, directories=True)
    report["runtime_payload_sha256"] = corpus.file_inventory_sha256(runtime_inputs)
    compiler = output / "tool/bin" / EXE
    compiler.parent.mkdir()
    observations = {}
    for stage in ("stage1", "stage2"):
        source = build / stage / "bin" / EXE
        identity = receipt[f"{stage}_sha256"]
        lane = report["stages"][stage]
        archived = output / f"{stage}-corpus"
        try:
            checked_copy(source, compiler, identity)
            result, _, _ = corpus.capture((compiler, "--build-info"), output, evidence / f"{stage}-info", timeout)
            require(result["exit"] == 0, f"{stage} --build-info failed")
            values, failures, kinds = corpus.replay(compiler, output, archived.name, fixtures, inputs,
                                                    runtime / "packages", timeout)
            lane.update(observations=len(values), observation_names=sorted(values), corpus_failures=failures,
                        c_inventory_sha256={name: corpus.file_inventory_sha256(value.files)
                                            for name, value in values.items() if kinds[name] == "c"})
            require(corpus.inventory(runtime, directories=True) == runtime_inputs, "Runtime payload changed")
            require(digest(compiler) == digest(source) == identity, f"{stage} compiler changed during corpus")
            observations[stage] = values, kinds
        except ERRORS as error:
            lane["error"] = str(error)
        finally:
            if archived.is_dir():
                retained = evidence / archived.name
                retained.mkdir()
                for name in ("evidence", "outputs", "runtime-cases"):
                    if (archived / name).is_dir():
                        (archived / name).rename(retained / name)
    if len(observations) == 2:
        compare_lanes(observations, evidence, receipt, report)


def qualify(args, output, evidence, report):
    replay = args.replay.resolve(strict=True)
    build, replay_evidence = replay / "build", replay / "evidence"
    payload = replay / "active/share/zeo"
    receipt_path = build / "receipt.txt"
    shutil.copy2(receipt_path, evidence / "receipt.txt")
    receipt = read_receipt(receipt_path)
    report["receipt"] = receipt
    require(receipt["host"] == args.host and HOSTS[args.host] == platform.system()
            and receipt["revision"] == args.revision and receipt["source_archive_sha256"] == args.archive_sha256,
            "Replay host, source revision or archive digest does not match the declared candidate")
    require((replay_evidence / "install.exit").read_text(encoding="utf-8").strip() == "0",
            "The installer did not record a successful exit")
    require(receipt_path.read_bytes() == (payload / "receipt.txt").read_bytes(),
            "Installed receipt differs from build receipt")
    require(digest(payload / "stage2-c.sha256") == receipt["fixed_point_sha256"],
            "Installed fixed-point inventory digest mismatch")
    distribution = build / "bundle/distribution.json"
    require(distribution.read_bytes() == (payload / "distribution.json").read_bytes(),
            "Installed distribution manifest differs from the bundle")
    shutil.copy2(distribution, evidence / distribution.name)
    metadata = corpus.parse_json(distribution.read_bytes())
    require(isinstance(metadata, dict) and metadata.get("format") == 1 and metadata.get("host") == args.host
            and metadata.get("revision") == args.revision
            and metadata.get("lock_sha256") == receipt["compiler_lock_sha256"]
            and metadata.get("stage0_sha256") == receipt["stage0_archive_sha256"],
            "Distribution manifest does not match the release receipt")
    lock = "compiler/package.lock"
    require(digest(build / "bundle" / lock) == digest(payload / "source" / lock) == receipt["compiler_lock_sha256"],
            "Compiler lock differs from the release receipt")
    packages = corpus.inventory(payload / "packages", directories=True)
    archive_files = metadata.get("payload")
    require(isinstance(archive_files, dict), "Missing distribution payload inventory")
    package_hashes = {f"packages/{name.rstrip('/')}": info["sha256"] if info else "directory"
                      for name, info in packages.items()}
    require(packages and packages == corpus.inventory(build / "bundle/packages", directories=True)
            and package_hashes == {name: value for name, value in archive_files.items() if name.startswith("packages/")},
            "Offline package cache differs from the verified distribution")
    report["packages"] = packages
    source_inputs = corpus.inventory(payload / "source", directories=True)
    source_hashes = {name.rstrip("/"): info["sha256"] if info else "directory"
                     for name, info in source_inputs.items()}
    prefixes = ("compiler", "src", "verification")
    require(source_hashes == {name: value for name, value in archive_files.items()
                              if name.partition("/")[0] in prefixes},
            "Installed source payload differs from the verified distribution")
    manifest = "compiler/package.toml"
    require(digest(build / "bundle" / manifest) == source_hashes.get(manifest),
            "Bundled compiler manifest differs from the verified distribution")
    for stage in ("stage1", "stage2"):
        identity = digest(build / stage / "bin" / EXE)
        report["stages"][stage] = {"producer_sha256": identity}
        require(identity == receipt[f"{stage}_sha256"], f"{stage} binary digest differs from receipt")
    require(digest(replay / "active/bin" / EXE) == receipt["stage2_sha256"],
            "Published compiler is not the rebuilt Stage 2 executable")
    try:
        verify_emissions(build, replay_evidence, evidence, receipt, packages, report)
    except ERRORS as error:
        report["emission_error"] = str(error)
    run_lanes(output, evidence, build, payload, receipt, report, args.timeout)


def accepted(report):
    comparison = report.get("corpus", {})
    checks = report.get("corruption_controls", {})
    proof_checks = report.get("proof_controls", {})
    return (
        "error" not in report and "emission_error" not in report and report.get("emission_mismatches") == []
        and set(checks) == {"c-unit", "header", "metadata"} and all(check["rejected"] for check in checks.values())
        and set(report["stages"]) == {"stage1", "stage2"}
        and all("error" not in lane and lane.get("observations") == COUNT and lane.get("corpus_failures") == []
                for lane in report["stages"].values())
        and report.get("proof_errors") == {} and set(proof_checks) == PROOF_CASES
        and all(set(cases) == set(PROOF_CONTROLS) and all(check["rejected"] for check in cases.values())
                for cases in proof_checks.values())
        and comparison.get("artifact_kinds_match") and comparison.get("mismatches") == {}
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--replay", type=Path, required=True, help="retained replay with build, active and evidence")
    parser.add_argument("--output", type=Path, required=True, help="fresh scratch directory for this host")
    parser.add_argument("--host", choices=HOSTS, required=True)
    parser.add_argument("--revision", required=True, help="full candidate commit")
    parser.add_argument("--archive-sha256", required=True, help="authenticated source archive digest")
    parser.add_argument("--timeout", type=float, default=300, help="per-corpus-command timeout in seconds")
    args = parser.parse_args()
    args.revision = args.revision.lower()
    args.archive_sha256 = args.archive_sha256.lower()
    if not re.fullmatch(r"[0-9a-f]{40}", args.revision) or not re.fullmatch(HEX, args.archive_sha256):
        parser.error("expected a full commit ID and SHA-256")
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("timeout must be finite and positive")
    output = args.output.resolve()
    if output.is_relative_to(args.replay.resolve()):
        parser.error("place the qualification output outside the retained replay")
    evidence = output / "evidence"
    try:
        output.mkdir(parents=True)
        evidence.mkdir()
    except OSError as error:
        parser.error(f"could not create fresh qualification output: {error}")
    report = {
        "format": 1, "matrix": corpus.MATRIX, "required_observations": COUNT,
        "declared": {"host": args.host, "revision": args.revision, "archive_sha256": args.archive_sha256},
        "host_environment": {"system": platform.system(), "machine": platform.machine(),
                             "python": platform.python_version(),
                             "native": {name: os.environ[name] for name in
                                        ("CC", "SDKROOT", "WindowsSDKVersion", "VCToolsVersion")
                                        if name in os.environ}},
        "stages": {},
    }
    try:
        qualify(args, output, evidence, report)
    except ERRORS as error:
        report["error"] = str(error)
    report["passed"] = bool(accepted(report))
    summary = evidence / "fixed-point.json"
    corpus.save_report(summary, report)
    print(f"{'PASS' if report['passed'] else 'FAIL'} current release fixed point: {summary}")
    return int(not report["passed"])


if __name__ == "__main__":
    raise SystemExit(main())
