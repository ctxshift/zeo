# /// script
# requires-python = ">=3.11"
# dependencies = ["wasmtime==51.0.0"]
# ///
"""Inspect or run a core Wasm module under the read-only assets policy."""

import argparse
import sys
import tomllib
from pathlib import Path

import wasmtime as wt


NAMESPACE = "wasi_snapshot_preview1"
# Parameter types of the supported WASI functions. Each returns one i32 errno.
SIGNATURES = {
    "path_open": "i32 i32 i32 i32 i32 i64 i64 i32 i32",
    "fd_read": "i32 i32 i32 i32",
    "fd_close": "i32",
}


def read_request(manifest_path):
    with manifest_path.open("rb") as source:
        manifest = tomllib.load(source)
    request = manifest.get("assets")
    if set(manifest) != {"assets"} or request not in ("required", "optional"):
        raise ValueError('manifest must specify assets = "required" or "optional"')
    return request


def compile_module(module_path):
    config = wt.Config()
    config.consume_fuel = True
    engine = wt.Engine(config)
    module = wt.Module.from_file(engine, module_path)
    return engine, module


def check_imports(module):
    for item in module.imports:
        signature = item.type
        if (item.module != NAMESPACE or item.name not in SIGNATURES
                or not isinstance(signature, wt.FuncType)
                or [str(t) for t in signature.params] != SIGNATURES[item.name].split()
                or [str(t) for t in signature.results] != ["i32"]):
            raise ValueError(f"unsupported import or signature: {item.module}.{item.name}")


def prepare(module_path, manifest_path):
    request = read_request(manifest_path)
    engine, module = compile_module(module_path)
    check_imports(module)
    return request, engine, module


def check_launch(request, module, assets, entry):
    if request == "required" and assets is None:
        raise ValueError("missing required read-only assets grant")
    exports = {item.name: item.type for item in module.exports}
    signature = exports.get(entry)
    if (not isinstance(signature, wt.FuncType) or signature.params
            or [str(t) for t in signature.results] not in ([], ["i32"])):
        raise ValueError(f"entry must have type () -> () or () -> i32: {entry}")


def configure_store(engine, assets):
    wasi = wt.WasiConfig()
    if assets is not None:
        wasi.preopen_dir(str(assets.resolve(strict=True)), "/assets", fs_mutable=False)
    store = wt.Store(engine)
    store.set_limits(memory_size=64 << 20, table_elements=10000, memories=1, tables=1)
    store.set_fuel(10_000_000)
    store.set_wasi(wasi)
    return store


def instantiate(engine, module, assets):
    store = configure_store(engine, assets)
    provider = wt.Linker(engine)
    provider.define_wasi()
    linker = wt.Linker(engine)
    for name in SIGNATURES:
        linker.define(store, NAMESPACE, name, provider.get(store, NAMESPACE, name))
    instance = linker.instantiate(store, module)
    return store, instance


def run(request, engine, module, assets, entry):
    check_launch(request, module, assets, entry)
    store, instance = instantiate(engine, module, assets)
    return instance.exports(store)[entry](store)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("inspect", "run"):
        command = commands.add_parser(name)
        command.add_argument("module", type=Path)
        command.add_argument("manifest", type=Path)
        if name == "run":
            command.add_argument("--assets", type=Path)
            command.add_argument("--invoke", default="_start")
    args = parser.parse_args()
    request, engine, module = prepare(args.module, args.manifest)
    if args.command == "inspect":
        print(f"assets: {request} (read-only)")
        for item in module.imports:
            print(f"import: {item.module}.{item.name}")
    else:
        result = run(request, engine, module, args.assets, args.invoke)
        if result is not None:
            print(result)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, wt.WasmtimeError, wt.Trap) as error:
        sys.exit(str(error))
