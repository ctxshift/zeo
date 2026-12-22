"""Export and check checked scalar laws with the self-hosted Zeo frontend."""

import argparse
from contextlib import ExitStack, contextmanager
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib

from proof_model import Model, Program, VerificationError
from proof_contracts import checked_contracts
from proof_translation import translation


LEAN = Path(__file__).resolve().parents[2] / "verification" / "lean"
LEAN_COMMIT = "797c613eb9b6d4ec95db23e3e00af9ac6657f24b"
MODULES = ["Outcome", "ContractObservation", "Eval", "Integer", "Law", "Loop", "Recursion", "Sequence",
           "Memory", "LawInput", "CheckedIR"]
AXIOMS = {"Classical.choice", "Quot.sound", "propext"}
IDENTIFIER = re.compile(r"[a-zA-Z_][a-zA-Z0-9_]*\Z")
LAW_ID = re.compile(r"[a-z][a-z0-9_]{0,63}\Z")
CANDIDATE_FILE = re.compile(r"(?:law-[a-z0-9_]+(?:\.witness)?|contract-[a-z0-9_]+)\.lean\Z")
SHA256 = re.compile(r"[a-f0-9]{64}\Z")
AUDIT_MARKER = "ZEO_VERIFY_AUDIT "
PROOF_HEADER = "import Obligations\n\nset_option autoImplicit false\nopen Zeo\n\n"
CANDIDATE = "-- zeo-candidate-v1 "


def digest(data):
    return sha256(data).hexdigest()


def hash_file(path):
    with path.open("rb") as handle:
        return file_digest(handle, "sha256").hexdigest()


def optional_hash(path):
    try:
        return hash_file(path)
    except FileNotFoundError:
        return None


def json_bytes(value):
    return (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()


def publish(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as file:
        temp = Path(file.name)
        try:
            file.write(data)
            file.close()
            temp.replace(path)
        finally:
            temp.unlink(missing_ok=True)


@contextmanager
def attempt(directory):
    with ExitStack() as locks:
        locks.enter_context(attempt_lock(directory / ".zeo-verify.lock"))
        legacy = directory / ".zeo-proof.lock"
        if legacy.exists():
            locks.enter_context(attempt_lock(legacy))
        yield


@contextmanager
def attempt_lock(path):
    try:
        handle = path.open("a+b")
    except PermissionError as error:
        # The installed Windows driver takes an exclusive file handle.
        raise VerificationError("another verification attempt owns this output directory") from error
    with handle as lock:
        lock.seek(0)
        try:
            if os.name == "nt":
                import msvcrt
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise VerificationError("another verification attempt owns this output directory") from error
        yield


def lean_string(text):
    escapes = {'"': '\\"', '\\': '\\\\', '\n': '\\n', '\r': '\\r', '\t': '\\t'}
    return '"' + ''.join(escapes.get(ch, f"\\x{ord(ch):02x}" if ord(ch) < 32 or ord(ch) == 127 else ch)
                         for ch in text) + '"'


def isolated(label, text):
    if not isinstance(text, str) or not text.removeprefix(chr(0xfeff)).strip():
        raise VerificationError(f"{label} must be a nonempty string")
    return f"zeo_law_term% {lean_string(label)} {lean_string(text.removeprefix(chr(0xfeff)))}"


def target_rows(identity, selector, mode):
    name = f"law_{identity}"
    return dict(id=identity, selector=selector, mode=mode,
                proposition=f"ZeoLaws.{name}.property", witness_proposition=f"ZeoLaws.{name}.hasInput",
                theorem=f"ZeoProofs.{name}.property", witness_theorem=f"ZeoProofs.{name}.hasInput")


def quantified(symbol, binders, body):
    return f"{symbol} {' '.join(binders)}, {body}" if binders else body


def inline_obligation(program, model, law):
    identity = digest(f"{law.source}\0{law.name}".encode())
    row = target_rows(identity, law.selector, "total")
    ensured = law.symbol("zeo_ensures")
    model.add(law, ensured, law.body)
    namespace = row["proposition"].rsplit(".", 1)[0]
    declarations = f"abbrev {namespace}.ensures := {ensured}\n"
    types = [ty for _, ty in program.params(law)]
    binders = [f"(arg{i} : {program.type(ty)})" for i, ty in enumerate(types)]
    arguments = "".join(f" arg{i}" for i in range(len(types)))
    property_term = f"{namespace}.ensures{arguments} = .ok true"
    witness = "True"
    if law.requires != "-":
        required = law.symbol("zeo_requires")
        model.add(law, required, law.requires)
        declarations += f"abbrev {namespace}.requires := {required}\n"
        pre = f"{namespace}.requires{arguments}"
        property_term = (f"(match {pre} with\n  | .ok false => True\n"
                         f"  | .ok true => {property_term}\n  | .failed _ => False)")
        witness = f"{pre} = .ok true"
    declarations += f"def {row['proposition']} : Prop :=\n  {quantified('∀', binders, property_term)}\n"
    declarations += f"def {row['witness_proposition']} : Prop :=\n  {quantified('∃', binders, witness)}\n"
    return row, declarations, types


def external_obligation(program, model, law):
    identity = law["id"]
    if not isinstance(identity, str) or not LAW_ID.fullmatch(identity):
        raise VerificationError("invalid law ID; expected [a-z][a-z0-9_]{0,63}")
    if set(law) != {"id", "source", "function", "mode", "parameters", "result", "requires", "ensures"}:
        raise VerificationError(f"law {identity}: unsupported schema fields")
    selector = dict(source=law["source"], declaration=law["function"])
    found = [fn for fn in program.functions.values() if fn.selector == selector]
    if len(found) != 1:
        raise VerificationError(f"law {identity}: no unique checked declaration for {selector}")
    fn, = found
    types = [ty for _, ty in program.params(fn)]
    if not isinstance(law["parameters"], list) or any(
            not isinstance(item, dict) or set(item) != {"name", "type"} for item in law["parameters"]):
        raise VerificationError(f"law {identity}: expected name and type in each parameter table")
    names = [item["name"] for item in law["parameters"]]
    if [item["type"] for item in law["parameters"]] != types or law["result"] != fn.result:
        raise VerificationError(f"law {identity}: signature differs from checked declaration")
    if len(set(names)) != len(names) or any(not IDENTIFIER.fullmatch(name) or name in {
            "_", "_root_", "result", "Zeo", "ZeoGenerated", "ZeoLaws", "ZeoProofs"} for name in names):
        raise VerificationError(f"law {identity}: invalid argument binders")
    if law["mode"] not in {"conditional", "total"}:
        raise VerificationError(f"law {identity}: expected conditional or total mode")
    model_name = model.function(fn.id)
    row = target_rows(identity, selector, law["mode"])
    namespace = row["proposition"].rsplit(".", 1)[0]
    arguments = "".join(f" «{name}»" for name in names)
    product = " × ".join(program.type(ty) for ty in types) or "Unit"
    if not names:
        unpack = "fun () => "
    elif len(names) == 1:
        unpack = f"fun «{names[0]}» => "
    else:
        unpack = "fun ⟨" + ", ".join(f"«{name}»" for name in names) + "⟩ => "
    requires = isolated(f"{identity}.requires", law["requires"])
    ensures = isolated(f"{identity}.ensures", law["ensures"])
    witness = (f"Zeo.Law.HasInput {namespace}.requires" if names else f"{namespace}.requires ()")
    declarations = (
        f"def {namespace}.run : ({product}) → Outcome ({program.type(fn.result)}) :=\n"
        f"  {unpack}{model_name}{arguments}\n"
        f"def {namespace}.requires : ({product}) → Prop :=\n  {unpack}{requires}\n"
        f"def {namespace}.ensures : ({product}) → ({program.type(fn.result)}) → Prop :=\n"
        f"  {unpack}fun result => {ensures}\n"
        f"def {row['proposition']} : Prop :=\n  Zeo.Law.Satisfies .{law['mode']} "
        f"{namespace}.run {namespace}.requires {namespace}.ensures\n"
        f"def {row['witness_proposition']} : Prop :=\n  {witness}\n"
    )
    return row, declarations, types


def export(program, laws, args):
    model = Model(program)
    obligations = ["import Model\nimport Zeo.LawInput\n\nset_option autoImplicit false\nopen Zeo\n"]
    reports = []
    contracts = []
    types = {}
    if args.contracts:
        contracts, declarations = checked_contracts(program, model, args.total)
        obligations.extend(declarations)
        entries = ()
    elif laws is None:
        entries = (inline_obligation(program, model, law)
                   for law in sorted(program.laws, key=lambda law: (law.source, law.name)))
    else:
        spec = tomllib.loads(laws.decode("utf-8"))
        if set(spec) != {"schema", "law"} or type(spec["schema"]) is not int or spec["schema"] != 1:
            raise VerificationError("expected schema 1 law manifest")
        entries = (external_obligation(program, model, law) for law in spec["law"])
    for row, text, parameters in entries:
        if row["id"] in types:
            raise VerificationError(f"duplicate law identity {row['id']}")
        types[row["id"]] = parameters
        reports.append(row)
        obligations.append(text)
    if not reports and not contracts:
        raise VerificationError("no checked law declarations in the selected sources")
    functions = [program.functions[index].selector for index in model.functions]
    artifacts = {"Model.lean": model.lean().encode(),
                 "Obligations.lean": "\n".join(obligations).encode(),
                 "CheckedProof.tsv": "".join("\t".join(row) + "\n" for row in program.report).encode()}
    coverage, translation_targets, translation_proofs, translation_artifacts = translation(program, model.bodies)
    artifacts.update(translation_artifacts)
    return reports, contracts, types, functions, artifacts, coverage, translation_targets, translation_proofs


def proof_targets(laws, contracts=()):
    for row in laws:
        base = f"law-{row['id']}"
        yield base + ".lean", row["theorem"], row["proposition"]
        yield base + ".witness.lean", row["witness_theorem"], row["witness_proposition"]
    for row in contracts:
        yield row["proof"], row["theorem"], row["proposition"]


def proof_source(targets, proofs, module):
    generated = module == "Equivalence"
    header = ("import Equivalence\n\nset_option autoImplicit false\nset_option maxHeartbeats 2000000\n\n"
              if generated else PROOF_HEADER)
    return header + "\n".join(f"theorem {name} : _root_.{prop} :=\n  "
                               f"{proofs[file] if generated else isolated(file, proofs[file])}\n"
                               for file, name, prop in targets)


def current_candidate(text, snapshot):
    candidate = None
    depth = 0
    for line in text.splitlines():
        rest = re.sub(r"^[\s\ufeff]+", "", line)
        while rest:
            line_comment = rest.startswith("--")
            if line_comment or rest.startswith("/-"):
                body = re.sub(r"^[\s\ufeff]+", "", rest[2:].lstrip("!"))
                if re.match(r"zeo-candidate(?:[-\s]|$)", body):
                    marker = body.rstrip()
                    value = marker.removeprefix("zeo-candidate-v1 ")
                    if not line_comment or not SHA256.fullmatch(value):
                        raise VerificationError("malformed candidate header")
                    if candidate is not None:
                        raise VerificationError("multiple candidate headers")
                    candidate = value
                if line_comment and depth == 0:
                    break
                if not line_comment:
                    depth += 1
                rest = rest[2:]
            elif depth and rest.startswith("-/"):
                depth -= 1
                rest = rest[2:]
            elif depth:
                boundary = re.search(r"/-|-/", rest)
                if boundary is None:
                    break
                rest = rest[boundary.start():]
            else:
                break
            rest = re.sub(r"^[\s\ufeff]+", "", rest)
    if candidate is not None and candidate != snapshot:
        raise VerificationError("stale candidate; rerun verify suggest for these inputs")


def audit_source(targets, module, proof_module):
    expected = ",\n    ".join(f"(`{name}, `{prop})" for _, name, prop in targets)
    return f'''import {proof_module}

open Lean in
run_elab
  let expected : List (Name × Name) := [
    {expected}
  ]
  let env ← getEnv
  let some proofs := env.getModuleIdx? `{proof_module} | throwError "missing proof module"
  let some obligations := env.getModuleIdx? `{module} | throwError "missing obligation module"
  let mut audit : Array (String × Array String) := #[]
  for (name, prop) in expected do
    let some (.thmInfo info) := env.checked.get.find? name | throwError "expected theorem {{name}}"
    unless info.type == mkConst prop && env.getModuleIdxFor? name == some proofs
        && env.getModuleIdxFor? prop == some obligations do
      throwError "unexpected type or origin for {{name}}"
    let axioms ← collectAxioms name
    audit := audit.push (name.toString, axioms.map Name.toString)
  for modIdx in [proofs, obligations] do
    for info in env.header.moduleData[modIdx.toNat]!.constants do
      if let .axiomInfo assumption := info then
        throwError "forbidden axiom {{assumption.name}}"
  IO.println ("{AUDIT_MARKER}" ++ (toJson audit).compress)
'''


class LeanFailure(VerificationError):
    def __init__(self, source, message):
        super().__init__(message)
        self.source = source


def installation_files(root):
    def shared(path):
        name = path.name.lower()
        return name.endswith((".dll", ".dylib", ".so")) or ".so." in name

    def scan(directory, recurse, select):
        if directory.is_symlink() or directory.is_junction() or not directory.is_dir():
            raise VerificationError("Lean installation requires real bin and library directories")
        for entry in sorted(directory.iterdir()):
            if entry.is_dir():
                if recurse:
                    yield from scan(entry, True, select)
            elif select(entry):
                resolved = entry.resolve(strict=True)
                if not resolved.is_file() or not resolved.is_relative_to(root):
                    raise VerificationError(f"invalid Lean installation file {entry.name}")
                yield entry.relative_to(root).as_posix(), (resolved, hash_file(resolved))

    library = root / "lib" / "lean"
    if not (library / "Init.olean").is_file():
        raise VerificationError("Lean 4.24.0 requires its bundled libraries")
    files = dict(scan(root / "bin", False, lambda _: True))
    files.update(scan(root / "lib", False, shared))
    files.update(scan(library, True, lambda file: shared(file) or
                      file.name.lower().endswith((".olean", ".olean.private", ".olean.server", ".ir"))))
    return files


class Lean:
    def __init__(self, stage, executable, semantics):
        self.stage = stage
        self.executable = executable
        self.root = executable.parent.parent
        executable_name = "lean.exe" if os.name == "nt" else "lean"
        if executable != self.root / "bin" / executable_name:
            raise VerificationError("select lean from the pinned distribution's bin directory")
        self.installed = installation_files(self.root)
        if f"bin/{executable_name}" not in self.installed:
            raise VerificationError("the selected Lean installation has no executable")
        limit = int(os.environ.get("ZEO_VERIFY_TIMEOUT_MS", "120000"))
        if not 0 < limit <= 120000:
            raise VerificationError("expected a Lean time limit between 1 and 120000 ms")
        self.deadline = time.monotonic() + limit / 1000
        self.env = {key: value for key, value in os.environ.items() if not key.upper().startswith("LEAN")}
        self.env["LEAN_PATH"] = str(stage)
        self.version = self.run("--version").strip()
        if (not self.version.startswith("Lean (version 4.24.0, ") or
                f", commit {LEAN_COMMIT}, " not in self.version or len(self.version.splitlines()) != 1):
            raise VerificationError("expected the pinned Lean 4.24.0 distribution")
        libdir = Path(self.run("--print-libdir").strip()).resolve(strict=True)
        if libdir != self.root / "lib" / "lean":
            raise VerificationError("Lean reported a library directory outside the selected installation")
        (stage / "Zeo").mkdir()
        for path, data in semantics.items():
            (stage / path).write_bytes(data)
        for path in semantics:
            self.run("-o", str(Path(path).with_suffix(".olean")), path)

    def revalidate(self):
        if installation_files(self.root) != self.installed:
            raise VerificationError("Lean installation files changed during verification")

    def run(self, *args):
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise VerificationError("Lean verification timed out")
        with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
            result = subprocess.run([self.executable, *args], cwd=self.stage, env=self.env,
                                    stdout=stdout, stderr=stderr, timeout=remaining)
            if stdout.tell() > 131072 or stderr.tell() > 131072:
                raise VerificationError("Lean output exceeded stream limit")
            stdout.seek(0)
            stderr.seek(0)
            output = stdout.read().decode("utf-8", errors="replace")
            if result.returncode != 0:
                message = output + stderr.read().decode("utf-8", errors="replace")
                if result.returncode == 1:
                    raise LeanFailure(args[-1], message)
                raise VerificationError(f"Lean exited with status {result.returncode}\n{message}")
        return output

    def compile(self, name, data):
        (self.stage / f"{name}.lean").write_bytes(data)
        return self.run("-o", f"{name}.olean", f"{name}.lean")

    def audit(self, targets, proofs, module="Obligations"):
        prefix = "Equivalence" if module == "Equivalence" else ""
        proof_module, audit_module = prefix + "Proofs", prefix + "Audit"
        source = proof_source(targets, proofs, module)
        audit = audit_source(targets, module, proof_module)
        self.compile(proof_module, source.encode())
        output = self.compile(audit_module, audit.encode())
        audits = [line[len(AUDIT_MARKER):] for line in output.splitlines() if line.startswith(AUDIT_MARKER)]
        if len(audits) != 1:
            raise VerificationError("Lean did not return exactly one theorem audit")
        rows = json.loads(audits[0])
        checked = dict(rows)
        if len(rows) != len(checked) or set(checked) != {name for _, name, _ in targets}:
            raise VerificationError("incomplete theorem audit")
        for name, axioms in checked.items():
            if not set(axioms) <= AXIOMS:
                raise VerificationError(f"{name} depends on a forbidden axiom")
        return checked, {f"{proof_module}.lean": source.encode(), f"{audit_module}.lean": audit.encode()}


def candidate_terms(args, parameters, witness, bits):
    if not witness:
        cases = "".join(f"cases a{i} <;> " for i, ty in enumerate(parameters) if ty == "bool")
        introduction = f"\n  intro {' '.join(f'a{i}' for i in range(len(parameters)))}" if parameters else ""
        return ["by rfl", "by decide", f"by{introduction}\n  {cases}first | rfl | decide"]
    values = ["false" if ty == "bool" else f"Word.ofInt (IntType.{ty[0]} {ty[1:]}) 0"
              if ty != "usize" else f"Word.ofInt (IntType.u {bits}) 0" for ty in parameters]
    if args.laws and values:
        values = ["⟨" + ", ".join(values) + "⟩"] if len(values) > 1 else values
    if not values:
        return ["True.intro", "by decide"]
    return ["⟨" + ", ".join(values) + ", by decide⟩"]


def suggest(args, lean, laws, contracts, types, snapshot, bits):
    results = {}
    files = {}
    goals = [(target, types[law["id"]], target[0].endswith(".witness.lean"))
             for law in laws for target in proof_targets([law])]
    goals.extend((target, entry["parameter_types"], entry["kind"].endswith("_witness"))
                 for entry in contracts for target in proof_targets([], [entry]))
    for target, parameters, witness in goals:
        file, name, _ = target
        terms = candidate_terms(args, parameters, witness, bits)
        if not witness and args.contracts:
            terms.append("by intro value admitted; first | rfl | decide | simp_all [zeo_model]")
        for term in terms:
            try:
                audit, _ = lean.audit([target], {file: term})
            except LeanFailure as error:
                if error.source != "Proofs.lean":
                    raise
                continue
            files[file] = f"{CANDIDATE}{snapshot}\n{term}\n".encode()
            results[name] = audit[name]
            break
    return results, files


def read_bytes(path, limit):
    with path.open("rb") as file:
        data = file.read(limit + 1)
    if len(data) > limit:
        raise VerificationError(f"input exceeds size limit: {path.name}")
    return data


def frontend(args):
    options = []
    if args.input.suffix == ".toml":
        options = ["--mode", "build" if args.laws or args.contracts else "law"]
        if args.target:
            options += ["--target", args.target]
        if args.package_cache:
            options += ["--package-cache", str(args.package_cache.resolve())]
        if args.locked:
            options += ["--locked"]
    elif args.target or args.package_cache or args.locked:
        raise VerificationError("package options require a package manifest")
    elif args.laws or args.contracts:
        options = ["--without-laws"]
    command = [args.frontend, "checked-proof", args.input, *options]
    result = subprocess.run(command, cwd=args.input.parent, capture_output=True, timeout=120)
    if result.returncode:
        raise VerificationError(result.stderr.decode("utf-8", errors="replace").strip())
    return result.stdout.decode("utf-8").replace("\r\n", "\n")


def discover_pair(source):
    if source.name.lower().endswith("_law.zeo"):
        raise VerificationError("select the implementation file for paired laws")
    expected = source.stem + "_law.zeo"
    same_name = [path for path in source.parent.iterdir() if path.name.lower() == expected.lower()]
    if any(path.name != expected for path in same_name):
        raise VerificationError(f"paired law must use the same filename stem with exact case: {same_name[0].name}")
    if same_name and source.samefile(same_name[0]):
        raise VerificationError("paired law and implementation refer to the same physical file")
    return same_name[0] if same_name else None


def candidate_snapshot(output, previous):
    owner = output / ".zeo-candidates.json"
    directory = output / "candidates"
    for path in (owner, directory):
        if path.is_symlink() or path.is_junction():
            raise VerificationError("candidate evidence must not traverse links")
    owned = json.loads(owner.read_bytes()) if owner.is_file() else previous
    if not isinstance(owned, dict) or any(not CANDIDATE_FILE.fullmatch(name) or
                                         not isinstance(sha, str) or not SHA256.fullmatch(sha)
                                         for name, sha in owned.items()):
        raise VerificationError("invalid candidate ownership record")
    live = {}
    if directory.exists():
        for path in sorted(directory.iterdir()):
            if path.suffix.lower() != ".lean":
                continue
            if path.name not in owned:
                raise VerificationError(f"candidate file is not owned by this verifier: {path.name}")
            if path.is_symlink() or not path.is_file():
                raise VerificationError(f"candidate file is not a regular file: {path.name}")
            live[path.name] = digest(read_bytes(path, 131072))
    if live != owned:
        raise VerificationError("a previously generated candidate was edited or removed")
    return live


def semantic_sources():
    semantics = {f"Zeo/{module}.lean": (LEAN / f"Zeo/{module}.lean").read_bytes() for module in MODULES}
    semantics["Zeo.lean"] = (LEAN / "Zeo.lean").read_bytes()
    return semantics


def verify(args, paired=None, standalone=None, previous=None):
    semantics = semantic_sources()
    pin = (LEAN / "lean-toolchain").read_bytes()
    if pin.strip() != b"leanprover/lean4:v4.24.0":
        raise VerificationError("unsupported Lean toolchain pin")
    candidates_before = candidate_snapshot(args.output, previous) if args.action == "suggest" else None
    base = [args.frontend, args.input, args.laws]
    if paired:
        base.extend(paired.values())
    lockfile = args.input.with_name("package.lock") if args.input.suffix == ".toml" else None
    lock_before = optional_hash(lockfile) if lockfile else None
    before = {path: hash_file(path) for path in base if path is not None}
    law_bytes = read_bytes(args.laws, 524288) if args.laws else None
    if law_bytes is not None and digest(law_bytes) != before[args.laws]:
        raise VerificationError("law manifest changed before export")
    checked = frontend(args)
    program = Program(checked, args.input, paired)
    sources = program.source_inputs()
    laws, contracts, types, functions, artifacts, coverage, translation_targets, translation_proofs = export(program, law_bytes, args)
    manifest = dict(schema=1, frontend="zeo-dev checked-proof", laws=laws, contracts=contracts,
                    contract_mode=("total" if args.total else "conditional") if args.contracts else None,
                    functions=functions,
                    sources=sources, configuration=dict(runtime_checks=True, pointer_bits=program.bits,
                                                       target=args.target, locked=args.locked),
                    semantics={name: digest(data) for name, data in semantics.items()},
                    lean_toolchain_sha256=digest(pin),
                    inputs={"manifest": before[args.input] if args.input.suffix == ".toml" else None,
                            "laws": before.get(args.laws), "package_lock": lock_before},
                    artifacts={name: digest(data) for name, data in artifacts.items()},
                    translation_validation=coverage,
                    c_translation_validation=dict(covered=[], state="not_requested"),
                    backend_preservation=dict(covered=[], state="not_requested"))
    manifest_bytes = json_bytes(manifest)
    snapshot = digest(manifest_bytes)
    report = dict(state="exported", manifest_sha256=snapshot, zeo_executable_sha256=before[args.frontend],
                  used_axioms=None, theorem_axioms={}, translation_theorem_axioms={})
    proofs = {}
    suggestions = {}
    lean = None
    targets = list(proof_targets(laws, contracts))
    if args.action == "check":
        proofs = {file: read_bytes(args.proofs / file, 131072) for file, _, _ in targets}
        terms = {file: data.decode("utf-8") for file, data in proofs.items()}
        for proof in terms.values():
            current_candidate(proof, snapshot)
    if args.action != "export":
        with tempfile.TemporaryDirectory(prefix="zeo-proof-") as temp:
            lean_exe = args.lean or shutil.which("lean")
            if not lean_exe:
                raise VerificationError("check and suggest require the pinned Lean 4.24.0 distribution")
            lean = Lean(Path(temp), Path(lean_exe).resolve(), semantics)
            lean.compile("Model", artifacts["Model.lean"])
            lean.compile("Obligations", artifacts["Obligations.lean"])
            report["lean"] = {"version": lean.version, "commit": LEAN_COMMIT,
                              "installation_files": {name: sha for name, (_, sha) in lean.installed.items()}}
            if args.action == "check":
                audit, proof_artifacts = lean.audit(targets, terms)
                artifacts.update(proof_artifacts)
                if translation_targets:
                    lean.compile("CheckedIR", artifacts["CheckedIR.lean"])
                    lean.compile("Equivalence", artifacts["Equivalence.lean"])
                    translation_audit, generated = lean.audit(translation_targets, translation_proofs, "Equivalence")
                    artifacts.update(generated)
                    report["translation_theorem_axioms"] = translation_audit
                report.update(state="verified", theorem_axioms=audit,
                              used_axioms=sorted({axiom for axioms in audit.values() for axiom in axioms}),
                              proofs={file: digest(data) for file, data in proofs.items()})
            else:
                audit, suggestions = suggest(args, lean, laws, contracts, types, snapshot, program.bits)
                report.update(state="suggested", candidate_theorem_axioms=audit,
                              unresolved_theorems=sorted(name for _, name, _ in targets if name not in audit),
                              candidates={file: digest(data) for file, data in suggestions.items()})
    if any(read_bytes(args.proofs / file, 131072) != data for file, data in proofs.items()):
        raise VerificationError("proof inputs changed during the operation")
    if program.source_inputs() != sources or frontend(args) != checked:
        raise VerificationError("resolved checked sources changed during the operation")
    if standalone is not None:
        implementation, pair = standalone
        if discover_pair(implementation) != pair:
            raise VerificationError("paired law membership changed during the operation")
    if any(hash_file(path) != old for path, old in before.items()):
        raise VerificationError("verification inputs changed during the operation")
    if lockfile and optional_hash(lockfile) != lock_before:
        raise VerificationError("package lock changed during verification")
    if lean is not None:
        lean.revalidate()
    if semantic_sources() != semantics or (LEAN / "lean-toolchain").read_bytes() != pin:
        raise VerificationError("Lean semantic modules changed during verification")
    if args.action == "suggest" and candidate_snapshot(args.output, previous) != candidates_before:
        raise VerificationError("candidate ownership changed during suggestion")
    for file, data in artifacts.items():
        publish(args.output / file, data)
    if suggestions:
        directory = args.output / "candidates"
        directory.mkdir(exist_ok=True)
        for file, data in suggestions.items():
            publish(directory / file, data)
        publish(args.output / ".zeo-candidates.json", json_bytes({**candidates_before, **report["candidates"]}))
    publish(args.output / "manifest.json", manifest_bytes)
    report["artifacts"] = {name: digest(data) for name, data in artifacts.items()}
    return report


def previous_candidates(args, path):
    previous = {}
    if args.action == "suggest" and path.is_file():
        try:
            old = json.loads(path.read_bytes())
            if (old.get("state") == "suggested" and old.get("manifest_sha256") and
                    old["manifest_sha256"] == optional_hash(args.output / "manifest.json")):
                previous = old.get("candidates", {})
        except (ValueError, AttributeError):
            pass
    return previous


def run_attempt(args):
    path = args.output / "report.json"
    try:
        previous = previous_candidates(args, path)
        publish(path, json_bytes(dict(state="in_progress", used_axioms=None)))
        standalone = None
        if args.input.suffix.lower() == ".zeo" and not (args.laws or args.contracts):
            if args.input.name != args.input_name:
                raise VerificationError("use the exact on-disk filename for a source law input")
            standalone = (args.input, discover_pair(args.input))
        if standalone and standalone[1] is not None:
            if args.target or args.package_cache or args.locked:
                raise VerificationError("package options require a package manifest")
            with tempfile.TemporaryDirectory(prefix="zeo-paired-") as scratch:
                directory = Path(scratch)
                module = directory / "src" / "proof"
                module.mkdir(parents=True)
                paired = {source.name: source for source in standalone}
                for name, source in paired.items():
                    (module / name).write_bytes(source.read_bytes())
                args.input = directory / "package.toml"
                args.input.write_text('manifest-version = 1\n[package]\nname = "proof"\n'
                                      'version = "0.1.0"\nsource-root = "src"\n'
                                      '[targets.proof]\nkind = "static-library"\nroot-module = "proof"\n',
                                      encoding="utf-8")
                report = verify(args, paired, standalone, previous)
        else:
            report = verify(args, standalone=standalone, previous=previous)
    except (VerificationError, OSError, ValueError, KeyError, TypeError, RecursionError,
            subprocess.TimeoutExpired) as error:
        message = str(error) or type(error).__name__
        publish(path, json_bytes(dict(state="failed", used_axioms=None, failure=dict(message=message))))
        print(message, file=sys.stderr)
        return 1
    publish(path, json_bytes(report))
    print(f"{report['state']}: {args.output / 'manifest.json'}")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontend", required=True, type=Path)
    parser.add_argument("command", choices=("verify",))
    parser.add_argument("action", choices=("export", "suggest", "check"))
    parser.add_argument("input", type=Path)
    parser.add_argument("-o", "--output", required=True, type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--laws", type=Path)
    mode.add_argument("--contracts", action="store_true")
    parser.add_argument("--total", action="store_true")
    parser.add_argument("--proofs", type=Path)
    parser.add_argument("--target")
    parser.add_argument("--locked", action="store_true")
    parser.add_argument("--package-cache", type=Path)
    parser.add_argument("--lean", type=Path)
    args = parser.parse_args()
    if (args.action == "check") != (args.proofs is not None):
        parser.error("--proofs is required for check and only accepted for check")
    if args.total and not args.contracts:
        parser.error("--total requires --contracts")
    args.frontend = args.frontend.resolve()
    args.input_name = args.input.name
    args.input = args.input.resolve()
    try:
        args.output.mkdir(parents=True, exist_ok=True)
        with attempt(args.output):
            return run_attempt(args)
    except (VerificationError, OSError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
