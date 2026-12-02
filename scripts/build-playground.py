"""Build the portable compiler assets for the Zeo documentation site."""

import os
from pathlib import Path
import shutil
import subprocess
import tomllib


ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target" / "playground"
TOOLS = ROOT / "target" / "playground-tools"
OUTPUT = ROOT / "site" / "playground-assets"
TRIPLE = "wasm32-unknown-unknown"
# Keep compiler jobs below 64 MiB of linear memory on all hosts.
COMPILER_MEMORY_BYTES = 64 * 1024 * 1024


def run(*args, **kwargs):
    return subprocess.run(args, check=True, cwd=ROOT, **kwargs)


def main():
    editor = ROOT / "editors" / "vscode"
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for package in ("vscode-textmate", "vscode-oniguruma"):
        dependency = editor / "node_modules" / package
        shutil.copyfile(dependency / "release" / "main.js", OUTPUT / f"{package}.js")
        shutil.copyfile(dependency / "LICENSE.md" if (dependency / "LICENSE.md").exists()
                        else dependency / "LICENSE.txt", OUTPUT / f"{package}-LICENSE.txt")
    shutil.copyfile(editor / "node_modules/vscode-oniguruma/release/onig.wasm", OUTPUT / "onig.wasm")
    shutil.copyfile(editor / "syntaxes/zeo.tmLanguage.json", OUTPUT / "zeo.tmLanguage.json")
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    version, = (pkg["version"] for pkg in lock["package"] if pkg["name"] == "wasm-bindgen")
    bindgen = TOOLS / "bin" / ("wasm-bindgen.exe" if os.name == "nt" else "wasm-bindgen")
    if (not bindgen.is_file() or
            run(bindgen, "--version", capture_output=True, text=True).stdout.strip()
            != f"wasm-bindgen {version}"):
        run("cargo", "install", "--locked", "--version", version, "--root", TOOLS,
            "wasm-bindgen-cli")
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    # Panic locations in dependencies can otherwise contain the build machine's paths.
    sysroot = run("rustc", "--print", "sysroot", capture_output=True, text=True).stdout.strip()
    flags = [
        f"--remap-path-prefix={ROOT}=/zeo",
        f"--remap-path-prefix={cargo_home}=/cargo",
        f"--remap-path-prefix={sysroot}=/rust",
    ]
    env = {**os.environ, "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)}
    run("cargo", "rustc", "--locked", "-p", "zeo-playground", "--profile", "playground",
        "--target", TRIPLE, "--target-dir", TARGET, "--",
        f"-Clink-arg=--max-memory={COMPILER_MEMORY_BYTES}", env=env)
    run(bindgen, "--target", "web", "--no-typescript", "--out-dir", OUTPUT,
        "--out-name", "compiler", TARGET / TRIPLE / "playground" / "zeo_playground.wasm")


if __name__ == "__main__":
    main()
