#!/usr/bin/env python3
"""Compare the native Zeo resolver with the pinned Rust seed."""

import argparse
from collections import Counter
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib


ROOT = Path(__file__).resolve().parents[1]
SEED = "b5e698e39a356f5495461ce2b74c758d22140e81"


def require(condition, message):
    if not condition:
        raise AssertionError(message)


class Run:
    def __init__(self, out, seed, driver):
        self.out, self.seed, self.driver = out, seed, driver
        self.counts = Counter()

    def command(self, label, program, *args, cwd, status=0, diagnostic=None):
        command = [program, *args]
        result = subprocess.run(command, cwd=cwd, capture_output=True, timeout=120)
        (self.out / f"{label}.stdout").write_bytes(result.stdout)
        (self.out / f"{label}.stderr").write_bytes(result.stderr)
        (self.out / f"{label}.cmd.json").write_text(json.dumps({
            "argv": [str(part) for part in command], "cwd": str(cwd), "exit_code": result.returncode,
        }), encoding="utf-8")
        require(result.returncode == status, f"{label}: exit {result.returncode}, expected {status}")
        if diagnostic is not None:
            require(diagnostic in result.stderr.decode("utf-8"), f"{label}: missing {diagnostic!r}")
        self.counts["commands"] += 1
        return result.stdout.decode("utf-8")

    def resolve(self, label, cwd, *args, status=0, diagnostic=None):
        text = self.command(label, self.driver, "resolve", "package.toml", *args,
                            cwd=cwd, status=status, diagnostic=diagnostic)
        if status:
            require(not text, f"{label}: failed resolution published records")
        return text

    def reject(self, label, cwd, rust, zeo, *args):
        self.command(f"{label}-seed", self.seed, "check", "package.toml", *args,
                     cwd=cwd, status=1, diagnostic=rust)
        self.resolve(f"{label}-zeo", cwd, *args, status=1, diagnostic=zeo)
        self.counts["rejections"] += 1


def write(root, files):
    for name, content in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8", newline="\n")


def manifest(name, extra=""):
    return f"""manifest-version = 1
[package]
name = "{name}"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
{extra}"""


def rows(text, tag):
    escapes = {"\\": "\\", "t": "\t", "n": "\n", "r": "\r"}
    return Counter(tuple(re.sub(r"\\([\\tnr])", lambda m: escapes[m[1]], part)
                         for part in line.split("\t")[1:]) for line in text.split("\n")
                   if line.startswith(tag + "\t"))


def compare_counts(label, actual, expected):
    require(actual == expected, f"{label}: missing {list((expected - actual).items())[:5]}, "
                                f"extra {list((actual - expected).items())[:5]}")


def compare_graph(stage, seed):
    compare_counts("module identities", rows(stage, "module"), Counter(
        tuple(item["id"].rsplit(":", 1)) for item in seed["modules"]))
    compare_counts("source membership", rows(stage, "source"), Counter(
        (*item["id"].rsplit(":", 1), Path(path).name)
        for item in seed["modules"] for path in item["files"]))
    compare_counts("imports", Counter(
        (f"{pkg}:{module}", file, alias, f"{dest}:{name}")
        for pkg, module, file, alias, dest, name in rows(stage, "import").elements()
    ), Counter(
        (item["module"], Path(item["span"]["file"]).name, item["alias"], item["target"])
        for item in seed["imports"] if item["kind"] == "zeo"
    ))
    compare_counts("functions", Counter(
        (pkg, module, kind, name) for pkg, module, _, kind, name, _ in rows(stage, "symbol").elements()
        if kind == "function"
    ), Counter(
        (*item["module"].rsplit(":", 1), item["kind"], item["name"])
        for item in seed["symbols"] if item["kind"] == "function"
    ))


def seed_extent(cwd, files, span):
    # Rust graph columns count UTF-8 bytes. The Zeo records count scalars.
    path = cwd / span["file"]
    if path not in files:
        files[path] = path.read_bytes().split(b"\n")
    lines = files[path]
    first = len(lines[span["line"] - 1][:span["column"] - 1].decode("utf-8")) + 1
    last = len(lines[span["end_line"] - 1][:span["end_column"] - 1].decode("utf-8")) + 1
    return f'{span["line"]}:{first}-{span["end_line"]}:{last}'


def compare_calls(stage, seed, cwd):
    files = {}
    expected = Counter(
        (*call["module"].rsplit(":", 1), Path(span["file"]).name, call["callee"], "call",
         seed_extent(cwd, files, span),
         *call["target"]["module"].rsplit(":", 1), Path(call["target"]["span"]["file"]).name,
         call["target"]["name"])
        for call in seed["calls"] if call["target"] is not None for span in [call["span"]]
    )
    actual = Counter(row for row in rows(stage, "binding").elements() if row[4] == "call")
    compare_counts("call bindings", actual, expected)
    return actual.total()


def graph_case(run):
    workspace = run.out / "graph"
    write(workspace, {
        "package.toml": manifest("consumer", '[dependencies]\nlib = { path = "lib" }\n'),
        "src/app/main.zeo": """use lib as pkg;
use lib.app as selected;
struct Local { answer: i32 }
fn shadow(pkg: Local) -> i32 { return pkg.answer; }
fn main() -> i32 { return selected.answer() + pkg.app.answer() + shadow(Local { answer: 0 }); }
""",
        "src/lib/trap.zeo": "invalid source should stay outside the dependency graph",
        "lib/package.toml": manifest("library", '[dependencies]\nleaf = { path = "../leaf" }\n'),
        "lib/src/root.zeo": "pub fn answer() -> i32 { return 99; }",
        "lib/src/app/lib.zeo": "use leaf.app as leaf_impl; pub fn answer() -> i32 { return leaf_impl.answer(); }",
        "leaf/package.toml": manifest("library"),
        "leaf/src/app/leaf.zeo": "pub fn answer() -> i32 { return 21; }",
    })
    run.command("graph-lock", run.seed, "lock", "package.toml", cwd=workspace)
    seed = json.loads(run.command("graph-seed", run.seed, "check", "package.toml", "--locked",
                                  "--emit-graph=json", cwd=workspace))["targets"][0]
    stage = run.resolve("graph-zeo", workspace, "--locked")
    compare_graph(stage, seed)
    bindings = compare_calls(stage, seed, workspace)
    replay = run.out / "graph-replay"
    shutil.copytree(workspace, replay)
    require(run.resolve("graph-replay", replay, "--locked") == stage, "relocation changed records")
    run.counts.update(modules=len(seed["modules"]), sources=rows(stage, "source").total(),
                      symbols=sum(item["kind"] == "function" for item in seed["symbols"]),
                      imports=rows(stage, "import").total(), bindings=bindings)
    # Use a stale, cyclic local graph with a matching cyclic edge in the lock.
    locked = (workspace / "package.lock").read_text(encoding="utf-8")
    root = tomllib.loads(locked)["root"]
    leaf_id = next(item["id"] for item in tomllib.loads(locked)["packages"] if item["path"] == "leaf")
    before, marker, rest = locked.partition(f'id = "{leaf_id}"')
    require(marker and "[packages.dependencies]" in rest, "cannot locate leaf lock record")
    write(workspace, {
        "leaf/package.toml": manifest("library", '[dependencies]\nconsumer = { path = ".." }\n'),
        "package.lock": before + marker + rest.replace(
            "[packages.dependencies]", f'[packages.dependencies]\nconsumer = "{root}"', 1),
    })
    run.reject("package-cycle", workspace, "dependency/import cycle", "dependency/import cycle", "--locked")


def rejection_cases(run):
    cases = {
        "private-sibling": ({
            "src/app/main.zeo": "fn main() -> i32 { return hidden(); }",
            "src/app/private.zeo": "private fn hidden() -> i32 { return 0; }",
        }, "not visible", "not visible"),
        "private-qualified": ({
            "src/app/main.zeo": "use library; fn main() -> i32 { return library.hidden(); }",
            "src/library/lib.zeo": "private fn hidden() -> i32 { return 0; }",
        }, "not visible", "not visible"),
        "conflicting-name": ({
            "src/app/main.zeo": "fn main() -> i32 { return 0; }",
            "src/app/other.zeo": "fn main() -> i32 { return 1; }",
        }, "duplicate function", "conflicting declaration"),
        "alias-conflict": ({
            "src/app/main.zeo": "use library; use library; fn main() -> i32 { return 0; }",
            "src/library/lib.zeo": "pub fn value() -> i32 { return 0; }",
        }, "duplicate import alias", "duplicate import alias"),
        "module-cycle": ({
            "src/app/main.zeo": "use library; fn main() -> i32 { return 0; }",
            "src/library/lib.zeo": "use app; pub fn value() -> i32 { return 0; }",
        }, "module import cycle", "module import cycle"),
        "proof-import": ({
            "package.toml": manifest("fixture", '[law-targets.external]\nroot-module = "proofs"\n'),
            "src/app/main.zeo": "use proofs; fn main() -> i32 { return 0; }",
            "src/proofs/only.zeo": "law proof(value: i32) ensures(value == value);",
        }, "verification-only law target", "verification-only law target"),
    }
    for label, (files, rust, zeo) in cases.items():
        cwd = run.out / label
        write(cwd, {"package.toml": manifest("fixture"), **files})
        run.reject(label, cwd, rust, zeo)


def discovery_case(run):
    cwd = run.out / "discovery"
    shutil.copytree(ROOT / "tests" / "fixtures" / "test_layout", cwd,
                    ignore=shutil.ignore_patterns("build", ".zeo-cache", "package.lock"))
    seed = run.command("test-list-seed", run.seed, "test", "package.toml", "--list", cwd=cwd)
    stage = run.resolve("test-list-zeo", cwd, "--mode", "test")
    names = {record[4] for record in rows(stage, "symbol") if record[3] == "test"}
    require(names == {line.split(" (", 1)[0].split("::", 2)[-1] for line in seed.splitlines()},
            "test discovery differs")
    require(any(row[2] == "counter_test.zeo" and row[3] == "twice" and row[8] == "counter.zeo"
                for row in rows(stage, "binding")), "paired test did not bind the private helper")
    build = run.resolve("test-list-build", cwd, "--target", "app")
    require(not any(record[3] == "test" for record in rows(build, "symbol")), "build discovered tests")
    require(not any(record[-1].endswith("_test.zeo") for record in rows(build, "source")),
            "build loaded the paired test")
    run.counts["tests"] = len(names)


def law_case(run):
    cwd = run.out / "laws"
    write(cwd, {
        "package.toml": manifest("proof-fixture", '[law-targets.external]\nroot-module = "proofs"\n'),
        "src/app/math.zeo": """private fn witness(value: i32) -> i32 { return value; }
pub fn identity(value: i32) -> i32 { return witness(value); }
fn main() -> i32 { return identity(0); }
law inline_identity(value: i32) ensures(witness(value) == value);
""",
        "src/app/math_law.zeo": "law paired_identity(value: i32) ensures(witness(value) == value);",
        "src/proofs/external.zeo": "use app; law external_identity(value: i32) ensures(app.identity(value) == value);",
    })
    run.command("laws-seed", run.seed, "verify", "export", "package.toml", "-o", "export", cwd=cwd)
    stage = run.resolve("laws-zeo", cwd, "--mode", "law")
    laws = {(row[4], f"{row[0]}:{row[1]}/{row[2]}")
            for row in rows(stage, "symbol") if row[3] == "law"}
    exported = json.loads((cwd / "export" / "manifest.json").read_text(encoding="utf-8"))
    expected = {"inline_identity", "paired_identity", "external_identity"}
    selectors = {(item["selector"]["declaration"], item["selector"]["source"]) for item in exported["laws"]}
    require(laws == selectors and {name for name, _ in laws} == expected, "law discovery differs")
    require(any(row[2] == "math_law.zeo" and row[3] == "witness" and row[8] == "math.zeo"
                for row in rows(stage, "binding")), "paired law did not bind the private helper")
    (cwd / "src" / "app" / "math_law.zeo").write_text("not valid Zeo", encoding="utf-8")
    run.command("proof-isolation-seed", run.seed, "check", "package.toml", "--target", "app", cwd=cwd)
    build = run.resolve("proof-isolation-zeo", cwd, "--target", "app")
    require(not any(row[3] == "law" for row in rows(build, "symbol")), "build discovered laws")
    require(not any(row[-1].endswith("_law.zeo") or row[1] == "proofs" for row in rows(build, "source")),
            "build loaded a proof-only source")
    run.resolve("malformed-pair-zeo", cwd, "--target", "app", "--mode", "law",
                status=1, diagnostic="invalid syntax")
    run.counts["laws"] = len(laws)


def seed_graph(run, label, cwd, *options):
    text = run.command(label, run.seed, "check", "package.toml", "--emit-graph=json", *options, cwd=cwd)
    return json.loads(text)["targets"][0]


MAIN = "fn main() -> i32 { return 0; }"
INTEGRATION = '[targets.it]\nkind = "executable"\nroot-module = "it"\nintegration-test = true\n'


def fixture(run, label, files, extra=""):
    cwd = run.out / label
    write(cwd, {"package.toml": manifest("fixture", extra), "src/app/main.zeo": MAIN, **files})
    return cwd


def path_cases(run):
    for label, gap in (("space-private", " . "), ("comment-private", " /* gap */ .")):
        cwd = fixture(run, label, {
            "src/app/main.zeo": f"use helper; fn main() -> i32 {{ return helper{gap}hidden(); }}",
            "src/helper/lib.zeo": "private fn hidden() -> i32 { return 1; }",
        })
        run.reject(label, cwd, "not visible", "not visible")
    cwd = fixture(run, "private-type", {
        "src/app/main.zeo": "fn read(x: Hidden) -> i32 { return 0; }" + MAIN,
        "src/app/hidden.zeo": "private struct Hidden { value: i32 }",
    })
    run.reject("private-type", cwd, "not visible", "not visible")
    cwd = fixture(run, "generic", {
        "src/app/main.zeo": "fn main() -> i32 { return helper::<i32>(0); }",
        "src/app/helper.zeo": "fn helper<T>(value: T) -> T { return move value; }",
    })
    seed_graph(run, "generic-public-seed", cwd)
    stage = run.resolve("generic-public-zeo", cwd)
    calls = [row for row in rows(stage, "binding").elements() if row[4] == "call"]
    require(len(calls) == 1 and calls[0][3] == "helper" and calls[0][8] == "helper.zeo",
            "generic base did not bind exactly once")
    write(cwd, {"src/app/helper.zeo": "private fn helper<T>(value: T) -> T { return move value; }"})
    run.reject("generic-private", cwd, "visible generic function", "not visible")
    cwd = fixture(run, "scopes", {
        "src/app/main.zeo": """use helper;
struct Local { hidden: i32 }
enum Box { Item(Local), Empty }
fn f(x: Box) -> i32 {
    return match x { Box.Item(helper) if helper.hidden > 0 => helper.hidden, _ => 0, };
}
""" + MAIN,
        "src/helper/lib.zeo": "private const hidden: i32 = 3;",
    })
    seed_graph(run, "pattern-shadow-seed", cwd)
    stage = run.resolve("pattern-shadow-zeo", cwd)
    require(not any(row[3] == "helper.hidden" for row in rows(stage, "binding")), "pattern binding escaped its scope")
    cwd = fixture(run, "spaced-implicit", {
        "src/app/main.zeo": "use lib; fn main() -> i32 { return lib . app /* gap */ . answer(); }",
        "lib/package.toml": manifest("library"),
        "lib/src/app/lib.zeo": "pub fn answer() -> i32 { return 0; }",
    }, '[dependencies]\nlib = { path = "lib" }\n')
    run.command("spaced-implicit-lock", run.seed, "lock", "package.toml", cwd=cwd)
    seed = seed_graph(run, "spaced-implicit-seed", cwd, "--locked")
    stage = run.resolve("spaced-implicit-zeo", cwd, "--locked")
    compare_graph(stage, seed)
    compare_calls(stage, seed, cwd)
    cwd = fixture(run, "diamond", {
        "src/app/main.zeo": "use left.app as l; use right.app as r; fn main() -> i32 { return l.n() + r.n(); }",
        "leaf/package.toml": manifest("leaf"),
        "leaf/src/app/data.zeo": "pub fn n() -> i32 { return 1; }",
        **{name: text for side in ("left", "right") for name, text in (
            (f"{side}/package.toml", manifest(side, '[dependencies]\nleaf = { path = "../leaf" }\n')),
            (f"{side}/src/app/root.zeo", "use leaf.app as f; pub fn n() -> i32 { return f.n(); }"),
        )},
    }, '[dependencies]\nleft = { path = "left" }\nright = { path = "right" }\n')
    run.command("diamond-lock", run.seed, "lock", "package.toml", cwd=cwd)
    seed = seed_graph(run, "diamond-seed", cwd, "--locked")
    stage = run.resolve("diamond-zeo", cwd, "--locked")
    compare_graph(stage, seed)
    run.counts["diamond_bindings"] = compare_calls(stage, seed, cwd)


def target_cases(run):
    cwd = fixture(run, "missing-target-root", {}, '[targets.other]\nkind = "executable"\n')
    run.reject("missing-target-root", cwd, "root-module", "manifest")
    cwd = fixture(run, "bad-integration-kind", {
        "package.toml": manifest("fixture").replace('kind = "executable"', 'kind = "static-library"')
        + "integration-test = true\n",
    })
    run.reject("bad-integration-kind", cwd, "must be executable", "manifest")
    cwd = fixture(run, "integration-overlap", {}, INTEGRATION.replace('root-module = "it"', 'root-module = "app"'))
    run.reject("integration-overlap", cwd, "share root-module", "manifest")
    cwd = fixture(run, "default-target", {
        "src/it/main.zeo": MAIN,
        "src/lib/api.zeo": "pub fn api() -> i32 { return 0; }",
    }, INTEGRATION + '[targets.lib]\nkind = "static-library"\nroot-module = "lib"\n')
    binary = cwd / ("default.exe" if os.name == "nt" else "default")
    run.command("default-target-seed", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
    run.command("default-target-exec", binary, cwd=cwd)
    stage = run.resolve("default-target-zeo", cwd)
    require(rows(stage, "target") == Counter([("app", "app", "executable", "host", "ordinary")]),
            "default build target differs")
    cwd = fixture(run, "wasm-target", {
        "package.toml": manifest("fixture").replace('kind = "executable"', 'kind = "component"')
        + 'world = "wasi:cli/command@0.3.0"\n',
    })
    seed_graph(run, "wasm-target-seed", cwd)
    stage = run.resolve("wasm-target-zeo", cwd)
    require(rows(stage, "target") == Counter([("app", "app", "component", "wasm32-wasip3", "ordinary")]),
            "implicit WASI component platform differs")
    write(cwd, {"package.toml": (cwd / "package.toml").read_text(encoding="utf-8") + 'platform = "host"\n'})
    run.reject("bad-wasm-target", cwd, "requires platform", "manifest")


def test_labels(stage):
    actual = Counter()
    for target, package, module, file, name in rows(stage, "test").elements():
        if target:
            actual[f"{target}::{name}" if name else target] += 1
        else:
            context = module.replace(".", "::") if module else package.split("@", 1)[0]
            actual[f"{context}::{Path(file).stem}::{name}"] += 1
    return actual


def compare_test_list(run, label, cwd, *options):
    seed = run.command(f"{label}-seed", run.seed, "test", "package.toml", "--list", *options, cwd=cwd)
    stage = run.resolve(f"{label}-zeo", cwd, "--mode", "test", *options)
    expected = Counter(line.split(" (", 1)[0] for line in seed.splitlines())
    compare_counts(label, test_labels(stage), expected)
    return stage


def test_cases(run):
    cwd = fixture(run, "all-units", {
        "src/unrelated/u.zeo": 'test "inline" {}',
        "src/unrelated/u_test.zeo": 'test "paired" {}',
    })
    compare_test_list(run, "all-units", cwd)
    write(cwd, {"src/unrelated/u.zeo": 'test "same" {} test "same" {}'})
    run.command("duplicate-test-seed", run.seed, "test", "package.toml", "--list", cwd=cwd,
                status=1, diagnostic="duplicate named test")
    run.resolve("duplicate-test-zeo", cwd, "--mode", "test", status=1, diagnostic="duplicate named test")
    run.counts["rejections"] += 1
    cwd = fixture(run, "legacy-test", {"src/it/main.zeo": MAIN},
                  INTEGRATION.replace("targets.it", "targets.test_demo").replace("integration-test = true", ""))
    compare_test_list(run, "legacy-test", cwd)
    cwd = fixture(run, "integration-isolation", {
        "src/app/main.zeo": MAIN + 'test "unit" {}',
        "src/it/main.zeo": 'use app; test "integration" {}',
    }, INTEGRATION)
    compare_test_list(run, "integration-selected", cwd, "--target", "it")
    write(cwd, {"src/app/main_test.zeo": "invalid Zeo"})
    compare_test_list(run, "integration-isolation", cwd, "--target", "it")
    cwd = fixture(run, "paired-precedence", {
        "src/app/main.zeo": "private fn helper() -> i32 { return 1; } " + MAIN,
        "src/app/main_test.zeo": 'test "paired" { _ = helper(); } private fn helper() -> i32 { return 0; }',
    })
    seed = seed_graph(run, "paired-precedence-seed", cwd)
    stage = run.resolve("paired-precedence-zeo", cwd, "--mode", "test")
    compare_calls(stage, seed, cwd)


def lock_and_intrinsic_cases(run, compiler):
    cwd = fixture(run, "lock-schema", {})
    run.command("lock-schema-generate", run.seed, "lock", "package.toml", cwd=cwd)
    lock = (cwd / "package.lock").read_text(encoding="utf-8")
    for label, field in (("path-hash", 'content-hash = "sha256:' + "0" * 64 + '"'), ("unknown-lock-field", 'unknown = "bad"')):
        write(cwd, {"package.lock": lock.replace('source = "path"', f'source = "path"\n{field}')})
        run.reject(label, cwd, "lock", "lockfile", "--locked")
    cwd = fixture(run, "core-intrinsic", {
        "package.toml": manifest("zeo-compiler", '[dependencies]\n'
            'core = { registry = "zeo", package = "zeo-core", version = "0.2.7" }\n'
            'std = { registry = "zeo", package = "zeo-std", version = "0.2.11" }\n'),
        "src/app/main.zeo": 'use core; fn main() -> i32 { _ = core.text.bytes("abc"); return 0; }',
    })
    shutil.copy2(compiler / "package.lock", cwd)
    options = ("--locked", "--package-cache", compiler / ".zeo-packages")
    seed = seed_graph(run, "core-intrinsic-seed", cwd, *options)
    stage = run.resolve("core-intrinsic-zeo", cwd, *options)
    compare_graph(stage, seed)
    require(rows(stage, "module").total() == 2, "intrinsic call expanded the package module closure")


def physical_law_cases(run):
    extra = '[law-targets.external]\nroot-module = "proofs"\n'
    cwd = fixture(run, "physical-law", {
        "src/app/main.zeo": "use Proofs; " + MAIN,
        "src/proofs/proof.zeo": "law external_law(value: i32) ensures(value == value);",
    }, extra)
    alias = cwd / "src" / "Proofs"
    if not alias.is_dir():
        alias.symlink_to("proofs", target_is_directory=True)
    run.reject("physical-law-import", cwd, "verification-only law target", "verification-only law target")
    write(cwd, {"package.toml": manifest("fixture", extra).replace('root-module = "app"', 'root-module = "Proofs"')})
    run.reject("physical-law-overlap", cwd, "overlaps target", "manifest")


def editable_lock_cases(run):
    extra = '[dependencies]\nlib = { path = "lib" }\n'
    cwd = fixture(run, "canonical-lock", {
        "src/app/main.zeo": "use lib.app as api; fn main() -> i32 { return api.answer(); }",
        "lib/package.toml": manifest("lib"),
        "lib/src/app/lib.zeo": "pub fn answer() -> i32 { return 0; }",
    }, extra)
    run.command("canonical-lock-create", run.seed, "lock", "package.toml", cwd=cwd)
    locked = (cwd / "package.lock").read_text(encoding="utf-8")
    baseline = run.resolve("canonical-lock-zeo", cwd, "--locked")
    # Different declared spellings of the same directory keep the one canonical ID.
    alias = cwd / "LIB"
    if not alias.is_dir():
        alias.symlink_to("lib", target_is_directory=True)
    write(cwd, {"package.toml": manifest("fixture", extra.replace('"lib"', '"./LIB"'))})
    compare_graph(run.resolve("declared-alias-zeo", cwd, "--locked"),
                  seed_graph(run, "declared-alias-seed", cwd, "--locked"))
    require(run.resolve("declared-alias-replay", cwd, "--locked") == baseline, "declared alias changed identity")
    article = next(item for item in tomllib.loads(locked)["packages"] if item["name"] == "lib")
    synthetic = json.dumps({"schema": "zeo-package-logical-v1", "value": {
        "name": "lib", "source": {"kind": "editable", "path": "./lib"},
    }}, separators=(",", ":"))
    alternative = "lib@editable:" + sha256(synthetic.encode()).hexdigest()
    write(cwd, {"package.lock": locked.replace(article["id"], alternative).replace('path = "lib"', 'path = "./lib"')})
    run.reject("aliased-lock", cwd, "differs from the lockfile", "differs from the lockfile", "--locked")
    header, *records = locked.split("[[packages]]")
    write(cwd, {"package.lock": header + "".join("[[packages]]" + item.rstrip() + "\n\n" for item in reversed(records))})
    run.reject("reordered-lock", cwd, "differs from the lockfile", "differs from the lockfile", "--locked")


def namespace_cases(run):
    for label, value_file, type_file, external in (
        ("type-last", "a", "z", False), ("value-last", "z", "a", False), ("cross-type-last", "a", "z", True),
    ):
        module = "helper" if external else "app"
        name = "helper.F" if external else "F"
        cwd = fixture(run, label, {
            "src/app/main.zeo": ("use helper; " if external else "") + f"fn main() -> i32 {{ return {name}; }}",
            f"src/{module}/{value_file}.zeo": ("pub " if external else "") + "const F: i32 = 7;",
            f"src/{module}/{type_file}.zeo": ("pub " if external else "") + "struct F { i: i32 }",
        })
        binary = cwd / ("sample.exe" if os.name == "nt" else "sample")
        run.command(f"{label}-seed-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
        run.command(f"{label}-seed-exec", binary, cwd=cwd, status=7)
        stage = run.resolve(f"{label}-zeo", cwd)
        counts = Counter((row[3], row[4], row[7], row[8]) for row in rows(stage, "binding").elements())
        compare_counts(label, counts, Counter([(name, "value", module, f"{value_file}.zeo")]))
    cwd = fixture(run, "private-value", {
        "src/app/main.zeo": "fn main() -> i32 { return F; }",
        "src/app/value.zeo": "private const F: i32 = 7;",
        "src/app/type.zeo": "struct F { i: i32 }",
        "src/app/function.zeo": "fn F() -> i32 { return 0; }",
    })
    run.reject("private-value", cwd, "unknown binding", "not visible")
    cwd = fixture(run, "function-and-value", {
        "src/app/main.zeo": "fn main() -> i32 { return F() + F; }",
        "src/app/value.zeo": "const F: i32 = 7;",
        "src/app/function.zeo": "fn F() -> i32 { return 0; }",
        "src/app/type.zeo": "struct F { i: i32 }",
    })
    seed = seed_graph(run, "function-value-seed", cwd)
    stage = run.resolve("function-value-zeo", cwd)
    compare_calls(stage, seed, cwd)
    values = Counter(row[8] for row in rows(stage, "binding").elements() if row[3:5] == ("F", "value"))
    compare_counts("value next to function", values, Counter(["value.zeo"]))

    cwd = fixture(run, "tuple-constructor", {
        "src/app/main.zeo": "use helper; fn main() -> i32 { _ = helper.Secret(1); return 0; }",
        "src/helper/a.zeo": "private struct Secret(pub i32);",
    })
    run.reject("private-constructor", cwd, "not visible", "not visible")
    write(cwd, {"src/helper/a.zeo": "pub struct Secret(pub i32);"})
    seed = seed_graph(run, "public-constructor-seed", cwd)
    require(any(item["name"] == "Secret" and item["kind"] == "record" for item in seed["symbols"]),
            "seed graph lacks the public constructor's declaration")
    stage = run.resolve("public-constructor-zeo", cwd)
    require([row[3:5] + row[7:] for row in rows(stage, "binding").elements()] ==
            [("helper.Secret", "type", "helper", "a.zeo", "Secret")], "public tuple constructor did not bind to its type")
    cwd = fixture(run, "record-shorthand", {
        "src/app/main.zeo": "struct A { CODE: i32 } fn f() -> A { return A { CODE }; }" + MAIN,
        "src/app/a.zeo": "private const CODE: i32 = 1;",
    })
    run.reject("private-shorthand", cwd, "unknown binding", "not visible")
    write(cwd, {"src/app/a.zeo": "const CODE: i32 = 1;"})
    for label, expression in (("shorthand", "CODE"), ("uncondensed", "CODE: CODE")):
        write(cwd, {"src/app/main.zeo": f"struct A {{ CODE: i32 }} fn f() -> A {{ return A {{ {expression} }}; }}" + MAIN})
        seed_graph(run, f"{label}-seed", cwd)
        stage = run.resolve(f"{label}-zeo", cwd)
        require([row[8] for row in rows(stage, "binding").elements() if row[3:5] == ("CODE", "value")]
                == ["a.zeo"], f"{label} did not bind the constant")
    for label, main, diagnostic in (
        ("missing-call", "use helper; fn main() -> i32 { return helper.missing(); }", "unknown function"),
        ("missing-type", "use helper; fn f(x: helper.Missing) -> i32 { return 0; }" + MAIN, "unsupported type"),
        ("missing-value", "use helper; fn main() -> i32 { return helper.MISSING; }", "unknown binding"),
    ):
        cwd = fixture(run, label, {"src/app/main.zeo": main, "src/helper/a.zeo": "pub const KNOWN: i32 = 1;"})
        run.reject(label, cwd, diagnostic, "unknown declaration")


LAW = "law same(x: i32) ensures(x == x);"
EXTERNAL = '[law-targets.external]\nroot-module = "proofs"\n'


def law_selection(run, label, cwd, options=(), names=(), failure=None):
    status = int(failure is not None)
    run.command(f"{label}-seed", run.seed, "verify", "export", "package.toml", "-o", f"export-{label}",
                *options, cwd=cwd, status=status, diagnostic=None if failure is None else failure[0])
    stage = run.resolve(f"{label}-zeo", cwd, "--mode", "law", *options, status=status,
                        diagnostic=None if failure is None else failure[1])
    if failure:
        run.counts["rejections"] += 1
        return
    exported = json.loads((cwd / f"export-{label}" / "manifest.json").read_bytes())
    expected = Counter((item["selector"]["declaration"], item["selector"]["source"]) for item in exported["laws"])
    observed = Counter((row[4], f"{row[0]}:{row[1]}/{row[2]}")
                       for row in rows(stage, "symbol").elements() if row[3] == "law")
    compare_counts(label, observed, expected)
    require(Counter(name for name, _ in observed.elements()) == Counter(names), f"{label}: unexpected law selection")


def discovery_recheck(run):
    aliases = ("Other", "other")
    cwd = fixture(run, "law-multi-alias", {
        "src/other/i.zeo": "pub fn answer() -> i32 { return 1; }" + LAW,
        "src/proofs/p.zeo": "use Other; use other as alternate; " + LAW,
    }, EXTERNAL)
    if not (cwd / "src" / aliases[0]).is_dir():
        (cwd / "src" / aliases[0]).symlink_to(aliases[1], target_is_directory=True)
    law_selection(run, "law-one-root-alias", cwd, ("--target", "external"),
                  failure=("resolve to the same directory", "resolve to the same directory"))
    write(cwd, {"src/app/main.zeo": "use Other; " + MAIN + LAW,
                "src/proofs/p.zeo": "use other; " + LAW})
    law_selection(run, "law-suite-root-alias", cwd,
                  failure=("resolve to the same directory", "resolve to the same directory"))
    write(cwd, {"package.toml": manifest("fixture"),
                "src/app/main.zeo": "use Other; " + MAIN + 'test "unit" {}',
                "src/other/i.zeo": 'test "unit" {}'})
    # The seed walks established directory entries on case-insensitive hosts.
    # Avoid treating POSIX symlink traversal policy as a Windows spelling test.
    if os.name == "nt":
        compare_test_list(run, "physical-unit-once", cwd)

    lib = '[targets.lib]\nkind = "static-library"\nroot-module = "lib"\n'
    cwd = fixture(run, "law-default-selection", {
        "src/app/main.zeo": MAIN + LAW,
        "src/lib/lib.zeo": MAIN + LAW.replace("same", "unused"),
    }, lib)
    law_selection(run, "law-default", cwd, names=("same",))
    write(cwd, {"package.toml": manifest("fixture", lib.replace("static-library", "executable"))})
    law_selection(run, "law-ambiguous", cwd, failure=("select a build target", "select a manifest target"))
    cwd = fixture(run, "law-integration-selection", {
        "src/app/main.zeo": MAIN + LAW,
        "src/it/i.zeo": MAIN + LAW.replace("same", "itlaw"),
    }, INTEGRATION)
    law_selection(run, "law-skips-integration", cwd, names=("same",))
    law_selection(run, "law-explicit-integration", cwd, ("--target", "it"), names=("itlaw",))
    write(cwd, {"src/it/i_law.zeo": "invalid Zeo"})
    law_selection(run, "law-skips-bad-integration-pair", cwd, names=("same",))
    cwd = fixture(run, "law-empty", {})
    law_selection(run, "law-empty", cwd, failure=("no inline law", "no laws found"))

    cwd = fixture(run, "unavailable-proof", {"src/app/main.zeo": MAIN + 'test "unit" {}'}, EXTERNAL)
    binary = cwd / ("sample.exe" if os.name == "nt" else "sample")
    run.command("unavailable-proof-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
    run.command("unavailable-proof-exec", binary, cwd=cwd)
    run.resolve("unavailable-proof-zeo", cwd)
    compare_test_list(run, "unavailable-proof-tests", cwd)
    write(cwd, {"package.toml": manifest("fixture", EXTERNAL + '[law-targets.absent]\nroot-module = "bad"\n'),
                "src/proofs/p.zeo": LAW})
    law_selection(run, "law-unselected-unavailable", cwd, ("--target", "external"), names=("same",))


def schema_and_spelling_cases(run):
    for label, field, diagnostic in (("unknown-target-key", "foo = true", "unknown field"),
                                      ("invalid-threading", 'single-threaded = "yes"', "expected a boolean"),
                                      ("invalid-native-array", 'native-dependencies = [false]', "expected a string")):
        cwd = fixture(run, label, {"package.toml": manifest("fixture") + field + "\n"})
        run.reject(label, cwd, diagnostic, "manifest")
    cwd = fixture(run, "law-target-unknown", {
        "src/app/main.zeo": MAIN + LAW, "src/proofs/p.zeo": LAW,
    }, EXTERNAL + 'kind = "executable"\n')
    law_selection(run, "law-target-unknown", cwd, failure=("unknown field", "manifest"))
    for name, start, spelling in (("grouped", "fn f() -> i32 { return 1; }", "(f)()"),
                                   ("nested", "fn f() -> i32 { return 1; }", "((f))()"),
                                   ("grouped-trivia", "fn f() -> i32 { return 1; }", "(\n\tf /* cut */\n)()"),
                                   ("unicode", "fn f(x: Text) -> i32 { return 1; }", 'f("é🙂") + f("y")')):
        cwd = fixture(run, name, {"src/app/main.zeo": start + f"fn main() -> i32 {{ return {spelling}; }}"})
        seed = seed_graph(run, f"{name}-seed", cwd)
        stage = run.resolve(f"{name}-zeo", cwd)
        run.counts["spelling_bindings"] += compare_calls(stage, seed, cwd)


def grouped_module_cases(run):
    cwd = fixture(run, "grouped-modules", {
        "src/app/main.zeo": "use helper as H; fn main() -> i32 { return ((H)).f(); }",
        "src/helper/h.zeo": "private fn f() -> i32 { return 3; }",
    })
    run.reject("grouped-private-call", cwd, "not visible", "not visible")
    write(cwd, {"src/helper/h.zeo": "pub fn other() -> i32 { return 3; }"})
    run.reject("grouped-missing-call", cwd, "unknown function", "unknown declaration")
    write(cwd, {"src/helper/h.zeo": "pub fn f() -> i32 { return 3; }"})
    for label, callee in (("double-module-group", "((H)).f"), ("module-group", "(H).f"),
                          ("mixed-member-group", "((H).f)"), ("plain-module-call", "H.f")):
        write(cwd, {"src/app/main.zeo": f"use helper as H; fn main() -> i32 {{ return {callee}(); }}"})
        seed = seed_graph(run, f"{label}-seed", cwd)
        stage = run.resolve(f"{label}-zeo", cwd)
        run.counts["grouped_module_bindings"] += compare_calls(stage, seed, cwd)
    write(cwd, {"src/app/main.zeo": "use helper as H; fn main() -> i32 { return ((H)).f(); }"})
    binary = cwd / ("grouped.exe" if os.name == "nt" else "grouped")
    run.command("grouped-module-native-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
    run.command("grouped-module-native-exec", binary, cwd=cwd, status=3)


def enum_namespace_cases(run):
    for prefix, module in (("", "app"), ("helper.", "helper")):
        for visibility in ("private", "pub"):
            label = f"enum-{module}-{visibility}"
            uses = "use helper; " if prefix else ""
            extra = "" if visibility == "private" else f"fn constant() -> i32 {{ return {prefix}F; }}"
            cwd = fixture(run, label, {
                "src/app/main.zeo": uses + f"fn pick() -> {prefix}F {{ return {prefix}F.A; }} "
                    f"fn main() -> i32 {{ return match pick() {{ {prefix}F.A => 7, {prefix}F.B => 8, }}; }}" + extra,
                f"src/{module}/a.zeo": f"{visibility} const F: i32 = 9;",
                f"src/{module}/b.zeo": "pub enum F { A, B }",
            })
            seed_graph(run, f"{label}-seed", cwd)
            run.command(f"{label}-emit", run.seed, "emit-c", "package.toml", "-o", "emitted", cwd=cwd)
            binary = cwd / ("enum.exe" if os.name == "nt" else "enum")
            run.command(f"{label}-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
            run.command(f"{label}-exec", binary, cwd=cwd, status=7)
            stage = run.resolve(f"{label}-zeo", cwd)
            bindings = rows(stage, "binding")
            variants = Counter((row[3], row[7], row[8]) for row in bindings.elements()
                               if row[3] in (f"{prefix}F.A", f"{prefix}F.B"))
            compare_counts(label, variants, Counter([(f"{prefix}F.A", module, "b.zeo")] * 2
                                                    + [(f"{prefix}F.B", module, "b.zeo")]))
            if extra:
                constants = Counter(row[8] for row in bindings.elements() if row[3:5] == (f"{prefix}F", "value"))
                compare_counts(f"{label} constant", constants, Counter(["a.zeo"]))
            run.counts["enum_variant_bindings"] += variants.total()


def construction_visibility_cases(run):
    for shape, constructor in (("tuple", "helper.F(7)"), ("named", "helper.F { x: 7 }")):
        for label, access in (("private", "private "), ("module", ""), ("public", "pub ")):
            case = f"{shape}-field-{label}"
            public = label == "public"
            fields = f"({access}i32);" if shape == "tuple" else f"{{ {access}x: i32 }}"
            cwd = fixture(run, case, {
                "src/app/main.zeo": f"use helper; fn main() -> i32 {{ _ = {constructor}; return 0; }}",
                "src/helper/h.zeo": f"pub struct F {fields}",
            })
            if public:
                seed_graph(run, f"{case}-seed", cwd)
                stage = run.resolve(f"{case}-zeo", cwd)
                bindings = Counter(row[3:5] + row[7:] for row in rows(stage, "binding").elements())
                compare_counts(case, bindings, Counter([("helper.F", "type", "helper", "h.zeo", "F")]))
            else:
                run.reject(case, cwd, "field is not visible", "field is not visible")
            if shape == "tuple":
                binary = cwd / ("tuple.exe" if os.name == "nt" else "tuple")
                message = None if public else "field is not visible"
                run.command(f"{case}-emit", run.seed, "emit-c", "package.toml", "-o", "emitted", cwd=cwd,
                            status=int(not public), diagnostic=message)
                run.command(f"{case}-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd,
                            status=int(not public), diagnostic=message)
                if public:
                    run.command(f"{case}-exec", binary, cwd=cwd)

    cwd = fixture(run, "paired-fields", {
        "src/app/main.zeo": MAIN + " struct Named { private x: i32 } struct Tuple(private i32);",
        "src/app/main_test.zeo": 'test "private construction" { _ = Named { x: 7 }; _ = Tuple(7); }',
    })
    run.command("paired-fields-native-test", run.seed, "test", "package.toml", "--target", "app", cwd=cwd)
    stage = compare_test_list(run, "paired-fields", cwd, "--target", "app")
    result = Counter(row[3:5] + row[8:] for row in rows(stage, "binding").elements()
                     if row[2] == "main_test.zeo")
    compare_counts("paired private fields", result, Counter([("Named", "type", "main.zeo", "Named"),
                                                             ("Tuple", "type", "main.zeo", "Tuple")]))
    cwd = fixture(run, "private-fields-via-factory", {
        "src/app/main.zeo": "use helper; fn main() -> i32 { _ = helper.F.new(); return 0; }",
        "src/helper/h.zeo": "pub struct F(private i32); impl F { pub fn new() -> Self { return F(7); } }",
    })
    seed_graph(run, "private-fields-via-factory-seed", cwd)
    run.resolve("private-fields-via-factory-zeo", cwd)


def physical_discovery_cases(run):
    for alias in (("It", "it") if os.name == "nt" else ("it",)):
        suffix = "alias" if alias == "It" else "exact"
        cwd = fixture(run, f"integration-spelling-{suffix}", {
            "src/app/main.zeo": f"use {alias}; " + MAIN,
            "src/it/i.zeo": 'pub fn help() -> i32 { return 1; } test "mine" {}',
        }, INTEGRATION)
        run.command(f"integration-{suffix}-no-unit-seed", run.seed, "test", "package.toml", "--list", "--target", "app",
                    cwd=cwd, status=1, diagnostic="no test target")
        run.resolve(f"integration-{suffix}-no-unit-zeo", cwd, "--mode", "test", "--target", "app", status=1,
                    diagnostic="no tests found")
        run.counts["rejections"] += 1
        write(cwd, {"src/app/main.zeo": f"use {alias}; " + MAIN + 'test "unit" {}'})
        compare_test_list(run, f"integration-unit-{suffix}", cwd, "--target", "app")
        compare_test_list(run, f"integration-suite-{suffix}", cwd)

    overlaps = [("app.bad", "app-exact"), ("proofs.more", "proof-exact")]
    if os.name == "nt":
        overlaps.extend([("App.bad", "app-alias"), ("Proofs.more", "proof-alias")])
    for name, tag in overlaps:
        label = f"unselected-overlap-{tag}"
        cwd = fixture(run, label, {"src/proofs/p.zeo": LAW},
                      EXTERNAL + f'[law-targets.missing]\nroot-module = "{name}"\n')
        law_selection(run, label, cwd, ("--target", "external"), failure=("overlaps target", "manifest"))

    cwd = fixture(run, "proof-root-file", {"src/proofs": "ordinary file",
                  "src/app/main.zeo": MAIN + 'test "unit" {} ' + LAW}, EXTERNAL)
    expected = "must resolve to a directory"
    run.reject("proof-root-file-build", cwd, expected, "manifest")
    run.command("proof-root-file-test-seed", run.seed, "test", "package.toml", "--list",
                cwd=cwd, status=1, diagnostic=expected)
    run.resolve("proof-root-file-test-zeo", cwd, "--mode", "test", status=1, diagnostic="manifest")
    run.counts["rejections"] += 1
    law_selection(run, "proof-root-file-law", cwd, ("--target", "app"), failure=(expected, "manifest"))

    for linked in (True, False):
        label = "law-hard-link" if linked else "law-identical-files"
        cwd = fixture(run, label, {"src/proofs/p.zeo": LAW}, EXTERNAL)
        first, second = cwd / "src/proofs/p.zeo", cwd / "src/proofs/q.zeo"
        if linked:
            second.hardlink_to(first)
            require(first.samefile(second), "test fixture did not preserve file identity")
            law_selection(run, label, cwd, ("--target", "external"),
                          failure=("duplicate source discovery", "duplicate source discovery"))
        else:
            shutil.copyfile(first, second)
            require(not first.samefile(second) and first.read_bytes() == second.read_bytes(),
                    "control files must differ only in identity")
            law_selection(run, label, cwd, ("--target", "external"), names=("same", "same"))
    cwd = fixture(run, "law-hard-link-import", {"src/proofs/p.zeo": "use app; " + LAW}, EXTERNAL)
    (cwd / "src/app/q.zeo").hardlink_to(cwd / "src/proofs/p.zeo")
    law_selection(run, "law-hard-link-import", cwd, ("--target", "external"),
                  failure=("duplicate source discovery", "duplicate source discovery"))


def compare_constructors(stage, seed, cwd, name, kind, count):
    files = {}
    declaration, = (symbol for symbol in seed["symbols"] if symbol["name"] == name and symbol["kind"] == kind)
    destination = (*declaration["module"].rsplit(":", 1), Path(declaration["span"]["file"]).name, name)
    expected = Counter()
    sites = set()
    for call in seed["calls"]:
        if call["target"] is not None:
            continue
        span = call["span"]
        site = (*call["module"].rsplit(":", 1), Path(span["file"]).name, seed_extent(cwd, files, span))
        sites.add(site)
        expected[(*site[:3], call["callee"], "type", site[3], *destination)] += 1
    require(expected.total() == count, f"{cwd.name}: seed constructor count differs")
    actual = Counter(row for row in rows(stage, "binding").elements() if (*row[:3], row[5]) in sites)
    compare_counts("constructor bindings", actual, expected)
    return count


def specialized_reference_cases(run):
    functions = ["(H).f::<i32>", "((H).f)::<i32>", "((H).f::<i32>)", "(H.f)::<i32>",
                 "((H).f)::<i32> /* keep */", "H.f::<i32>", "(H).g /* keep */", "((H)).g", "((H).f)::<i32>"]
    calls = " + ".join(f"{head}()" for head in functions)
    cwd = fixture(run, "specialized-functions", {
        "src/app/main.zeo": f"use helper as H; fn main() -> i32 {{ return {calls}; }}",
        "src/helper/h.zeo": "pub fn f<T>() -> i32 { return 3; } pub fn g() -> i32 { return 3; }",
    })
    seed = seed_graph(run, "specialized-functions-seed", cwd)
    stage = run.resolve("specialized-functions-zeo", cwd)
    count = compare_calls(stage, seed, cwd)
    require(count == rows(stage, "binding").total() == len(functions), "a wrapper emitted a second binding")
    run.counts["specialized_function_bindings"] = count
    run.command("specialized-functions-emit", run.seed, "emit-c", "package.toml", "-o", "emitted", cwd=cwd)
    binary = cwd / ("specialized.exe" if os.name == "nt" else "specialized")
    run.command("specialized-functions-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
    run.command("specialized-functions-exec", binary, cwd=cwd, status=3 * len(functions))

    heads = ["(H.F)::<i32>", "((H).F)::<i32>", "(H).F::<i32>", "(H.F::<i32>)", "H.F::<i32>"]
    statements = " ".join(f"_ = {head}(7);" for head in heads)
    cwd = fixture(run, "specialized-constructors", {
        "src/app/main.zeo": f"use helper as H; fn main() -> i32 {{ {statements} return 0; }}",
        "src/helper/h.zeo": "pub struct F<T>(pub T);",
    })
    seed = seed_graph(run, "specialized-constructors-seed", cwd)
    stage = run.resolve("specialized-constructors-zeo", cwd)
    compare_calls(stage, seed, cwd)
    count = compare_constructors(stage, seed, cwd, "F", "record", len(heads))
    require(rows(stage, "binding").total() == count, "a constructor wrapper emitted a second binding")
    run.counts["specialized_tuple_bindings"] = count
    binary = cwd / ("tuple.exe" if os.name == "nt" else "tuple")
    run.command("specialized-constructors-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
    run.command("specialized-constructors-exec", binary, cwd=cwd)

    for index, (head, module, visibility) in enumerate((
        ("H.F.A", "helper", "pub"), ("(H.F).A", "helper", "pub"), ("(H).F.A", "helper", "pub"),
        ("H.F.A", "helper", "private"), ("F.A", "app", "private"),
    )):
        label = f"variant-constructor-{index}"
        prefix = "H." if module == "helper" else ""
        use = "use helper as H; " if prefix else ""
        cwd = fixture(run, label, {
            "src/app/main.zeo": use + f"fn main() -> i32 {{ return match {head}(7) "
                f"{{ {prefix}F.A(x) => x, {prefix}F.B => 2, }}; }}",
            f"src/{module}/h.zeo": "pub enum F { A(i32), B }",
            f"src/{module}/a.zeo": f"{visibility} const F: i32 = 9;",
        })
        seed = seed_graph(run, f"{label}-seed", cwd)
        stage = run.resolve(f"{label}-zeo", cwd)
        compare_calls(stage, seed, cwd)
        run.counts["enum_constructor_bindings"] += compare_constructors(stage, seed, cwd, "F", "enum", 1)
        if index == 0:
            binary = cwd / ("variant.exe" if os.name == "nt" else "variant")
            run.command(f"{label}-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
            run.command(f"{label}-exec", binary, cwd=cwd, status=7)


def specialization_lookup_cases(run):
    generic_error = "generic call requires one visible generic function"
    private_enum = "private enum F<T> { A(T), B }"
    for label, declaration, grouped, diagnostic in (
        ("enum", private_enum, False, generic_error),
        ("grouped-enum", private_enum, True, generic_error),
        ("named", "private struct F<T> { pub x: T }", True, "named struct requires brace construction"),
    ):
        case = f"specialization-shadow-{label}"
        function = "fn F(x: i32) -> i32 { return 4; }" if grouped else ""
        head = "const F: i32 = 0; return (F)" if grouped else "return F"
        cwd = fixture(run, case, {
            "src/app/a.zeo": f"struct F<T>(pub T); {function}",
            "src/app/main.zeo": f"{declaration} fn main() -> i32 {{ {head}::<i32>(7).0; }}",
        })
        run.reject(case, cwd, diagnostic, "explicit specialization requires")

    private_tuple = "private struct F<T>(pub T);"
    for label, declaration in (("tuple", private_tuple), ("enum", private_enum)):
        case = f"specialization-paired-{label}"
        cwd = fixture(run, case, {
            "src/app/m.zeo": private_tuple + " fn main() -> i32 { return 0; }",
            "src/app/m_test.zeo": declaration + ' test "probe" { const F: i32 = 0; _ = (F)::<i32>(7); }',
        })
        failure = run.command(f"{case}-seed", run.seed, "test", "package.toml", cwd=cwd, status=1,
                              diagnostic="1 test(s) failed")
        require(generic_error in failure, f"{case}: expected an ambiguous specialization")
        run.resolve(f"{case}-zeo", cwd, "--mode", "test", status=1, diagnostic="conflicting declaration")
        run.counts["rejections"] += 1

    for label, access, generics, fields, invokes_function in (
        ("ordinary-function", "pub", "", "pub", False),
        ("private-function", "private", "", "pub", False),
        ("private-template", "private", "<T>", "pub", False),
        ("visible-template", "pub", "<T>", "private", True),
    ):
        case = f"specialization-{label}"
        heads = ("H.F::<i32>", "((H).F)::<i32> /* keep */")
        expression = " + ".join(f"{head}(7)" + ("" if invokes_function else ".0") for head in heads)
        cwd = fixture(run, case, {
            "src/app/main.zeo": f"use helper as H; fn main() -> i32 {{ return {expression}; }}",
            "src/helper/h.zeo": f"pub struct F<T>({fields} T);",
            "src/helper/z.zeo": f"{access} fn F{generics}(x: i32) -> i32 {{ return 2; }}",
        })
        seed = seed_graph(run, f"{case}-seed", cwd)
        stage = run.resolve(f"{case}-zeo", cwd)
        calls = compare_calls(stage, seed, cwd)
        if invokes_function:
            require(calls == len(heads), f"{case}: missing calls to the visible template")
        else:
            require(calls == 0, f"{case}: captured a constructor")
            compare_constructors(stage, seed, cwd, "F", "record", len(heads))
        require(rows(stage, "binding").total() == len(heads), f"{case}: duplicate or missing binding")
        binary = cwd / ("specialization.exe" if os.name == "nt" else "specialization")
        run.command(f"{case}-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
        run.command(f"{case}-exec", binary, cwd=cwd, status=4 if invokes_function else 14)
        run.counts["specialization_lookup_bindings"] += len(heads)

    for label, main, definitions, name, expected in (
        ("local-tuple", "const F: i32 = 4; return (F)::<i32>(7).0 + F;",
         {"src/app/h.zeo": "struct F<T>(pub T); fn F(x: i32) -> i32 { return 2; }"}, "F", 11),
        ("aliased-tuple", "const H: i32 = 4; return (H.F)::<i32>(7).0 + H;",
         {"src/helper/h.zeo": "pub struct F<T>(pub T);"}, "F", 11),
        ("local-template", "const f: i32 = 4; return (f)::<i32>() + f::<i32>() + f;",
         {"src/app/h.zeo": "fn f<T>() -> i32 { return 3; }"}, "f", 10),
        ("aliased-template", "const H: i32 = 4; return H.f::<i32>() + ((H).f)::<i32> /* keep */() + H;",
         {"src/helper/h.zeo": "pub fn f<T>() -> i32 { return 3; }"}, "f", 10),
    ):
        case = f"specialization-{label}"
        use = "use helper as H; " if label.startswith("aliased") else ""
        cwd = fixture(run, case, {"src/app/main.zeo": use + f"fn main() -> i32 {{ {main} }}", **definitions})
        seed = seed_graph(run, f"{case}-seed", cwd)
        stage = run.resolve(f"{case}-zeo", cwd)
        count = compare_calls(stage, seed, cwd)
        if label.endswith("tuple"):
            require(count == 0, f"{case}: captured a constructor")
            count = compare_constructors(stage, seed, cwd, name, "record", 1)
        else:
            require(count == 2, f"{case}: missing specialized calls under local shadowing")
        require(rows(stage, "binding").total() == count, f"{case}: a local value emitted a declaration binding")
        binary = cwd / ("specialization.exe" if os.name == "nt" else "specialization")
        run.command(f"{case}-build", run.seed, "build", "package.toml", "-o", binary, cwd=cwd)
        run.command(f"{case}-exec", binary, cwd=cwd, status=expected)
        run.counts["specialization_lookup_bindings"] += count

    for label, local, source, head in (
        ("ordinary-before-private-field", "", "pub fn F(x: i32) -> i32 { return 2; }", "H.F::<i32>"),
        ("local-before-private-field", "const H: i32 = 0; ", "", "(H.F)::<i32>"),
        ("private-field-control", "", "", "((H).F)::<i32>"),
    ):
        case = f"specialization-{label}"
        cwd = fixture(run, case, {
            "src/app/main.zeo": f"use helper as H; fn main() -> i32 {{ {local}_ = {head}(7); return 0; }}",
            "src/helper/h.zeo": "pub struct F<T>(private T);",
            "src/helper/z.zeo": source,
        })
        message = "field is not visible"
        run.reject(case, cwd, message, message)
        for action, output in (("emit-c", "emitted"), ("build", "specialization")):
            run.command(f"{case}-{action}", run.seed, action, "package.toml", "-o", output,
                        cwd=cwd, status=1, diagnostic=message)


def integration_root_compatibility(run):
    if os.name != "nt":
        return
    integration = ("it::integration only",)
    misclassified = ("it::i::integration only",)
    for index, (spelling, options, seed_names, zeo_names) in enumerate((
        ("IT", (), integration + misclassified, integration),
        ("IT", ("--target", "app"), misclassified, ()),
        ("IT", ("--target", "it"), integration, integration),
        ("it", ("--target", "app"), (), ()),
    )):
        label = f"integration-case-{index}"
        cwd = fixture(run, label, {"src/it/i.zeo": 'test "integration only" {}'},
                      INTEGRATION.replace('root-module = "it"', f'root-module = "{spelling}"'))
        seed_status = int(not seed_names)
        missing = "no test target" if seed_status else None
        listing = run.command(f"{label}-seed-list", run.seed, "test", "package.toml", "--list", *options,
                              cwd=cwd, status=seed_status, diagnostic=missing)
        native = run.command(f"{label}-seed-native", run.seed, "test", "package.toml", *options,
                             cwd=cwd, status=seed_status, diagnostic=missing)
        compare_counts(f"{label} seed listing", Counter(line.split(" (", 1)[0] for line in listing.splitlines()),
                       Counter(seed_names))
        compare_counts(f"{label} seed execution", Counter(line[5:] for line in native.splitlines() if line.startswith("PASS ")),
                       Counter(seed_names))
        stage = run.resolve(f"{label}-zeo", cwd, "--mode", "test", *options, status=int(not zeo_names),
                            diagnostic=None if zeo_names else "no tests found")
        compare_counts(f"{label} physical discovery", test_labels(stage), Counter(zeo_names))
        run.counts["integration_casing_cases"] += 1


def verified_parity(run):
    cwd = run.out / "verified-parity"
    shutil.copytree(ROOT / "examples" / "verified-parity", cwd, ignore=shutil.ignore_patterns("build", ".zeo-cache"))
    paired = cwd / "src" / "encode" / "flag_law.zeo"
    original = paired.read_bytes()
    paired.write_bytes(b"invalid Zeo\n")

    def check(label, target, count):
        options = ("--target", target) if target else ()
        run.command(f"parity-{label}-seed", run.seed, "verify", "export", "package.toml",
                    "-o", f"export-{label}", *options, cwd=cwd)
        stage = run.resolve(f"parity-{label}-zeo", cwd, "--mode", "law", *options)
        exported = json.loads((cwd / f"export-{label}" / "manifest.json").read_bytes())
        expected = Counter((item["selector"]["declaration"], item["selector"]["source"]) for item in exported["laws"])
        observed = Counter((row[4], f"{row[0]}:{row[1]}/{row[2]}")
                           for row in rows(stage, "symbol").elements() if row[3] == "law")
        compare_counts(f"verified parity {label} laws", observed, expected)
        require(observed.total() == count, f"verified parity {label}: expected {count} laws")

    check("wire", "wire", 1)
    check("roundtrip", "roundtrip", 1)
    paired.write_bytes(original)
    check("app", "app", 2)
    check("suite", "", 4)
    run.counts["verified_parity_selections"] = 4


def native_abi(run, compiler):
    out = run.out / "abi-emit"
    run.command("abi-emit", run.seed, "emit-c", "package.toml", "-o", out, "--target", "zeo-dev", cwd=compiler)
    declarations = {}
    typedefs = {}
    for path in out.rglob("*.c"):
        text = path.read_text(encoding="utf-8")
        for typ, alias in re.findall(r"^typedef (uint8_t \*) (zeo_type_\w+);$", text, re.MULTILINE):
            typedefs[alias] = f"typedef {typ} {alias};"
        for declaration in re.findall(
            r"^((?:uint32_t|uintptr_t) (zdev_(?:canonical_directory|payload_is_regular_entry|source_identity))\([^)]+\);)$",
            text, re.MULTILINE,
        ):
            declarations[declaration[1]] = declaration[0]
    require(len(declarations) == 3, "seed did not emit the three filesystem ABI declarations")
    prototypes = "\n".join(declarations.values())
    aliases = "\n".join(typedefs[key] for key in sorted(set(re.findall(r"zeo_type_\w+", prototypes))))
    source = (compiler / "src/native/payload_path.c").as_posix()
    probe = run.out / "abi.c"
    probe.write_text(f'#define _XOPEN_SOURCE 700\n#include <stdint.h>\n{aliases}\n{prototypes}\n'
                     f'#include "{source}"\n', encoding="utf-8")
    if os.name == "nt":
        run.command("abi-compile", "cl", "/nologo", "/std:c11", "/Zs", "/WX", probe, cwd=run.out)
    else:
        run.command("abi-compile", os.environ.get("CC", "cc"), "-std=c11", "-fsyntax-only", "-Werror", probe, cwd=run.out)
    run.counts["abi_prototypes"] = len(declarations)


def compiler_case(run, compiler, replay):
    options = ("--target", "zeo-dev", "--locked")
    seed = json.loads(run.command("compiler-seed", run.seed, "check", "package.toml", *options,
                                  "--emit-graph=json", cwd=compiler))["targets"][0]
    stage = run.resolve("compiler-zeo", compiler, *options, "--mode", "test")
    compare_graph(stage, seed)
    graph_modules = rows(stage, "module")
    require(run.resolve("compiler-replay", replay, *options, "--mode", "test") == stage,
            "compiler replay differs")
    require((compiler / "package.lock").read_bytes() == (replay / "package.lock").read_bytes(),
            "compiler replay uses a different lock")
    run.counts["compiler_modules"] = len(graph_modules)
    run.counts["compiler_packages"] = len(rows(stage, "package"))
    run.counts["compiler_imports"] = rows(stage, "import").total()
    run.counts["compiler_sources"] = rows(stage, "source").total()
    build = run.resolve("compiler-build", compiler, *options)
    require(run.resolve("compiler-build-replay", replay, *options) == build, "build replay differs")
    require(set(rows(build, "module")) < set(graph_modules), "compiler build loaded the test-only closure")
    require(not any(record[-1].endswith("_test.zeo") for record in rows(build, "source")),
            "compiler build loaded a paired test")
    # Mutate only a private copy of the pinned package inputs.
    tampered = run.out / "tampered-packages"
    shutil.copytree(compiler / ".zeo-packages", tampered)
    dependency = tampered / "zeo" / "zeo-core" / "0.2.7" / "src" / "testing" / "testing.zeo"
    dependency.write_bytes(dependency.read_bytes() + b"\n")
    cache_args = ("--package-cache", tampered)
    run.command("compiler-tampered-seed", run.seed, "check", "package.toml", *options, *cache_args,
                cwd=compiler, status=1, diagnostic="integrity verification")
    run.resolve("compiler-tampered-zeo", compiler, *options, *cache_args, status=1,
                diagnostic="integrity verification")
    run.counts["rejections"] += 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("seed", "driver", "compiler", "replay", "out"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    run = Run(out, args.seed.resolve(), args.driver.resolve())
    graph_case(run)
    rejection_cases(run)
    discovery_case(run)
    law_case(run)
    path_cases(run)
    target_cases(run)
    test_cases(run)
    lock_and_intrinsic_cases(run, args.compiler.resolve())
    physical_law_cases(run)
    editable_lock_cases(run)
    namespace_cases(run)
    discovery_recheck(run)
    schema_and_spelling_cases(run)
    grouped_module_cases(run)
    enum_namespace_cases(run)
    construction_visibility_cases(run)
    physical_discovery_cases(run)
    specialized_reference_cases(run)
    specialization_lookup_cases(run)
    integration_root_compatibility(run)
    verified_parity(run)
    native_abi(run, args.compiler.resolve())
    compiler_case(run, args.compiler.resolve(), args.replay.resolve())
    report = dict(seed_revision=SEED, **run.counts)
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
