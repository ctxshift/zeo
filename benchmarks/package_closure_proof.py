#!/usr/bin/env python3
"""Replay the locked checker closure against a separately built Rust oracle."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess

from package_closure_sites import Inventory, SourceOracle, argument_list, declaration_key, reconcile
from resolver_differential import SEED, compare_graph, require


OPTIONS = ["package.toml", "--target", "zeo-dev", "--locked"]
JSON = "--diagnostic-format=json"


def store(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def run(out, label, binary, cwd, args, env=None):
    argv = [str(binary), *args]
    result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=420)
    (out / f"{label}.stdout").write_bytes(result.stdout)
    (out / f"{label}.stderr").write_bytes(result.stderr)
    store(out / f"{label}.json", {
        "argv": argv, "cwd": str(cwd), "status": result.returncode,
        "candidate_path": env and env["PATH"],
    })
    require(result.returncode in (0, 1), f"{label} terminated with status {result.returncode}")
    return result


def seed_graph(out, label, seed, cwd):
    result = run(out, label, seed, cwd, ["check", *OPTIONS, "--emit-graph=json"])
    require(result.returncode == 0 and not result.stderr, f"{label} did not accept the locked inputs")
    return json.loads(result.stdout)["targets"][0]


def copy_ignored(directory, names, root, omit_paired):
    if ".zeo-packages" in Path(directory).parts:
        return []
    ignored = {".zeo-cache", "build"} & set(names) if Path(directory) == root else set()
    if omit_paired:
        ignored.update(name for name in names if name.endswith(("_test.zeo", "_law.zeo")))
    return ignored


def source_paths(graph):
    return {path for module in graph["modules"] for path in module["files"]}


def build_check(out, label, candidate, workspace, env, oracle):
    resolution = run(out, label + "-resolve", candidate, workspace, ["resolve", *OPTIONS], env)
    require(resolution.returncode == 0, f"{label} did not resolve")
    compare_graph(resolution.stdout.decode(), oracle)
    check = run(out, label + "-check", candidate, workspace, ["check", *OPTIONS, JSON], env)
    inventory = run(out, label + "-inventory", candidate, workspace,
                    ["types", *OPTIONS, "--partial", JSON], env)
    require((check.returncode, check.stderr) == (inventory.returncode, inventory.stderr),
            f"{label} inventory changed the strict check")
    return resolution.stdout, inventory.stdout, check.stderr, check.returncode


def diagnostics(result, workspace):
    if result.returncode == 0:
        require(not result.stderr, "accepted check emitted diagnostics")
        return []
    output = json.loads(result.stderr)["diagnostics"]
    prefix = workspace.as_posix().casefold() + "/"
    for item in output:
        for extent in [item["primary"], *item["related"]]:
            path = extent["path"].replace("\\", "/").removeprefix("//?/")
            extent["path"] = path[len(prefix):] if path.casefold().startswith(prefix) else path
    return output


def mutation(out, label, seed, candidate, workspace, env, file, before, after, baseline):
    path = workspace / file
    original = path.read_bytes()
    require(original.count(before) == 1, f"{label} is no longer a unique source edit")
    try:
        path.write_bytes(original.replace(before, after))
        reference = run(out, label + "-seed", seed, workspace, ["check", *OPTIONS, JSON])
        actual = run(out, label + "-candidate", candidate, workspace, ["check", *OPTIONS, JSON], env)
    finally:
        path.write_bytes(original)
    require(reference.returncode == actual.returncode == 1, f"{label} was accepted")
    expected = diagnostics(reference, workspace)
    changes = diagnostics(actual, workspace)
    for item in baseline:
        if item in changes:
            changes.remove(item)
    require(changes == expected, f"{label} diagnostic comparison failed")
    return len(expected)



def proof_mutations(oracle, data, reachable):
    records = [line.split("\t") for line in data.decode().splitlines() if line]

    def select(tag, name):
        name_index = 4 if tag == "checked" else 3
        return next(row for row in records if row[0] == tag and row[name_index] == name)

    def drop(name, predicate, error):
        retained = [row for row in records if not predicate(row)]
        check(name, retained, error)

    def edit(name, predicate, transform, error):
        edited = [transform(row) if predicate(row) else row for row in records]
        check(name, edited, error)

    def check(name, edited, error):
        require(edited != records, f"control did not change evidence: {name}")
        try:
            reconcile(oracle, Inventory("\n".join("\t".join(row) for row in edited).encode()))
        except AssertionError as failure:
            require(error in str(failure), f"{name} failed for the wrong reason: {failure}")
            rejected[name] = str(failure)
        else:
            raise AssertionError(f"proof accepted corrupted evidence: {name}")

    def reached(row):
        return (declaration_key(row[1:4]), argument_list(row[4])) in reachable

    rejected = {}
    main = select("reachable", "main")
    for tag, name, error in (
        ("reachable", "main", "missing reachable instance"),
        ("method", "status", "declaration dispositions differ"),
        ("checked", "check_source", "declaration dispositions differ"),
    ):
        matching = select(tag, name)
        drop(f"omit-{name}-{tag}", lambda row: row == matching, error)
    heap = next(row for row in records if row[0] == "instance" and row[3] == "heap" and reached(row))
    drop("omit-heap-disposition", lambda row: row == heap, "checked calls without a body disposition")
    drop("omit-heap-instance", lambda row: row == heap or row[0] == "checked-call" and row[1:5] == heap[1:5],
         "missing or unchecked reachable body")
    drop("omit-build-text-3", lambda row: row[0] == "reachable" and row[3:5] == ["build_text", "usize=3"],
         "missing reachable instance")
    edit("trailing-build-text-arguments",
         lambda row: row[0] == "reachable" and row[3:5] == ["build_text", "usize=3"],
         lambda row: [*row[:4], "usize=3>, bool", *row[5:]], "trailing text in serialized arguments")
    drop("omit-writer-methods", lambda row: row[0] == "method" and row[3].startswith("write_"),
         "declaration dispositions differ")
    drop("omit-reachable-imports", lambda row: row[0] == "c-import" and (declaration_key(row[1:4]), ()) in reachable,
         "C import declaration spans")
    drop("omit-all-reachable", lambda row: row[0] == "reachable", "missing reachable instance")
    drop("omit-reachable-and-calls", lambda row: row[0] in ("reachable", "checked-call"),
         "missing reachable instance")
    drop("omit-mappers", lambda row: row[0] == "checked-call" and row[5] == "mapper", "missing mapper")
    edit("alter-substitutions", lambda row: row[0] == "checked-call" and row[5] == "substitution",
         lambda row: [*row[:12], "bool"], "wrong substitution")
    main_span = list(map(str, oracle.spans[declaration_key(main[1:4])]))
    edit("retarget-mappers", lambda row: row[0] == "checked-call" and row[5] == "mapper",
         lambda row: [*row[:9], *main_span, row[12]], "wrong mapper target")
    edit("mark-main-unsupported", lambda row: row[0] == "checked" and row[2:5] == main[1:4],
         lambda row: ["unsupported", *row[1:]], "body and declaration dispositions differ")
    edit("mark-specialization-unsupported", lambda row: row == heap,
         lambda row: [*row[:-1], "unsupported"], "missing or unchecked reachable body")
    for tag, row in (("reachable", main), ("instance", heap), ("call", next(
            row for row in records if row[0] == "checked-call" and row[5] == "substitution" and reached(row)))):
        check(f"duplicate-{tag}", [*records, row], "duplicate")

    specialized = {}
    for row in records:
        if row[0] != "checked-call" or row[5] != "substitution" or not row[4] or not reached(row):
            continue
        key = tuple(row[1:4] + row[6:9])
        if key in specialized and specialized[key] != row[12]:
            drop("omit-one-caller-substitution", lambda other: other == row, "missing substitution")
            edit("alter-one-caller-substitution", lambda other: other == row,
                 lambda other: [*other[:12], specialized[key]], "wrong substitution")
            break
        specialized[key] = row[12]
    else:
        raise AssertionError("no repeated call site across concrete callers for specialization controls")

    for caller, calls in oracle.calls.items():
        for site, call in calls.items():
            if not call["candidates"]:
                continue
            selected = next((row for row in records if row[0] == "checked-call" and row[5] == "call"
                             and declaration_key(row[1:4]) == oracle.by_span[caller] and reached(row)
                             and tuple(row[6:9]) == tuple(map(str, site))), None)
            if selected is None:
                continue
            other = next(list(map(str, oracle.locations.span(target["span"]))) for target in call["candidates"]
                         if list(map(str, oracle.locations.span(target["span"]))) != selected[9:12])
            edit("retarget-one-concrete-dispatch", lambda row: row == selected,
                 lambda row: [*row[:9], *other, row[12]], "wrong call target")
            return rejected
    raise AssertionError("no reachable concrete dispatch for the retargeting control")


def compare_checked_sites(out, graph, workspace, data, *, negative_controls=False):
    oracle = SourceOracle(graph, workspace)
    inventory = Inventory(data)
    edges, counts = reconcile(oracle, inventory)
    reached = {decl for decl, _ in edges}
    methods = Counter(status for kind, status in inventory.declarations.values() if kind == "Method")
    declarations = Counter(status for kind, status in inventory.declarations.values() if kind != "Method")
    unsupported = sorted(decl for decl, (_, status) in inventory.declarations.items() if status == "unsupported")
    controls = proof_mutations(oracle, data, edges) if negative_controls else {}
    foreign = sorted((decl, inventory.foreign[decl]) for decl in reached & inventory.foreign.keys())
    store(out / "site-comparison.json", {
        "reachable_instances": [{"caller": owner, "edges": sites} for owner, sites in sorted(edges.items())],
        "seed_direct_closure": sorted(oracle.direct_reach),
        "declarations": [{"declaration": decl, "kind": kind, "status": status}
                         for decl, (kind, status) in sorted(inventory.declarations.items())],
        "reachable_foreign": foreign,
        "unsupported": unsupported,
        "rejected_evidence_mutations": controls,
    })
    return {
        "declarations": dict(declarations), "methods": dict(methods),
        "reachable_bodies": len(edges),
        "reachable_specializations": sum(bool(arguments) for _, arguments in edges),
        "specializations": dict(Counter(status for (_, arguments), status in inventory.instances.items() if arguments)),
        "c_imports": len(inventory.foreign), "reachable_c_imports": len(foreign),
        "oracle_direct_source_reachable_bodies": len(oracle.direct_reach),
        "oracle_direct_source_reach_without_candidate_reach": 0,
        "rejected_evidence_mutations": len(controls),
        "oracle_call_comparison": {
            "direct_match": counts["resolved_oracle_calls"] - counts["concrete_dispatches"],
            "candidate_match": counts["concrete_dispatches"],
            "inactive_candidate_branch": counts["inactive_branch_calls"],
            "checked_site_without_oracle_target": counts["targetless_oracle_calls"],
        },
        **counts,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("seed", "seed-lsp", "candidate", "compiler", "out"):
        parser.add_argument(f"--{flag}", type=Path, required=True)
    parser.add_argument("--revision", required=True)
    args = parser.parse_args()
    out, source = args.out.resolve(), args.compiler.resolve()
    seed, lsp, candidate = args.seed.resolve(), args.seed_lsp.resolve(), args.candidate.resolve()
    out.mkdir(parents=True)
    env = os.environ.copy()
    env["PATH"] = ""
    require(shutil.which("rustc", path=env["PATH"]) is None, "candidate PATH contains rustc")
    unfiltered = seed_graph(out, "oracle-unfiltered", seed, source)
    oracle_root = out / "oracle"
    shutil.copytree(source, oracle_root, ignore=lambda directory, names: copy_ignored(directory, names, source, True))
    oracle = seed_graph(out, "oracle-build", seed, oracle_root)
    delta = source_paths(unfiltered) - source_paths(oracle)
    require(source_paths(oracle) <= source_paths(unfiltered), "build selection added a source")
    require(all(path.endswith(("_test.zeo", "_law.zeo")) or "/src/testing/" in path for path in delta),
            f"build selection dropped ordinary sources {delta}")
    relocated = out / "relocated"
    shutil.copytree(source, relocated, ignore=lambda directory, names: copy_ignored(directory, names, source, False))
    with ThreadPoolExecutor(max_workers=2) as executor:
        original = executor.submit(build_check, out, "clean", candidate, source, env, oracle)
        moved = executor.submit(build_check, out, "relocated", candidate, relocated, env, oracle)
        clean, repeat = original.result(), moved.result()
    require(clean == repeat, "relocation changed the locked check")
    baseline = json.loads(clean[2])["diagnostics"] if clean[2] else []
    require(clean[3] == 0, "the candidate rejected the locked executable closure")
    counts = compare_checked_sites(out, oracle, oracle_root, clean[1], negative_controls=True)
    typed_slice_helpers = ("same_slice", "expect_eq_slice", "expect_ne_slice")
    typed_slice_records = sum(
        any(name in item.get("name", item.get("callee", "")) for name in typed_slice_helpers)
        for group in ("symbols", "calls") for item in oracle[group]
    )
    summary = {
        "revision": args.revision, "seed_revision": SEED,
        "sha256": {str(path): sha256(path.read_bytes()).hexdigest() for path in (seed, lsp, candidate)},
        "strict_exit": clean[3], "strict_diagnostics": baseline,
        "oracle_selection_delta": sorted(delta), "oracle_sources": len(source_paths(oracle)),
        "typed_slice_helper_records": typed_slice_records,
        "oracle_graph": {field: len(value) for field, value in oracle.items() if isinstance(value, list)},
        **counts,
    }
    store(out / "summary.json", summary)
    summary["matched_mutation_diagnostics"] = {
        "decode_argument": mutation(
            out, "decode-argument", seed, candidate, relocated, env, "src/lexer/literal.zeo",
            b"decode_into(raw, token.span.start, spec,", b"decode_into(raw, token.span.start, true,", baseline),
        "decode_visibility": mutation(
            out, "decode-visibility", seed, candidate, relocated, env, "src/lexer/literal.zeo",
            b"pub fn decode(", b"fn decode(", baseline),
    }
    store(out / "summary.json", summary)
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
