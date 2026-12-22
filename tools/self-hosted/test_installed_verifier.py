"""Exercise installed Zeo verification against the pinned Lean distribution."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

from proof_contracts import checked_contracts
from proof_model import Model, Program, VerificationError
from zeo_verify import attempt, attempt_lock


ROOT = Path(__file__).resolve().parents[2]
PAIRED = ROOT / "verification/lean/tests/paired-laws"
LAW_PACKAGE = ROOT / "verification/lean/tests/package-laws/package.toml"
SEMANTICS = ROOT / "verification/lean"


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def cli(args, tag, source, *options, action="export", environment=None, edit=None, lean=None):
    output = args.out / tag
    command = [
        str(args.frontend), "verify", action, str(source), *map(str, options), "-o", str(output),
    ]
    if action != "export":
        command.extend(["--lean", str(args.lean if lean is None else lean)])
    started = time.monotonic()
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=environment or args.env, cwd=ROOT) as child:
        observed = False
        if edit:
            deadline = time.monotonic() + 100
            while child.poll() is None and time.monotonic() < deadline:
                try:
                    observed = edit(output)
                except (FileNotFoundError, PermissionError):
                    pass
                if observed:
                    break
                time.sleep(0.01)
        out, err = child.communicate(timeout=180)
    report_path = output / "report.json"
    report = json.loads(report_path.read_bytes()) if report_path.exists() else {}
    receipt = {"command": command, "cwd": str(ROOT), "path": (environment or args.env)["PATH"],
               "exit": child.returncode, "mutation_observed": observed, "seconds": time.monotonic() - started,
               "stdout": out.decode(errors="replace"), "stderr": err.decode(errors="replace")}
    (args.out / (tag + ".json")).write_text(json.dumps(receipt, indent=2), encoding="utf-8")
    if edit:
        require(observed, f"{tag}: missed the mutation window")
    return child.returncode, report, err


def failed(result, label):
    code, report, stderr = result
    message = report.get("failure", {}).get("message")
    require(code == 1 and report.get("state") == "failed" and "used_axioms" in report
            and report["used_axioms"] is None and message and stderr.strip()
            and not any(report.get(key) for key in ("theorem_axioms", "translation_theorem_axioms",
                                                    "candidate_theorem_axioms")),
            f"{label}: expected failed report without audit")


def python_contract_rows(args):
    source = ROOT / "examples/verified-parity/package.toml"
    result = subprocess.run([str(args.frontend), "checked-proof", str(source), "--mode", "build"],
                            cwd=ROOT, env=args.env, capture_output=True, timeout=30)
    require(result.returncode == 0, f"contract report failed: {result.stderr!r}")
    report = result.stdout.decode()
    rows = report.split("\n")
    contracts = [row for row in rows if row.startswith("contract\t")]
    require(contracts and all(len(row.split("\t")) == 7 for row in contracts), "missing contract clause offsets")
    previous = "\n".join(row.rsplit("\t", 2)[0] if row.startswith("contract\t") else row for row in rows)
    programs = [Program(checked, source) for checked in (report, previous)]
    outcomes = [checked_contracts(program, Model(program), True) for program in programs]
    require(outcomes[0] == outcomes[1], "the two checked contract row layouts changed Python proof generation")
    require({item["kind"] for item in outcomes[0][0]} ==
            {"requires_witness", "total_correctness", "caller_precondition"}, "missing Python contract goal")
    row = contracts[0]
    fields = row.split("\t")
    for malformed in (
        [*fields[:2], "invalid", *fields[3:5]],
        [*fields[:5], "invalid", fields[6]],
        [*fields[:5], "-", fields[6]],
    ):
        try:
            Program(report.replace(row, "\t".join(malformed)), source)
        except VerificationError:
            continue
        raise AssertionError(f"Python verifier accepted a malformed {len(malformed) - 1}-field contract row")


def source_proof_failures(args):
    example = ROOT / "examples/verified-parity"
    cases = (
        ("false-law", "laws/roundtrip/check.zeo", b"== value", b"!= value", b"ensures(",
         ("--target", "roundtrip"), 'law "flag_round_trip": unresolved law property'),
        ("unmet-call", "encode/flag.zeo", b"next_code(bit(value))", b"next_code(2)", b"next_code(2)",
         ("--contracts", "--total"), "unresolved caller precondition for 'flag' calling '"),
    )
    for tag, local_source, before, after, token, flags, expected in cases:
        package = args.out / f"{tag}-package"
        shutil.copytree(example / "src", package / "src")
        manifest = package / "package.toml"
        shutil.copyfile(example / "package.toml", manifest)
        source = package / "src" / local_source
        contents = source.read_bytes()
        require(contents.count(before) == 1, f"{tag}: fixture changed")
        contents = contents.replace(before, after)
        source.write_bytes(contents)
        code, export, _ = cli(args, f"{tag}-export", manifest, *flags)
        require(code == 0, f"{tag}: fixture did not export")
        terms = package / "proofs"
        terms.mkdir()
        for law in export["inputs"]["laws"]:
            for suffix in (".lean", ".witness.lean"):
                proof = law["selector"]["declaration"] + suffix
                shutil.copyfile(example / "proofs" / proof, terms / f"law-{law['id']}{suffix}")
        for contract in export["inputs"].get("contracts", []):
            proof = f"{contract['selector']['declaration']}.{contract['kind']}.lean"
            shutil.copyfile(example / "proofs" / proof, terms / contract["proof"])
        result = cli(args, tag, manifest, *flags, "--proofs", terms, action="check")
        failed(result, tag)
        errors = [row for row in result[1]["failure"]["diagnostics"] if row["primary"]]
        require(len(errors) == 1, f"{tag}: expected one source diagnostic, got {errors}")
        error = errors[0]
        position = contents.index(token)
        prefix = contents[:position].decode()
        line, column = prefix.count("\n") + 1, len(prefix.rsplit("\n", 1)[-1]) + 1
        path = Path(local_source)
        logical = ".".join(path.parent.parts) + "/" + path.name
        primary = error["primary"]
        require(error["message"].startswith(expected) and primary["path"].startswith("verified-parity@editable:")
                and primary["path"].rsplit(":", 1)[-1] == logical
                and (primary["byte_start"], primary["line"], primary["column"]) == (position, line, column),
                f"{tag}: proof failure points to the wrong source location: {error}")
        if tag == "unmet-call":
            require(error["message"].endswith(":encode/flag.zeo#next_code'"), f"{tag}: missing resolved callee")
        require(f"{primary['path']}:{line}:{column}:".encode() in result[2] and error["message"].encode() in result[2]
                and b'{"fileName":' not in result[2] and b"Lean rejected verification input [E9000]" not in result[2],
                f"{tag}: human output did not render the mapped proof failure")
        require(".lean:3:16:" in result[1]["failure"]["message"], f"{tag}: Lean proof coordinates were lost")
        require(not (args.out / tag / "Proofs.lean").exists(), f"{tag}: rejected proof was published")
        structured = cli(args, f"{tag}-json", manifest, *flags, "--proofs", terms,
                         "--diagnostic-format=json", action="check")
        failed(structured, f"{tag}-json")
        require(json.loads(structured[2])["diagnostics"] == structured[1]["failure"]["diagnostics"],
                f"{tag}: JSON CLI output omitted the mapped proof failure")


def missing_and_empty_contract_terms(args):
    fixture = ROOT / "verification/lean/tests/native-contracts"
    for label, suffix, empty, site in (
        ("contract-missing", "call0.lean", False, (25, 16)),
        ("contract-empty", "706f736974697665_requires.lean", True, (19, 32)),
    ):
        directory = args.out / f"{label}-proofs"
        directory.mkdir()
        omitted = []
        for source in sorted((fixture / "proofs").glob("*.lean")):
            target = directory / source.name
            if source.name.endswith(suffix):
                omitted.append(source.name)
                if empty:
                    target.write_bytes(b"")
            else:
                shutil.copyfile(source, target)
        require(len(omitted) == 1, f"{label}: proof fixture changed")
        result = cli(args, label, fixture / "input.zeo", "--contracts", "--proofs", directory,
                     action="check", lean=directory / "missing-lean")
        failed(result, label)
        primary = result[1]["failure"]["diagnostics"][0]["primary"]
        line, column = site
        require(primary["path"] == "input.zeo" and (primary["line"], primary["column"]) == site
                and f"input.zeo:{line}:{column}:".encode() in result[2]
                and omitted[0].encode() in result[2],
                f"{label}: proof input error did not point to its checked source")


def external_proof_term_diagnostics(args):
    fixture = ROOT / "examples/verified-occupancy"
    source = fixture / "src/app/occupancy.zeo"
    for blank in (False, True):
        name = "external-empty" if blank else "external-missing"
        directory = args.out / f"{name}-proofs"
        directory.mkdir()
        if blank:
            (directory / "law-arrival.lean").write_bytes(b" \r\n")
        message = 'law "arrival": ' + ("empty proof law-arrival.lean" if blank else "cannot read proof law-arrival.lean")
        for format in ("human", "json"):
            label = f"{name}-{format}"
            flags = ("--diagnostic-format=json",) if format == "json" else ()
            result = cli(args, label, source, "--laws", fixture / "laws.toml", "--proofs", directory, *flags,
                         action="check", lean=directory / "missing-lean")
            failed(result, label)
            rows = result[1]["failure"]["diagnostics"]
            require(len(rows) == 1 and rows[0]["primary"] is None and rows[0]["message"].startswith(message),
                    f"{label}: report lost the complete external proof error")
            if format == "json":
                require(json.loads(result[2])["diagnostics"] == rows, f"{label}: CLI/report diagnostic mismatch")
            else:
                require(result[2].splitlines() == [f'error: {rows[0]["message"]} [{rows[0]["code"]}]'.encode()],
                        f"{label}: unlocated diagnostic printed more than once")


def external_suggestion_continuation(args):
    fixture = args.out / "conditional-then-total-source"
    fixture.mkdir()
    source = fixture / "input.zeo"
    laws = fixture / "laws.toml"
    source.write_bytes(b"fn bump(x: i8) -> i8 { return x + 1; }\nfn main() -> i32 { return 0; }\n"
                       b"fn route(x: i8, up: bool) -> i8 { if up { return x + 1; } return x - 1; }\n")
    laws.write_bytes(b'schema = 1\n[[law]]\nid = "bump"\nsource = "input.zeo"\nfunction = "bump"\n'
                     b'parameters = [{name = "x", type = "i8"}]\nresult = "i8"\nmode = "conditional"\n'
                     b'requires = "True"\nensures = "toInt result = toInt x + 1"\n'
                     b'[[law]]\nid = "route"\nsource = "input.zeo"\nfunction = "route"\n'
                     b'parameters = [{name = "x", type = "i8"}, {name = "up", type = "bool"}]\n'
                     b'result = "i8"\nmode = "total"\nrequires = "if up then toInt x < 127 else -128 < toInt x"\n'
                     b'ensures = "toInt result = (if up then toInt x + 1 else toInt x - 1)"\n')
    tag = "conditional-then-total"
    code, report, _ = cli(args, tag, source, "--laws", laws, action="suggest")
    require(code == 0 and report.get("state") == "suggested" and report.get("used_axioms") is None,
            "an exhausted conditional suggestion interrupted the audit")
    require(report["unresolved_theorems"] == ["ZeoProofs.law_bump.property"],
            "the exhausted property was published or later obligations were skipped")
    require(set(report["candidate_theorem_axioms"]) == {
        "ZeoProofs.law_bump.hasInput", "ZeoProofs.law_route.property", "ZeoProofs.law_route.hasInput",
    }, "published candidates were not audited individually")
    directory = args.out / tag / "candidates"
    published = {path.name: sha256(path.read_bytes()).hexdigest() for path in directory.iterdir()}
    require(set(published) == {"law-bump.witness.lean", "law-route.lean", "law-route.witness.lean"}
            and published == report["candidates"], "candidate inventory differed from the audited receipt")


def witness_diagnostic(args):
    root = args.out / "witness-diagnostic-input"
    root.mkdir()
    source = root / "input.zeo"
    data = b"law empty() requires(false) ensures(true);\nfn main() -> i32 { return 0; }\n"
    source.write_bytes(data)
    code, export, _ = cli(args, "witness-diagnostic-export", source)
    require(code == 0, "witness fixture did not export")
    term = export["inputs"]["laws"][0]["id"]
    (root / f"law-{term}.lean").write_text("by exact True.intro\n", encoding="utf-8")
    (root / f"law-{term}.witness.lean").write_text("by decide\n", encoding="utf-8")
    result = cli(args, "witness-diagnostic", source, "--proofs", root, "--diagnostic-format=json", action="check")
    failed(result, "witness-diagnostic")
    errors = [row for row in json.loads(result[2])["diagnostics"] if row["primary"]]
    require(len(errors) == 1 and errors[0]["primary"]["byte_start"] == data.index(b"requires")
            and errors[0]["message"] == 'law "empty": unresolved input witness',
            f"invalid law witness did not point to requires: {errors}")
    (root / f"law-{term}.witness.lean").write_text("by sorry\n", encoding="utf-8")
    rejected = cli(args, "witness-generated-position", source, "--proofs", root, action="check")
    failed(rejected, "witness-generated-position")
    message = rejected[1]["failure"]["message"]
    require("Proofs.lean:" in message and "verification terms cannot use sorry" in message
            and b"input.zeo:1:13:" in rejected[2],
            f"generated proof diagnostic lost Lean or Zeo location: {message}")


def lock_contention(args):
    message = b"another verification attempt owns this output directory"
    source = PAIRED / "input.zeo"
    tag = "python-owns-lock"
    output = args.out / tag
    output.mkdir()
    progress = b'{"state":"in_progress","used_axioms":null}\n'
    report = output / "report.json"
    with attempt(output):
        report.write_bytes(progress)
        exit_code, _, stderr = cli(args, tag, source)
        require(exit_code == 1 and message in stderr and report.read_bytes() == progress,
                "Installed verifier published over an active Python attempt")
    require((output / ".zeo-verify.lock").is_file() and not (output / ".zeo-proof.lock").exists(),
            "Fresh Python output used a separate lock path")

    def python_export(output):
        command = [sys.executable, "-B", str(ROOT / "tools/self-hosted/zeo_verify.py"),
                   "--frontend", str(args.frontend), "verify", "export", str(source), "-o", str(output)]
        return subprocess.run(command, cwd=ROOT, env=args.env, capture_output=True, timeout=30)

    legacy = args.out / "legacy-owns-lock"
    legacy.mkdir()
    with attempt_lock(legacy / ".zeo-proof.lock"):
        rejected = python_export(legacy)
        require(rejected.returncode == 1 and message in rejected.stderr and not (legacy / "report.json").exists(),
                "Python verifier ignored an existing lock held by a legacy writer")

    def compete(output):
        report = output / "report.json"
        snapshot = report.read_bytes()
        if json.loads(snapshot)["state"] != "in_progress":
            return False
        rejected = python_export(output)
        require(rejected.returncode == 1 and message in rejected.stderr and report.read_bytes() == snapshot,
                "Python verifier published over an active installed attempt")
        return True

    exit_code, verified, _ = cli(args, "installed-owns-lock", source, "--proofs", PAIRED / "proofs",
                                 action="check", edit=compete)
    require(exit_code == 0 and verified.get("state") == "verified",
            "Installed verifier did not complete after rejecting the competing Python process")


def integrity(args):
    def mutated(result, label):
        failed(result, label)
        expected = "staged verification input changed during verification"
        require(result[1]["failure"]["message"] == expected and expected.encode() in result[2],
                f"{label}: expected the staged input change diagnostic")

    def stage(output):
        audits = list(output.glob(".zeo-build-*/Audit.lean"))
        if not audits:
            return False
        audits[0].with_name("Proofs.lean").write_bytes(b"-- replacement after elaboration\n")
        return True

    def candidates(output):
        for file in output.glob(".zeo-build-*/candidates/*.lean"):
            if file.stat().st_size:
                file.write_bytes(b"-- replacement after elaboration\n")
                return True
        return False

    def run_stage():
        mutated(cli(args, "stage", PAIRED / "input.zeo", "--proofs", PAIRED / "proofs",
                   action="check", edit=stage), "stage")
        require(not (args.out / "stage/Proofs.lean").exists(), "replaced proof was published")

    def run_candidates():
        mutated(cli(args, "stage-candidates", PAIRED / "input.zeo", action="suggest", edit=candidates),
               "stage-candidates")
        require(not list((args.out / "stage-candidates").glob("candidates/*.lean")),
                "replaced candidate was published")

    def run_late():
        semantics = args.out / "semantics"
        shutil.copytree(SEMANTICS, semantics, ignore=shutil.ignore_patterns("tests", ".lake"))

        def edit(output):
            stages = list(output.glob(".zeo-build-*/EquivalenceAudit.olean"))
            if not stages:
                return False
            # The audit has already printed its marker when Lean writes the
            # .olean. The checked frontend replay next truncates this stream.
            with (stages[0].parent / ".stdout").open("rb") as stream:
                if stream.read(len(b"proof-program")) not in (b"", b"proof-program"):
                    return False
            with (semantics / "Zeo.lean").open("ab") as file:
                file.write(b"\n-- revision after elaboration\n")
            return True

        mutated(cli(args, "late", PAIRED / "input.zeo", "--proofs", PAIRED / "proofs", action="check",
                   environment={**args.env, "ZEO_VERIFY_SEMANTICS": str(semantics)}, edit=edit), "late")

    with ThreadPoolExecutor(max_workers=3) as workers:
        futures = [workers.submit(test) for test in (run_stage, run_candidates, run_late)]
        failures = [future.exception() for future in futures if future.exception()]
    require(not failures, " | ".join(map(str, failures)))


def surface(args):
    def test(label, condition):
        try:
            condition()
        except (AssertionError, ValueError, KeyError) as problem:
            failures.append(f"{label}: {problem}")

    failures = []
    source = ROOT / "examples/verified-occupancy/src/app/occupancy.zeo"
    base = (ROOT / "examples/verified-occupancy/laws.toml").read_text(encoding="utf-8")
    variants = {
        "unicode": (base.replace("255", r"25\u0035 /- \u03B1 \U0001F642 -/"), 0),
        "multiline": (base.replace('"toInt occupied < 255"', '"""\n toInt occupied < 255"""'), 0),
        "continued-multiline": (base.replace('"toInt occupied < 255"', '"""\r\n toInt occupied < \\\r\n   255"""'), 0),
        "literal-multiline": (base.replace('"toInt occupied < 255"', "'''\n toInt occupied < 255'''"), 0),
        "quoted": (base.replace("id =", '"id" =').replace("[[law]]", "[['law']]"), 0),
        "quoted-parameter": (base.replace("name =", "'name' =").replace("type =", r'"t\u0079pe" ='), 0),
        "plus": (base.replace("schema = 1", "schema = +1"), 0),
        "hex": (base.replace("schema = 1", "schema = 0x1"), 0),
        "delchar": (base.replace("255", "255\x7f"), 1),
        "comment": (base + "\n# bad \x07 comment\n", 1),
        "escape": (base.replace("255", r"\uD800"), 1),
        "quoted-duplicate": (base.replace("id =", '"id" = "duplicate"\nid ='), 1),
        "loose-cr": (base.replace('255"', '255\r"'), 1),
    }
    for label, (contents, expected) in variants.items():
        laws = args.out / (label + ".toml")
        laws.write_bytes(contents.encode())
        test(label, lambda: require(cli(args, label, source, "--laws", laws)[0] == expected,
                                    f"expected exit {expected}"))

    def law_layouts():
        schema, fields = base.split("[[law]]\n")
        lines = fields.splitlines()
        table = "{ " + ", ".join(lines) + " }"
        nested_fields = [line for line in lines if not line.startswith("parameters =")]
        nested = "\n".join(nested_fields) + '\n[[law.parameters]]\nname = "occupied"\ntype = "u8"\n'
        layouts = {
            "tables": base + '\n[[law]]\n' + fields.replace('"arrival"', '"next_arrival"'),
            "inline-tables": schema + "law = [\n" + table + ",\n"
                             + table.replace('"arrival"', '"next_arrival"') + ",\n]\n",
            "nested-tables": schema + "[[law]]\n" + nested + "\n[[law]]\n"
                             + nested.replace('"arrival"', '"next_arrival"'),
        }
        layouts["quoted-nested-tables"] = layouts["nested-tables"].replace(
            "[[law.parameters]]", """[[ 'law' . "parameters" ]]""")
        for label, content in layouts.items():
            laws = args.out / f"{label}.toml"
            laws.write_text(content, encoding="utf-8")
            require(cli(args, label, source, "--laws", laws)[0] == 0, f"{label}: export failed")
        for artifact in ("Obligations.lean", "CheckedIR.lean", "Equivalence.lean"):
            expected = (args.out / "tables" / artifact).read_bytes()
            for label in ("inline-tables", "nested-tables", "quoted-nested-tables"):
                require((args.out / label / artifact).read_bytes() == expected,
                        f"{label}: {artifact} changed for equivalent input")

        for label, content in {
            "mixed-tables": layouts["inline-tables"] + "\n[[law]]\n" + fields,
            "mixed-parameters": base + '\n[[law.parameters]]\nname = "occupied"\ntype = "u8"\n',
            "duplicate-parameter": layouts["nested-tables"].replace('name = "occupied"', 'name = "occupied"\n"name" = "other"'),
            "inline-trailing-comma": schema + "law = [" + table[:-2] + ", }]\n",
            "single-dotted-key": layouts["nested-tables"].replace("[[law.parameters]]", '[[ "law.parameters" ]]'),
        }.items():
            laws = args.out / f"{label}.toml"
            laws.write_text(content, encoding="utf-8")
            failed(cli(args, label, source, "--laws", laws), label)

    test("law-layouts", law_layouts)

    def blank_term(label, term):
        laws = args.out / f"{label}.toml"
        laws.write_text(base.replace("toInt occupied < 255", term), encoding="utf-8")
        result = cli(args, label, source, "--laws", laws)
        failed(result, label)
        require(b"proof term must be a nonempty string" in result[2].lower(), f"{label}: wrong rejection")

    for label, term in (("vtab", r"\u000b"), ("formfeed", r"\f"), ("nbsp", "\u00a0"),
                        ("unicode-space", r"\uFEFF\u0085\u202f\u3000")):
        test(label, lambda: blank_term(label, term))

    def diagnostic():
        code, _, error = cli(args, "diagnostic", LAW_PACKAGE, "--target", "missing", "--diagnostic-format=json")
        require(code == 1 and "select a manifest target" in json.loads(error)["diagnostics"][0]["message"],
                "expected one JSON document with the child diagnostic")

    test("diagnostic", diagnostic)

    def paired_diagnostics():
        for tag, implementation, contract, error_file in (
            ("paired-law-diagnostic", "return true;", "unknown()", "paired_law.zeo"),
            ("paired-source-diagnostic", "return unknown();", "checked()", "paired.zeo"),
        ):
            if os.name != "nt":
                tag += "\tpath"
            directory = args.out / f"{tag} source"
            directory.mkdir()
            source = directory / "paired.zeo"
            law = directory / "paired_law.zeo"
            original = directory / error_file
            source.write_text(f"fn checked() -> bool {{ {implementation} }}\n", encoding="utf-8")
            law.write_text(f"law paired() ensures({contract});\n", encoding="utf-8")
            result = cli(args, tag, source, "--diagnostic-format=json")
            failed(result, tag)
            diagnostics = json.loads(result[2])["diagnostics"]
            require(result[1]["failure"]["diagnostics"] == diagnostics,
                    f"{tag}: failure report did not preserve the frontend diagnostic array")
            diagnostic = diagnostics[0]
            require("unknown function" in diagnostic["message"]
                    and Path(diagnostic["primary"]["path"]) == original
                    and b".zeo-build-" not in result[2],
                    f"{tag}: diagnostic must point to the original file")

    test("paired-diagnostics", paired_diagnostics)
    test("cache", lambda: require(cli(args, "cache", LAW_PACKAGE, "--package-cache",
                                      args.out / "absent-cache")[0] == 0, "unused cache should be accepted"))
    def effective_profiles():
        source = args.out / "profile-source"
        module = source / "src/laws"
        module.mkdir(parents=True)
        (module / "sample.zeo").write_bytes(b"law checked() ensures(true);\n")
        manifest = source / "package.toml"
        manifest.write_text(
            'manifest-version = 1\n[package]\nname = "profile-sample"\nversion = "0.1.0"\n'
            'source-root = "src"\n[law-targets.sample]\nroot-module = "laws"\n'
            '[profiles.iteration]\ndebug-info = false\nfloat-mode = "fast"\nlinker = "system"\n'
            'lto = "thin"\nincremental-link = true\nruntime-checks = false\n', encoding="utf-8",
        )
        original = manifest.read_text(encoding="utf-8")
        base, _ = original.split("[profiles.iteration]", 1)
        head, body = base.split("[package]", 1)
        rejected = "runtime-checks = false"
        for tag, content in (
            ("table", original),
            ("inline", f"{base}[profiles]\niteration = {{ {rejected} }}\n"),
            ("dotted", f"{base}[profiles]\niteration.{rejected}\n"),
            ("nested-inline", f"{head}profiles = {{ iteration.{rejected} }}\n[package]{body}"),
        ):
            manifest.write_text(content, encoding="utf-8")
            result = cli(args, f"profile-disabled-{tag}", manifest)
            failed(result, f"manifest-disabled runtime checks ({tag})")
            require(b"requires runtime checks to be enabled" in result[2]
                    and not (args.out / f"profile-disabled-{tag}/manifest.json").exists(),
                    f"{tag} profile allowed an export with disabled runtime checks")
        manifest.write_text(original, encoding="utf-8")
        code, report, _ = cli(args, "profile-forced-checks", manifest, "--runtime-checks", "on")
        require(code == 0, "an explicit runtime checks override did not enable export")
        inputs = report["inputs"]
        require(inputs["effective_profile"] == {
            "name": "iteration", "optimized": True, "runtime_checks": True, "debug_info": False,
            "float_mode": "fast", "linker": "system", "lto": "thin", "incremental_link": True,
        }, "manifest profile overrides were lost")
        require(inputs["target_name"] is None and inputs["configuration"]["target_kind"] == "static-library",
                "implicit law-only resolution did not preserve the unnamed library target")
        code, report, _ = cli(args, "profile-debug", manifest, "--profile", "debug", "--target", "sample")
        require(code == 0, "explicit debug profile failed")
        inputs = report["inputs"]
        require(inputs["target_name"] == "sample" and inputs["configuration"]["profile"] == "debug"
                and inputs["effective_profile"] == {
                    "name": "debug", "optimized": False, "runtime_checks": True, "debug_info": True,
                    "float_mode": "strict", "linker": "auto", "lto": "off", "incremental_link": False,
                }, "explicit profile or law target did not reach the receipt")
        for tag, message, flags in (
            ("profile-unknown", b"invalid verification profile", ("--profile", "unknown")),
            ("profile-explicit-off", b"requires runtime checks to be enabled",
             ("--profile", "debug", "--runtime-checks", "off")),
        ):
            result = cli(args, tag, manifest, *flags)
            require(result[0] == 1 and message in result[2] and not (args.out / tag / "manifest.json").exists(),
                    f"{tag}: invalid CLI options produced a verification manifest")

    test("effective-profiles", effective_profiles)

    def header(label, separator):
        proofs = args.out / (label + "-proofs")
        shutil.copytree(PAIRED / "proofs", proofs)
        witness = next(proofs.glob("*.witness.lean"))
        witness.write_bytes(b"-- note" + separator + b"-- zeo-candidate-v1 " + b"0" * 64 + b"\nTrue.intro\n")
        result = cli(args, label, PAIRED / "input.zeo", "--proofs", proofs, action="check")
        failed(result, label)
        require(b"stale candidate" in result[2], f"{label}: candidate header skipped")

    for label, separator in (("bare-cr", b"\r"), ("crlf", b"\r\n"), ("unicode-line", "\u2028".encode())):
        test(label, lambda: header(label, separator))

    def preserve_candidate(label, owned):
        output = args.out / label
        directory = output / "candidates"
        directory.mkdir(parents=True)
        term = directory / "law-existing.lean"
        edit = b"-- text added by the proof author\n"
        term.write_bytes(edit)
        ownership = {term.name: sha256(b"by decide\n").hexdigest()} if owned else {}
        (output / ".zeo-candidates.json").write_text(json.dumps(ownership), encoding="utf-8")
        result = cli(args, label, PAIRED / "input.zeo", action="suggest")
        failed(result, label)
        require(term.read_bytes() == edit, f"{label}: suggestion overwrote another proof")

    test("edited", lambda: preserve_candidate("edited", True))
    test("unowned", lambda: preserve_candidate("unowned", False))

    def publication():
        tag = "publication"
        output = args.out / tag
        require(cli(args, tag, PAIRED / "input.zeo")[0] == 0, "initial export failed")
        published = output / "CheckedIR.lean"
        published.rename(output / "previous.lean")
        published.mkdir()
        failed(cli(args, tag, PAIRED / "input.zeo"), tag)

    test("publication", publication)

    def branch(label, count):
        path = args.out / f"{label}.zeo"
        path.write_text("fn f(x: bool) -> bool { var y = x; " + "if x { y = !y; } " * count
                        + "return y; }\nlaw test_f(x: bool) ensures(f(x) == x);\n", encoding="utf-8")
        require(cli(args, label, path)[0] == 0, "sequential branches exceeded the expansion bound")
        manifest = json.loads((args.out / label / "manifest.json").read_bytes())
        require(len(manifest["translation_validation"]["covered"]) == 2, "translation obligations were lost")

    test("branch", lambda: branch("branch", 12))
    test("branch14", lambda: branch("branch14", 14))

    def value_storage():
        for count in (18, 19):
            label = f"value-storage-{count}"
            path = args.out / f"{label}.zeo"
            path.write_text("fn f(x: bool) -> bool { var y = x; " + "y = !(y == y); " * count
                            + "return x; }\nlaw test_f(x: bool) ensures(f(x) == x);\n", encoding="utf-8")
            result = cli(args, label, path)
            if count == 18:
                require(result[0] == 0, "value below the storage limit should export")
            else:
                failed(result, label)
                require(b"expansion limit" in result[2], "expected the model storage limit diagnostic")

    test("value-storage", value_storage)

    def discarded_continuations():
        for label, count, expected in (("short-tail", 2, 0), ("long-tail", 28, 1)):
            path = args.out / f"{label}.zeo"
            path.write_text("fn f(x: bool) -> bool { " + "if x { } " * 14 + "_ = x; " * count
                            + "return x; }\nlaw test_f(x: bool) ensures(f(x) == x);\n", encoding="utf-8")
            result = cli(args, label, path)
            if expected == 0:
                require(result[0] == 0, "short discarded tail should export")
                manifest = json.loads((args.out / label / "manifest.json").read_bytes())
                require(len(manifest["translation_validation"]["covered"]) == 2, "translation obligations were lost")
            else:
                failed(result, label)
                require(b"expansion limit" in result[2].lower(), "discarded expressions should hit the work bound")

    test("discarded-continuations", discarded_continuations)

    def order():
        path = args.out / "order.zeo"
        path.write_text("fn f(x: bool) -> bool { return !x; }\nfn g(x: bool) -> bool { return x; }\n"
                        "law test_f(x: bool) ensures((x || f(x)) && g(true));\n", encoding="utf-8")
        require(cli(args, "order", path)[0] == 0, "short-circuit law did not export")
        manifest = json.loads((args.out / "order/manifest.json").read_bytes())
        require([row["selector"]["declaration"] for row in manifest["functions"]
                 if not row["selector"]["declaration"].startswith("$law_")] == ["f", "g"],
                "callee discovery differs from the reference")
        covered = manifest["translation_validation"]["covered"]
        require([row["function"]["declaration"] for row in covered] == ["f", "g", "$law_ensures_test_f"],
                "translation order differs from the reference")
        proofs = args.out / "order-proofs"
        proofs.mkdir()
        identity = manifest["laws"][0]["id"]
        (proofs / f"law-{identity}.lean").write_text("by intro x; cases x <;> decide", encoding="utf-8")
        (proofs / f"law-{identity}.witness.lean").write_text("⟨false, True.intro⟩", encoding="utf-8")
        code, report, _ = cli(args, "order-check", path, "--proofs", proofs, action="check")
        require(code == 0 and report.get("state") == "verified"
                and len(report["translation_theorem_axioms"]) == 3, "Lean rejected the short-circuit model")

    test("order", order)
    test("python-contract-rows", lambda: python_contract_rows(args))
    test("source-proof-failures", lambda: source_proof_failures(args))
    test("missing-and-empty-contract-terms", lambda: missing_and_empty_contract_terms(args))
    test("external-proof-term-diagnostics", lambda: external_proof_term_diagnostics(args))
    test("external-suggestion-continuation", lambda: external_suggestion_continuation(args))
    test("witness-diagnostic", lambda: witness_diagnostic(args))
    require(not failures, "\n".join(failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("frontend", "lean", "out"):
        parser.add_argument("--" + name, type=lambda value: Path(value).resolve(), required=True)
    parser.add_argument("--group", choices=("surface", "integrity", "lock", "all"), default="all")
    args = parser.parse_args()
    args.out.mkdir(parents=True)
    args.env = dict(os.environ)
    args.env.pop("ZEO_VERIFY_SEMANTICS", None)
    args.env["PATH"] = str(Path(os.environ["SystemRoot"]) / "System32") if os.name == "nt" else ""
    require(shutil.which("python", path=args.env["PATH"]) is None, "restricted PATH resolves Python")
    require(shutil.which("lean", path=args.env["PATH"]) is None, "restricted PATH resolves Lean")
    if args.group in ("surface", "all"):
        surface(args)
    if args.group in ("integrity", "all"):
        integrity(args)
    if args.group in ("lock", "all"):
        lock_contention(args)
    print(f"Installed verifier regressions passed. Receipts in {args.out}")


if __name__ == "__main__":
    main()
