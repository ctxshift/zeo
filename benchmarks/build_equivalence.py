"""Generate and measure matched Zeo, Rust, and Go build graphs."""

import argparse
import hashlib
import json
import report_paths
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import statistics
import subprocess
import sys
import time


def host_config():
    if os.name == "nt":
        return {
            "platform": "windows",
            "rust_target": "x86_64-pc-windows-msvc",
            "rust_toolchain": "1.91.1-x86_64-pc-windows-msvc",
            "go_os": "windows",
            "exe_suffix": ".exe",
            "native_default": "cl",
        }
    if sys.platform.startswith("linux"):
        return {
            "platform": "linux",
            "rust_target": "x86_64-unknown-linux-gnu",
            "rust_toolchain": "1.91.1-x86_64-unknown-linux-gnu",
            "go_os": "linux",
            "exe_suffix": "",
            "native_default": "cc",
        }
    raise ValueError("supported hosts are Windows x64 and Linux x64")


ROOT = Path(__file__).resolve().parents[1]
LANGUAGES = ("zeo", "rust", "go")
CASES = ("cold", "unchanged", "private-body", "public-signature")
ROTATIONS = (
    ("zeo", "rust", "go"),
    ("rust", "go", "zeo"),
    ("go", "zeo", "rust"),
)
LAYERS = 8
WIDTH = 16
SEED = 7
MASK = (1 << 32) - 1
EDIT_NODE = "node_l3_n00"
NATIVE_BUILD_OVERRIDE_NAMES = ("CC", "CL", "_CL_", "CFLAGS", "LINK", "_LINK_")


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return sha256_bytes(path.read_bytes())


def stable_hash(value):
    return sha256_bytes(json.dumps(value, sort_keys=True, separators=(",", ":")).encode())


def canonical_graph():
    nodes = []
    for layer in range(LAYERS):
        for index in range(WIDTH):
            name = f"node_l{layer}_n{index:02d}"
            dependencies = [] if layer == 0 else [
                f"node_l{layer - 1}_n{index:02d}",
                f"node_l{layer - 1}_n{(index + 5) % WIDTH:02d}",
            ]
            nodes.append({
                "id": name,
                "layer": layer,
                "index": index,
                "dependencies": dependencies,
                "multiplier": 2 * ((layer * WIDTH + index) % 31) + 3,
                "addend": (layer * WIDTH + index) * 17 + 11,
            })
    root_dependencies = [f"node_l{LAYERS - 1}_n{index:02d}" for index in range(WIDTH)]
    return {"layers": LAYERS, "width": WIDTH, "nodes": nodes,
            "root": {"id": "app", "dependencies": root_dependencies}}


def direct_consumers(graph, node_id):
    consumers = [node["id"] for node in graph["nodes"] if node_id in node["dependencies"]]
    if node_id in graph["root"]["dependencies"]:
        consumers.append("app")
    return consumers


def oracle(graph, seed=SEED):
    values = {}
    for node in graph["nodes"]:
        if not node["dependencies"]:
            combined = seed
        else:
            left = values[node["dependencies"][0]]
            right = values[node["dependencies"][1]]
            combined = (left + right) & MASK
        values[node["id"]] = (combined * node["multiplier"] + node["addend"]) & MASK
    result = 0
    for dependency in graph["root"]["dependencies"]:
        result = (result + values[dependency]) & MASK
    return result


def write_text(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8", newline="\n")


def zeo_node(node):
    uses = "".join(f"use {dependency};\n" for dependency in node["dependencies"])
    if node["dependencies"]:
        expression = (
            f"intrinsic.num.wrapping_add({node['dependencies'][0]}.run(value), "
            f"{node['dependencies'][1]}.run(value))"
        )
    else:
        expression = "value"
    body = (
        f"    const combined: u32 = {expression};\n"
        f"    return intrinsic.num.wrapping_add(intrinsic.num.wrapping_mul(combined, {node['multiplier']}), "
        f"{node['addend']});\n"
    )
    return f"use intrinsic;\n{uses}pub fn run(value: u32) -> u32 {{\n{body}}}\n"


def rust_node(node):
    uses = "".join(f"use {dependency};\n" for dependency in node["dependencies"])
    if node["dependencies"]:
        expression = (
            f"{node['dependencies'][0]}::run(value)"
            f".wrapping_add({node['dependencies'][1]}::run(value))"
        )
    else:
        expression = "value"
    return (
        f"{uses}pub fn run(value: u32) -> u32 {{\n"
        f"    let combined = {expression};\n"
        f"    combined.wrapping_mul({node['multiplier']}).wrapping_add({node['addend']})\n"
        "}\n"
    )


def go_node(node):
    imports = ""
    if node["dependencies"]:
        imports = "import (\n" + "".join(
            f'\t"example.com/zeo-build-equivalence/{dependency}"\n'
            for dependency in node["dependencies"]
        ) + ")\n\n"
        expression = f"{node['dependencies'][0]}.Run(value) + {node['dependencies'][1]}.Run(value)"
    else:
        expression = "value"
    return (
        f"package {node['id']}\n\n{imports}"
        "func Run(value uint32) uint32 {\n"
        f"\tcombined := {expression}\n"
        f"\treturn combined*{node['multiplier']} + {node['addend']}\n"
        "}\n"
    )


def rust_manifest(node):
    dependencies = "".join(
        f'{dependency} = {{ path = "../{dependency}" }}\n' for dependency in node["dependencies"]
    )
    return (
        "[package]\n"
        f'name = "{node["id"]}"\n'
        'version = "0.0.0"\n'
        'edition = "2024"\n\n'
        f"[dependencies]\n{dependencies}"
    )


def rust_lockfile(graph):
    packages = [{"id": "build_equivalence_app",
                 "dependencies": graph["root"]["dependencies"]}, *graph["nodes"]]
    output = "# This file is automatically @generated by the benchmark generator.\nversion = 4\n"
    for package in packages:
        output += f'\n[[package]]\nname = "{package["id"]}"\nversion = "0.0.0"\n'
        dependencies = sorted(package["dependencies"])
        if dependencies:
            output += "dependencies = [\n"
            output += "".join(f' "{dependency}",\n' for dependency in dependencies)
            output += "]\n"
    return output


def source_paths(graph):
    paths = {language: {} for language in LANGUAGES}
    for node in graph["nodes"]:
        name = node["id"]
        paths["zeo"][name] = f"{name}/node.zeo"
        paths["rust"][name] = f"{name}/src/lib.rs"
        paths["go"][name] = f"{name}/node.go"
    paths["zeo"]["app"] = "main.zeo"
    paths["rust"]["app"] = "app/src/main.rs"
    paths["go"]["app"] = "app/main.go"
    return paths


def render_sources(graph, expected):
    sources = {language: {} for language in LANGUAGES}
    paths = source_paths(graph)
    for node in graph["nodes"]:
        name = node["id"]
        sources["zeo"][paths["zeo"][name]] = zeo_node(node)
        sources["rust"][paths["rust"][name]] = rust_node(node)
        sources["go"][paths["go"][name]] = go_node(node)
    root_dependencies = graph["root"]["dependencies"]
    zeo_uses = "".join(f"use {dependency};\n" for dependency in root_dependencies)
    zeo_sum = "\n".join(
        f"    result = intrinsic.num.wrapping_add(result, {dependency}.run({SEED}));"
        for dependency in root_dependencies
    )
    sources["zeo"][paths["zeo"]["app"]] = (
        f"use intrinsic;\n{zeo_uses}fn main() -> i32 {{\n    var result: u32 = 0;\n{zeo_sum}\n"
        f"    if result == {expected} {{ return 42; }}\n    return 1;\n}}\n"
    )
    rust_uses = "".join(f"use {dependency};\n" for dependency in root_dependencies)
    rust_sum = "\n".join(
        f"    result = result.wrapping_add({dependency}::run({SEED}));"
        for dependency in root_dependencies
    )
    sources["rust"][paths["rust"]["app"]] = (
        f"{rust_uses}fn main() {{\n    let mut result: u32 = 0;\n{rust_sum}\n"
        f"    std::process::exit(if result == {expected} {{ 42 }} else {{ 1 }});\n}}\n"
    )
    go_imports = "".join(
        f'\t"example.com/zeo-build-equivalence/{dependency}"\n'
        for dependency in root_dependencies
    )
    go_sum = "\n".join(
        f"\tresult += {dependency}.Run({SEED})" for dependency in root_dependencies
    )
    sources["go"][paths["go"]["app"]] = (
        f'package main\n\nimport (\n{go_imports}\t"os"\n)\n\nfunc main() {{\n'
        f"\tvar result uint32\n{go_sum}\n\tif result == {expected} {{\n\t\tos.Exit(42)\n\t}}\n"
        "\tos.Exit(1)\n}\n"
    )
    return sources


def edit_patches(graph, sources):
    paths = source_paths(graph)
    node = next(item for item in graph["nodes"] if item["id"] == EDIT_NODE)
    consumers = direct_consumers(graph, EDIT_NODE)
    patches = {language: {case: [] for case in CASES} for language in LANGUAGES}
    zeo_path = paths["zeo"][EDIT_NODE]
    rust_path = paths["rust"][EDIT_NODE]
    go_path = paths["go"][EDIT_NODE]
    patches["zeo"]["private-body"] = [{
        "file": zeo_path,
        "before": f"intrinsic.num.wrapping_add(intrinsic.num.wrapping_mul(combined, {node['multiplier']}), {node['addend']})",
        "after": f"intrinsic.num.wrapping_add({node['addend']}, intrinsic.num.wrapping_mul(combined, {node['multiplier']}))",
    }]
    patches["rust"]["private-body"] = [{
        "file": rust_path,
        "before": f"combined.wrapping_mul({node['multiplier']}).wrapping_add({node['addend']})",
        "after": f"{node['addend']}u32.wrapping_add(combined.wrapping_mul({node['multiplier']}))",
    }]
    patches["go"]["private-body"] = [{
        "file": go_path,
        "before": f"combined*{node['multiplier']} + {node['addend']}",
        "after": f"{node['addend']} + combined*{node['multiplier']}",
    }]
    public_target = {
        "zeo": [("run(value: u32)", "run(value: u32, adjustment: u32)"),
                (f"{node['addend']});", f"intrinsic.num.wrapping_add({node['addend']}, adjustment));")],
        "rust": [("run(value: u32)", "run(value: u32, adjustment: u32)"),
                 (f"wrapping_add({node['addend']})", f"wrapping_add({node['addend']}).wrapping_add(adjustment)")],
        "go": [("Run(value uint32)", "Run(value uint32, adjustment uint32)"),
               (f" + {node['addend']}", f" + {node['addend']} + adjustment")],
    }
    for language, replacements in public_target.items():
        target_path = paths[language][EDIT_NODE]
        for before, after in replacements:
            patches[language]["public-signature"].append(
                {"file": target_path, "before": before, "after": after}
            )
    for consumer in consumers:
        for language in LANGUAGES:
            path = paths[language][consumer]
            separator = "." if language == "zeo" else "::" if language == "rust" else "."
            function = "run" if language != "go" else "Run"
            before = f"{EDIT_NODE}{separator}{function}(value)"
            after = f"{EDIT_NODE}{separator}{function}(value, 0)"
            if before not in sources[language][path]:
                raise ValueError(f"missing public consumer call in {language}/{path}")
            patches[language]["public-signature"].append(
                {"file": path, "before": before, "after": after}
            )
    return patches


def apply_patch_map(source_map, patches):
    revised = dict(source_map)
    for patch in patches:
        content = revised[patch["file"]]
        if content.count(patch["before"]) != 1:
            raise ValueError(f"edit match count differs: {patch}")
        revised[patch["file"]] = content.replace(patch["before"], patch["after"])
    return revised


def hash_sources(source_map):
    return {path: sha256_bytes(content.encode()) for path, content in sorted(source_map.items())}


def generate(output):
    output.mkdir(parents=True, exist_ok=False)
    graph = canonical_graph()
    expected = oracle(graph)
    sources = render_sources(graph, expected)
    patches = edit_patches(graph, sources)
    for language in LANGUAGES:
        for relative, content in sources[language].items():
            write_text(output / language / relative, content)
    rust_members = [node["id"] for node in graph["nodes"]] + ["app"]
    write_text(output / "rust/Cargo.toml", "[workspace]\nresolver = \"3\"\nmembers = [\n" +
               "".join(f'    "{member}",\n' for member in rust_members) + "]\n\n" +
               "[profile.dev]\nopt-level = 3\nlto = false\nincremental = true\n"
               "codegen-units = 1\noverflow-checks = true\ndebug = 1\n")
    write_text(output / "rust/Cargo.lock", rust_lockfile(graph))
    for node in graph["nodes"]:
        write_text(output / "rust" / node["id"] / "Cargo.toml", rust_manifest(node))
    root_node = {"id": "build_equivalence_app", "dependencies": graph["root"]["dependencies"]}
    write_text(output / "rust/app/Cargo.toml", rust_manifest(root_node))
    write_text(output / "go/go.mod", "module example.com/zeo-build-equivalence\n\ngo 1.27\n")
    paths = source_paths(graph)
    changed = {
        case: {language: sorted({patch["file"] for patch in patches[language][case]})
               for language in LANGUAGES}
        for case in CASES
    }
    scenario_hashes = {}
    for case in CASES:
        scenario_hashes[case] = {}
        for language in LANGUAGES:
            revised = apply_patch_map(sources[language], patches[language][case])
            scenario_hashes[case][language] = hash_sources(revised)
    language_details = {}
    for language in LANGUAGES:
        language_details[language] = {
            "semantic_source_nodes": len(sources[language]),
            "semantic_paths": paths[language],
            "baseline_source_sha256": hash_sources(sources[language]),
            "representational_files": {
                str(path.relative_to(output / language)).replace("\\", "/"): sha256_file(path)
                for path in sorted((output / language).rglob("*")) if path.is_file()
                and str(path.relative_to(output / language)).replace("\\", "/")
                not in sources[language]
            },
        }
    cfg = host_config()
    manifest = {
        "schema": "zeo.build-equivalence-fixture.v1",
        "graph": graph,
        "graph_sha256": stable_hash(graph),
        "expected_u32": expected,
        "expected_exit": 42,
        "edit_node": EDIT_NODE,
        "edit_node_direct_consumers": direct_consumers(graph, EDIT_NODE),
        "cases": list(CASES),
        "patches": patches,
        "changed_semantic_sources": changed,
        "scenario_source_sha256": scenario_hashes,
        "languages": language_details,
        "settings": {
            "zeo": {"profile": "iteration", "runtime_checks": "on"},
            "rust": {"version": "1.91.1", "opt_level": 3, "lto": False,
                     "incremental": True, "codegen_units": 1, "overflow_checks": True,
                     "target": cfg["rust_target"]},
            "go": {"version": "1.27.0", "compiler": "gc", "GOOS": cfg["go_os"],
                   "GOARCH": "amd64", "GOAMD64": "v1", "CGO_ENABLED": "0",
                   "pgo": "off", "trimpath": True, "buildvcs": False},
        },
        "language_model_differences": [
            "Zeo modules are source directories, Rust nodes are workspace crates, and Go nodes are packages.",
            "Cargo.toml files, the Rust workspace root, and go.mod are representational files, not semantic graph nodes.",
            "Rust and Zeo spell wrapping arithmetic explicitly; Go uint32 arithmetic is defined modulo 2^32.",
            "The public edit adds a zero adjustment and updates the same two direct consumers in every language.",
        ],
    }
    write_text(output / "manifest.json", json.dumps(manifest, indent=2) + "\n")
    return manifest


def load_manifest(fixture):
    return json.loads((fixture / "manifest.json").read_text(encoding="utf-8"))


def apply_scenario(fixture, language, case, manifest=None):
    manifest = manifest or load_manifest(fixture)
    for patch in manifest["patches"][language][case]:
        path = fixture / language / patch["file"]
        content = path.read_text(encoding="utf-8")
        if content.count(patch["before"]) != 1:
            raise ValueError(f"edit match count differs: {patch}")
        write_text(path, content.replace(patch["before"], patch["after"]))
    actual = {
        path: sha256_file(fixture / language / path)
        for path in manifest["languages"][language]["semantic_paths"].values()
    }
    if actual != manifest["scenario_source_sha256"][case][language]:
        raise ValueError(f"{language} {case} source hashes do not match manifest")


def terminate_process_tree(process):
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                       capture_output=True, check=False)
    else:
        os.killpg(process.pid, signal.SIGKILL)


def execute(args, timeout, env=None, cwd=None):
    started = time.perf_counter()
    try:
        process = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   env=env, cwd=cwd, start_new_session=os.name != "nt")
    except OSError as error:
        return {"command": list(args), "exit": None, "launch_error": str(error),
                "seconds": time.perf_counter() - started, "stdout": "", "stderr": str(error)}
    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        terminate_process_tree(process)
        stdout, stderr = process.communicate()
        return {"command": list(args), "exit": None, "timeout": True,
                "seconds": time.perf_counter() - started,
                "stdout": stdout.decode(errors="replace"), "stderr": stderr.decode(errors="replace")}
    except KeyboardInterrupt:
        terminate_process_tree(process)
        stdout, stderr = process.communicate()
        return {"command": list(args), "exit": process.returncode, "interrupted": True,
                "seconds": time.perf_counter() - started,
                "stdout": stdout.decode(errors="replace"), "stderr": stderr.decode(errors="replace")}
    return {"command": list(args), "exit": process.returncode,
            "seconds": time.perf_counter() - started,
            "stdout": stdout.decode(errors="replace"), "stderr": stderr.decode(errors="replace")}


def cache_inventory(path):
    if not path.exists():
        return {"exists": False, "files": 0, "bytes": 0}
    files = [item for item in path.rglob("*") if item.is_file()]
    return {"exists": True, "files": len(files), "bytes": sum(item.stat().st_size for item in files)}


def cleaned_environment(names=(), prefixes=()):
    environment = dict(os.environ)
    removed = {}
    for key in list(environment):
        if key in names or any(key.startswith(prefix) for prefix in prefixes):
            removed[key] = environment.pop(key)
    return environment, removed


def reject_cargo_ancestry_config(directory):
    candidates = []
    current = directory.resolve()
    for parent in (current, *current.parents):
        candidates.extend((parent / ".cargo/config.toml", parent / ".cargo/config"))
    found = [str(path) for path in candidates if path.is_file()]
    if found:
        raise ValueError(f"Cargo config in project ancestry is not allowed: {found}")


def build_spec(language, tools, fixture, sample_root):
    cfg = host_config()
    cache = sample_root / "cache" / language
    artifacts = sample_root / "artifacts"
    artifacts.mkdir(parents=True, exist_ok=True)
    if language == "zeo":
        environment, removed = cleaned_environment(names=NATIVE_BUILD_OVERRIDE_NAMES)
        environment["CC"] = str(tools["native"])
        artifact = artifacts / f"zeo{cfg['exe_suffix']}"
        command = [str(tools["zeo"]), "build", str(fixture / "zeo"), "-o", str(artifact),
                   "--cache-dir", str(cache), "--profile", "iteration", "--runtime-checks", "on"]
        relevant_environment = {key: environment.get(key) for key in ("CC", "CL", "_CL_", "INCLUDE", "LIB")}
        relevant_environment["neutralized_ambient"] = removed
        cwd = ROOT
    elif language == "rust":
        reject_cargo_ancestry_config(fixture / "rust")
        environment, removed = cleaned_environment(
            names=(*NATIVE_BUILD_OVERRIDE_NAMES,
                   "RUSTC", "RUSTDOC", "RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC_WRAPPER",
                   "RUSTC_WORKSPACE_WRAPPER", "CARGO_HOME", "CARGO_TARGET_DIR",
                   "CARGO_INCREMENTAL", "CARGO_ENCODED_RUSTFLAGS", "CARGO_CONFIG",
                   "RUSTC_BOOTSTRAP", "RUSTUP_TOOLCHAIN", "RUSTUP_HOME"),
            prefixes=("CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_"))
        target = cache / "target"
        cargo_home = cache / "cargo-home"
        artifact = target / cfg["rust_target"] / "debug" / f"build_equivalence_app{cfg['exe_suffix']}"
        command = [str(tools["cargo"]), "build", "--manifest-path", str(fixture / "rust/Cargo.toml"),
                   "--package", "build_equivalence_app", "--offline", "--locked",
                   "--target", cfg["rust_target"]]
        environment.update({"CARGO_TARGET_DIR": str(target), "CARGO_INCREMENTAL": "1",
                            "CARGO_HOME": str(cargo_home), "RUSTC": str(tools["rustc"])})
        relevant_environment = {key: environment[key] for key in
                                ("CARGO_TARGET_DIR", "CARGO_INCREMENTAL", "CARGO_HOME", "RUSTC")}
        relevant_environment.update({"target": cfg["rust_target"],
                                "neutralized_ambient": removed,
                                "registry_relevance": "none; workspace has no external dependencies"})
        cwd = fixture / "rust"
    else:
        environment, removed = cleaned_environment(prefixes=("GO",))
        artifact = artifacts / f"go{cfg['exe_suffix']}"
        gomodcache = sample_root / "cache/go-mod"
        command = [str(tools["go"]), "build", "-trimpath", "-buildvcs=false", "-pgo=off",
                   "-o", str(artifact), "./app"]
        environment.update({"GOOS": cfg["go_os"], "GOARCH": "amd64", "GOAMD64": "v1",
                            "CGO_ENABLED": "0", "GOCACHE": str(cache),
                            "GOMODCACHE": str(gomodcache), "GOENV": "off",
                            "GOTOOLCHAIN": "local", "GOEXPERIMENT": "", "GOFLAGS": "",
                            "GOCACHEPROG": ""})
        relevant_environment = {key: environment[key] for key in
                                ("GOOS", "GOARCH", "GOAMD64", "CGO_ENABLED", "GOCACHE",
                                 "GOMODCACHE", "GOENV", "GOTOOLCHAIN", "GOEXPERIMENT",
                                 "GOFLAGS", "GOCACHEPROG")}
        relevant_environment["neutralized_ambient"] = removed
        relevant_environment["module_cache_relevance"] = "none; module has no external dependencies"
        cwd = fixture / "go"
    return {"language": language, "command": command, "cwd": str(cwd), "env": environment,
            "recorded_environment": relevant_environment, "cache": cache, "artifact": artifact}


def capture_command(args, timeout=30, env=None):
    return execute(args, timeout, env=env)


def compiler_identity(compiler):
    return {"path": str(compiler), "sha256": sha256_file(compiler),
            "source_version": None, "source_revision": None, "provenance": "unknown"}


def resolved_command_path(command):
    result = capture_command(command)
    if result["exit"] != 0:
        raise ValueError(f"tool resolution failed: {command}: {result['stderr']}")
    path = Path(result["stdout"].strip()).resolve()
    if not path.is_file():
        raise ValueError(f"resolved tool does not exist: {path}")
    return path, result


def controlled_go_environment():
    cfg = host_config()
    environment, _ = cleaned_environment(prefixes=("GO",))
    environment.update({"GOOS": cfg["go_os"], "GOARCH": "amd64", "GOAMD64": "v1",
                        "CGO_ENABLED": "0", "GOENV": "off", "GOTOOLCHAIN": "local",
                        "GOEXPERIMENT": "", "GOFLAGS": "", "GOCACHEPROG": ""})
    return environment


def exact_tools(compiler):
    cfg = host_config()
    toolchain = cfg["rust_toolchain"]
    rustc_path, rustc_resolution = resolved_command_path(
        ["rustup", "which", "--toolchain", toolchain, "rustc"])
    cargo_path, cargo_resolution = resolved_command_path(
        ["rustup", "which", "--toolchain", toolchain, "cargo"])
    if shutil.which("mise"):
        go_path, go_resolution = resolved_command_path(["mise", "which", "go"])
    else:
        go_resolved = shutil.which("go")
        if not go_resolved:
            raise ValueError("cannot resolve go executable")
        go_path = Path(go_resolved).resolve()
        go_resolution = {"command": ["which", "go"], "exit": 0, "stdout": str(go_path), "stderr": ""}
    native_candidate = (
        shutil.which("cl")
        if os.name == "nt"
        else (shutil.which(os.environ.get("CC") or "") or shutil.which("cc") or shutil.which("gcc"))
    )
    native_path = Path(native_candidate or "").resolve()
    if not native_path.is_file():
        raise ValueError(f"cannot resolve the configured {cfg['native_default']} compiler")
    rustc = capture_command([str(rustc_path), "-vV"])
    cargo = capture_command([str(cargo_path), "-vV"])
    go_environment = controlled_go_environment()
    go = capture_command([str(go_path), "version"], env=go_environment)
    go_env = capture_command([str(go_path), "env", "GOOS", "GOARCH", "GOAMD64",
                              "GOEXPERIMENT", "GOENV", "GOTOOLCHAIN"], env=go_environment)
    for name, result in (("rustc", rustc), ("cargo", cargo), ("go", go), ("go env", go_env)):
        if result["exit"] != 0:
            raise ValueError(f"{name} is unavailable: {result['stderr']}")
    if not rustc["stdout"].startswith("rustc 1.91.1 ") or \
            f"host: {cfg['rust_target']}" not in rustc["stdout"]:
        raise ValueError(f"rustc is not pinned 1.91.1 with the {cfg['rust_target']} host")
    if not cargo["stdout"].startswith("cargo 1.91.1 ") or \
            f"host: {cfg['rust_target']}" not in cargo["stdout"]:
        raise ValueError(f"Cargo is not pinned 1.91.1 with the {cfg['rust_target']} host")
    if not re.search(r"\bgo1\.27\.0\b", go["stdout"]):
        raise ValueError("go is not pinned 1.27.0")
    resolved_paths = {
        "zeo": compiler, "rustc": rustc_path, "cargo": cargo_path,
        "go": go_path, "native": native_path,
    }
    executable_identities = {}
    for name, path in resolved_paths.items():
        if not path.is_file():
            raise ValueError(f"cannot resolve {name} executable")
        executable_identities[name] = {"path": str(path.resolve()), "sha256": sha256_file(path)}
    return {
        "zeo": compiler_identity(compiler),
        "rustc": rustc, "cargo": cargo, "go": go, "go_env": go_env,
        "resolutions": {"rustc": rustc_resolution, "cargo": cargo_resolution,
                        "go": go_resolution},
        "paths": {name: str(path) for name, path in resolved_paths.items()},
        "executable_identities": executable_identities,
    }


def checkout_identity():
    revision = capture_command(["git", "rev-parse", "HEAD"])
    tree = capture_command(["git", "rev-parse", "HEAD^{tree}"])
    status = capture_command(["git", "status", "--porcelain=v1", "--untracked-files=normal"])
    for name, result in (("revision", revision), ("tree", tree), ("status", status)):
        if result["exit"] != 0:
            raise ValueError(f"cannot capture checkout {name}: {result['stderr']}")
    text = status["stdout"]
    return {"revision": revision["stdout"].strip(), "tree": tree["stdout"].strip(),
            "dirty": bool(text), "status": text.splitlines(),
            "status_sha256": sha256_bytes(text.encode())}


def host_environment(notes, native=None):
    result = {"platform": platform.platform(), "machine": platform.machine(),
              "logical_cpus": os.cpu_count(), "notes": notes,
              "filesystem_cache": "not flushed; ordinary warm OS filesystem state"}
    if os.name == "nt":
        query = ("@{cpu=(Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,"
                 "NumberOfLogicalProcessors); ram=(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory; "
                 "disks=(Get-PhysicalDisk | Select-Object FriendlyName,MediaType,BusType,Size); "
                 "volume=(Get-Volume -DriveLetter C | Select-Object FileSystemType,Size,SizeRemaining); "
                 "power=(powercfg /getactivescheme)} | ConvertTo-Json -Depth 4")
        result["windows"] = capture_command(["powershell", "-NoProfile", "-Command", query])
        result["native_compiler"] = capture_command([str(native or "cl"), "/Bv"])
    else:
        result["linux"] = {
            "cpu": capture_command(["lscpu", "--json"]),
            "disks": capture_command(["lsblk", "--json", "-o", "NAME,MODEL,ROTA,SIZE,TRAN"]),
            "filesystem": capture_command(["df", "-T", str(Path.cwd())]),
            "ram": Path("/proc/meminfo").read_text(encoding="utf-8") if Path("/proc/meminfo").exists() else None,
            "power": "unavailable; operator must describe in notes",
        }
        result["native_compiler"] = capture_command([str(native or "cc"), "--version"])
    return result


def measure_one(language, case, sample, order, tools, sample_root, build_timeout, oracle_timeout):
    fixture = sample_root / "fixture"
    manifest = generate(fixture)
    spec = build_spec(language, tools, fixture, sample_root)
    record = {"language": language, "case": case, "sample": sample, "language_order": list(order),
              "order_index": order.index(language), "fixture_manifest_sha256": sha256_file(fixture / "manifest.json"),
              "graph_sha256": manifest["graph_sha256"],
              "changed_semantic_sources": manifest["changed_semantic_sources"][case][language],
              "command": spec["command"], "cwd": spec["cwd"],
              "environment": spec["recorded_environment"],
              "cache_state": "empty at timed start" if case == "cold" else "independently primed persistent cache"}
    record["cache_before_prime"] = cache_inventory(spec["cache"])
    if case != "cold":
        record["prime"] = execute(spec["command"], build_timeout, env=spec["env"], cwd=spec["cwd"])
        record["cache_after_prime"] = cache_inventory(spec["cache"])
        if record["prime"].get("interrupted"):
            record["interrupted"] = True
            record["failure"] = "cache priming interrupted"
            return record
        if record["prime"]["exit"] != 0:
            record["failure"] = "cache priming failed or timed out"
            return record
    apply_scenario(fixture, language, case, manifest)
    record["cache_at_timed_start"] = cache_inventory(spec["cache"])
    record["build"] = execute(spec["command"], build_timeout, env=spec["env"], cwd=spec["cwd"])
    if record["build"].get("interrupted"):
        record["interrupted"] = True
        record["failure"] = "build interrupted"
        return record
    if record["build"]["exit"] != 0:
        record["failure"] = "build failed or timed out"
        return record
    if not spec["artifact"].is_file():
        record["failure"] = "build succeeded without publishing the expected executable"
        return record
    record["artifact"] = {"path": str(spec["artifact"]), "sha256": sha256_file(spec["artifact"]),
                          "bytes": spec["artifact"].stat().st_size}
    record["oracle"] = execute([str(spec["artifact"])], oracle_timeout)
    record["oracle"]["expected_exit"] = manifest["expected_exit"]
    if record["oracle"].get("interrupted"):
        record["interrupted"] = True
        record["failure"] = "executable oracle interrupted"
        return record
    if record["oracle"]["exit"] != manifest["expected_exit"]:
        record["failure"] = "executable oracle failed or timed out"
    return record


def summarize(records):
    summary = {}
    for case in CASES:
        for language in LANGUAGES:
            selected = [record for record in records
                        if record["case"] == case and record["language"] == language]
            durations = [record["build"]["seconds"] for record in selected
                         if "failure" not in record and "build" in record]
            summary[f"{case}/{language}"] = {
                "observations": len(selected), "successes": len(durations),
                "failures": len(selected) - len(durations),
                "median_seconds": statistics.median(durations) if durations else None,
                "minimum_seconds": min(durations) if durations else None,
                "maximum_seconds": max(durations) if durations else None,
                "raw_seconds": durations,
            }
    return summary


def atomic_write_json(path, value):
    temporary = path.with_name(f".{path.name}.tmp")
    data = report_paths.dumps(value) + "\n"
    with temporary.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(data)
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(temporary, path)


def run_measurement(compiler, output, samples, build_timeout, oracle_timeout, notes, cases=CASES):
    host_config()
    if samples < 3:
        raise ValueError("at least three samples are required")
    if any(case not in CASES for case in cases):
        raise ValueError("unknown case")
    compiler = compiler.resolve()
    if not compiler.is_file():
        raise ValueError("Zeo compiler does not exist")
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    report = {
        "schema": "zeo.build-equivalence-report.v1",
        "status": "partial",
        "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "method": {
            "timing_boundary": "immediately before build process creation through process exit after executable publication",
            "excluded": ["toolchain setup", "Zeo compiler construction", "fixture generation", "cache clearing",
                         "warm-cache priming", "source edits", "executable oracle launch"],
            "cold": "fresh generated fixture and empty isolated language build cache; OS filesystem caches not flushed",
            "warm": "fresh generated fixture; independently primed persistent cache; edit outside timing; restarted compiler command",
            "rotation": [list(order) for order in ROTATIONS], "sequential": True,
            "samples_per_case": samples, "cases": list(cases),
            "build_timeout_seconds": build_timeout,
            "oracle_timeout_seconds": oracle_timeout,
        },
        "records": [],
    }
    atomic_write_json(output / "report.json", report)
    canonical_fixture = output / "canonical-fixture"
    canonical_manifest = generate(canonical_fixture)
    tool_details = exact_tools(compiler)
    tools = {name: Path(path) for name, path in tool_details["paths"].items()}
    report.update({
        "environment": host_environment(notes, tools["native"]), "tools": tool_details,
        "checkout": checkout_identity(),
        "harness": {"path": str(Path(__file__).relative_to(ROOT)).replace("\\", "/"),
                    "sha256": sha256_file(Path(__file__))},
        "fixture_manifest": canonical_manifest,
        "fixture_manifest_sha256": sha256_file(canonical_fixture / "manifest.json"),
    })
    atomic_write_json(output / "report.json", report)
    interrupted = False
    for case in cases:
        for sample in range(samples):
            order = ROTATIONS[sample % len(ROTATIONS)]
            for language in order:
                sample_root = output / "work" / case / str(sample) / language
                try:
                    record = measure_one(language, case, sample, order, tools, sample_root,
                                         build_timeout, oracle_timeout)
                except KeyboardInterrupt:
                    record = {"language": language, "case": case, "sample": sample,
                              "language_order": list(order), "order_index": order.index(language),
                              "interrupted": True, "failure": "interrupted outside child process"}
                report["records"].append(record)
                status = record.get("failure", "ok")
                print(f"{case} sample {sample} {language}: {status}", flush=True)
                atomic_write_json(output / "report.json", report)
                if record.get("interrupted"):
                    interrupted = True
                    break
            if interrupted:
                break
        if interrupted:
            break
    report["summary"] = summarize(report["records"])
    report["finished_utc"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    if interrupted:
        report["partial_reason"] = "operator interruption"
    else:
        report["status"] = "complete"
    atomic_write_json(output / "report.json", report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="operation", required=True)
    generate_parser = subparsers.add_parser("generate")
    generate_parser.add_argument("--output", type=Path, required=True)
    run_parser = subparsers.add_parser("run")
    run_parser.add_argument("--compiler", type=Path, required=True)
    run_parser.add_argument("--output", type=Path, required=True)
    run_parser.add_argument("--samples", type=int, default=3)
    run_parser.add_argument("--timeout", type=int, default=300)
    run_parser.add_argument("--oracle-timeout", type=int, default=30)
    run_parser.add_argument("--cases", nargs="+", choices=CASES, default=CASES)
    run_parser.add_argument("--notes", required=True)
    args = parser.parse_args()
    if args.operation == "generate":
        manifest = generate(args.output)
        print(json.dumps({"manifest": str(args.output / "manifest.json"),
                          "graph_sha256": manifest["graph_sha256"]}, indent=2))
        return 0
    if args.timeout < 1 or args.oracle_timeout < 1:
        parser.error("timeouts must be positive")
    report = run_measurement(args.compiler, args.output, args.samples, args.timeout,
                             args.oracle_timeout, args.notes, args.cases)
    if report["status"] != "complete":
        return 130
    return int(any("failure" in record for record in report["records"]))


if __name__ == "__main__":
    raise SystemExit(main())
