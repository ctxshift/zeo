"""Compare installed CLI workflows without rewriting generated dependency pins."""

from pathlib import Path
import argparse
import re
import sys
import json
import os
import shutil
import subprocess

parser = argparse.ArgumentParser(description="Compare installed project commands with the pinned Rust seed.")
for name in ("seed", "driver", "lsp", "package-cache", "output"):
    parser.add_argument(f"--{name}", type=Path, required=True)
parser.add_argument("--source-root", type=Path, default=Path(__file__).resolve().parents[2])
args = parser.parse_args()
root = args.output.resolve()
root.mkdir(parents=True)
seed = args.seed.resolve(strict=True)
candidate = args.driver.resolve(strict=True)
packages = args.package_cache.resolve(strict=True)
records = []
stamper = Path(__file__).resolve().parents[1] / "tools/build_identity.py"
fingerprints = json.loads(subprocess.check_output(
    [sys.executable, str(stamper), "--check", "--source-root", str(args.source_root.resolve(strict=True))],
    text=True,
))

def run(exe, cwd, cli, code=0, env=None):
    result = subprocess.run([exe, *cli], cwd=cwd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180, env=env)
    records.append({"binary": str(exe), "cwd": str(cwd), "args": list(map(str, cli)), "exit": result.returncode, "stdout": result.stdout, "stderr": result.stderr})
    (root / "records.json").write_text(json.dumps(records, indent=2))
    assert result.returncode == code, records[-1]
    return result

def files(path):
    return {p.relative_to(path).as_posix(): p.read_bytes() for p in path.rglob("*") if p.is_file()}

commands = ("init", "check", "lint", "fmt", "test", "run", "env", "build", "emit-c", "lock", "fetch", "serve", "component")
commands += ("verify",)
for flags in (["--help"], ["-h"], ["help"], ["--version"], ["-V"], ["version"],
              *([command, flag] for command in commands for flag in ("-h", "--help"))):
    old = run(seed, root, flags)
    new = run(candidate, root, flags)
    expected = old.stdout
    if flags in (["--help"], ["-h"], ["help"]):
        expected = expected.replace("Install source archives and write package.lock", "Refresh package.lock from installed sources")
    if flags[0] == "init":
        expected = expected.replace("Run zeo fetch in the new project to install dependencies and write package.lock.",
                                    "Make the pinned packages available in .zeo-packages, then run zeo fetch to write package.lock offline.")
    if flags[0] == "build":
        expected = expected.replace("--linker auto|system|lld|mold, --lto off|thin|auto, --incremental-link,", "--linker auto|system,")
    if flags[0] == "fetch":
        assert new.stdout.startswith("zeo fetch [MANIFEST] [--package-cache DIR]") and "offline" in new.stdout
    else:
        assert new.stdout == expected, flags
    assert old.stderr == new.stderr, flags
for option in ([], ["frobnicate"], ["--help", "extra"], ["version", "extra"]):
    old = run(seed, root, option, 1)
    new = run(candidate, root, option, 1)
    assert (old.stdout, old.stderr) == (new.stdout, new.stderr), option

for index, template in enumerate(("", "wasi-command", "wasi-http-command")):
    fixture = root / f"template-{index}"
    fixture.mkdir()
    directories = []
    for label, exe in (("seed", seed), ("candidate", candidate)):
        parent = fixture / label
        parent.mkdir()
        folder = parent / "Fresh_Project 42"
        run(exe, parent, ["init", "Fresh_Project 42", *(["--template", template] if template else [])])
        start = files(folder)
        denied = run(exe, parent, ["init", "Fresh_Project 42"], 1)
        assert "not empty" in denied.stderr and start == files(folder)
        run(exe, folder, ["fmt", "--check"])
        directories.append(folder)
    canonical = fixture / "canon"
    shutil.copytree(directories[0], canonical)
    run(candidate, canonical, ["fmt"])
    expected = files(canonical)
    actual = files(directories[1])
    expected.pop("README.md")
    readme = actual.pop("README.md").decode()
    assert "zeo fetch" in readme and ".zeo-packages" in readme
    assert actual == expected, template

invalid = root / "invalid-init"
invalid.mkdir()
for cli in (["init", "--help", "--template", "wasi-command"], ["init", "--template", "wasi-command", "--help"], ["init", "--foo"]):
    run(candidate, invalid, cli, 1)
    assert not list(invalid.iterdir())

for exe, label in ((seed, "seed"), (candidate, "candidate")):
    parent = root / f"cwd-{label}" / "Default Project"
    parent.mkdir(parents=True)
    run(exe, parent, ["init"])
    assert 'name = "default-project"' in (parent / "package.toml").read_text()

if os.name == "nt":
    envs = [run(exe, root, ["env", "powershell"]).stdout for exe in (seed, candidate)]
    assert envs[0] == envs[1], envs
    for script in envs:
        ordinary_shell = {key: value for key,value in os.environ.items()
                          if key.upper() not in {"INCLUDE", "LIB", "LIBPATH", "VSCMD_ARG_TGT_ARCH", "VSCMD_ARG_HOST_ARCH"}}
        ordinary_shell["PATH"] = os.pathsep.join(path for path in ordinary_shell["PATH"].split(os.pathsep)
                                                 if "Microsoft Visual Studio" not in path)
        run(Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe",
            root, ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script + "\nif (!(Get-Command cl -ErrorAction SilentlyContinue) -or !$env:INCLUDE -or !$env:LIB) { exit 1 }"],
            env=ordinary_shell)

else:
    for executable in (seed, candidate):
        unsupported = run(executable, root, ["env", "powershell"], 1)
        assert "available on Windows" in unsupported.stderr

seed_project = root / "template-0/seed/Fresh_Project 42"
candidate_project = root / "template-0/candidate/Fresh_Project 42"
for exe, project in ((seed, seed_project), (candidate, candidate_project)):
    manifest = project / "package.toml"
    pin = re.search(r'std = \{ registry = "zeo", package = "zeo-std", version = "([^"]+)" \}',
                    manifest.read_text(encoding="utf-8"))
    assert pin, manifest
    if not (packages / "zeo" / "zeo-std" / pin[1] / "package.toml").is_file():
        raise SystemExit(f"Missing exact scaffold pin zeo-std {pin[1]} in the offline cache")
    run(exe, project, ["lock", "package.toml", "--package-cache", packages])
    lock = project / "package.lock"
    original = lock.read_bytes()
    run(exe, project, ["lock", "package.toml", "--package-cache", packages])
    assert lock.read_bytes() == original
    run(exe, project, ["lock", "package.toml", "--package-cache", "missing-cache"], 1)
    assert lock.read_bytes() == original
    shutil.copytree(packages, project / ".zeo-packages")
    run(exe, project, ["lock", "package.toml"])
    assert lock.read_bytes() == original
    run(exe, project, ["fetch"])
    assert lock.read_bytes() == original
    run(exe, project, ["check", "--target", "app", "--locked"])
    run(exe, project, ["check", "package.toml", "--target", "app", "--locked", "--package-cache", packages])
    output = run(exe, project, ["run", "package.toml", "--target", "app", "--locked", "--package-cache", packages])
    assert output.stdout == "Hello from Zeo!\n", output.stdout
    run(exe, project, ["test", "package.toml", "--locked", "--package-cache", packages])
    default_run = run(exe, project, ["run", "--locked"])
    assert default_run.stdout == "Hello from Zeo!\n"
assert (seed_project / "package.lock").read_bytes() == (candidate_project / "package.lock").read_bytes()
for exe, project in ((seed, candidate_project), (candidate, seed_project)):
    run(exe, project, ["check", "package.toml", "--target", "app", "--locked", "--package-cache", packages])
editable_locks = []
for exe, label in ((seed, "seed"), (candidate, "candidate")):
    workspace = root / f"path-{label}"
    project = workspace / "app"
    dependency = workspace / "library"
    for directory in (project, dependency):
        (directory / "src").mkdir(parents=True)
    alt = project / "project.toml"
    app_manifest = 'manifest-version = 1\n[package]\nname = "root-app"\nversion = "0.1.0"\nsource-root = "src"\n[dependencies]\nlinked = { path = "../library" }\n'
    library_manifest = 'manifest-version = 1\n[package]\nname = "nested-lib"\nversion = "0.1.0"\nsource-root = "src"\n'
    alt.write_text(app_manifest)
    library = dependency / "package.toml"
    library.write_text(library_manifest)
    run(exe, project, ["lock", "project.toml"])
    lock = project / "package.lock"
    before = lock.read_bytes()
    editable_locks.append(before)
    (project / "package.toml").write_text(app_manifest)
    library.write_text(library_manifest + '[dependencies]\nback = { path = "../app" }\n')
    cycle = run(exe, project, ["lock", "project.toml"], 1)
    assert "cycle" in cycle.stderr and lock.read_bytes() == before
assert editable_locks[0] == editable_locks[1]
if args.lsp:
    lsp = args.lsp.resolve()
    cli_report = run(candidate, root, ["--build-info"]).stdout.splitlines()
    lsp_report = run(lsp, root, ["--build-info"]).stdout.splitlines()
    assert cli_report[0] == "zeo 0.3.5" and lsp_report[0] == "zeo-lsp 0.3.5"
    assert cli_report[1:3] == lsp_report[1:3]
    assert cli_report[1] == "manifest parser: " + fingerprints["MANIFEST_PARSER"]
    assert cli_report[2] == "language surface: " + fingerprints["LANGUAGE_SURFACE"]
    assert Path(cli_report[3].removeprefix("executable: ")) == candidate
    assert Path(lsp_report[3].removeprefix("executable: ")) == lsp
    messages = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}},
        {"jsonrpc": "2.0", "method": "initialized", "params": {}},
        {"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": None},
        {"jsonrpc": "2.0", "method": "exit", "params": None},
    ]
    def framed(message):
        data = json.dumps(message).encode()
        return f"Content-Length: {len(data)}\r\n\r\n".encode() + data
    result = subprocess.run([lsp], input=b"".join(map(framed, messages)), cwd=root,
                            capture_output=True, timeout=15)
    assert result.returncode == 0, result.stderr
    responses = {}
    rest = result.stdout
    while rest:
        header, body = rest.split(b"\r\n\r\n", 1)
        size = int(header.split(b":", 1)[1])
        response = json.loads(body[:size])
        rest = body[size:]
        if "id" in response:
            responses[response["id"]] = response
    assert responses[1]["result"]["serverInfo"] == {"name": "zeo-lsp", "version": "0.3.5"}
    assert responses[2]["result"] is None
    (root / "lsp.json").write_text(json.dumps(responses, indent=2))
print(f"{len(records)} CLI/PowerShell executions passed")
