# Read-only assets policy prototype

This standalone host runs a core Wasm module with one optional or required
read-only directory named `assets`. It uses the pinned Wasmtime Python binding
and WASI Preview 1 directory confinement. The Zeo compiler has no dependency
on this runner.

From the repository root, use a Zeo compiler on PATH, the Wasm SDK selected
by `zeo setup wasm`, and `uv` with Python 3.11 or newer:

```sh
zeo build tools/zeo-policy/example/package.toml --backend direct-wasm -o build/assets-probe.wasm
uv run tools/zeo-policy/zeo_policy.py inspect build/assets-probe.wasm tools/zeo-policy/example/request.toml
uv run tools/zeo-policy/zeo_policy.py run build/assets-probe.wasm tools/zeo-policy/example/request.toml --invoke read_asset
uv run tools/zeo-policy/zeo_policy.py run build/assets-probe.wasm tools/zeo-policy/example/request.toml --invoke read_asset --assets ./assets
```

For the last command, create an `assets` directory containing a file named
`asset` with at least one byte. The Zeo export calls a C function that opens
the file and returns its first byte. The runner prints the result as an integer.
Without the grant the probe returns a negative WASI errno. Set
`assets = "required"` in the request manifest to make an absent grant a launch
error. By default the runner invokes `_start`. A custom entry may return one
i32, which is printed as data. Launch failures and traps exit unsuccessfully.

Inspection compiles the module and validates import names and signatures without
instantiating it. The allowed imports are `path_open`, `fd_read`, and `fd_close`
from `wasi_snapshot_preview1`. The approved assets tree is the first preopen
(fd 3, guest path `/assets`). The runner supplies no inherited environment,
stdio, or sockets. All linked guest code shares the grant.

The manifest is untrusted. Its required/optional flag controls whether the
program can launch without assets. Only the operator selects the host directory.
At instantiation the host links only the three approved WASI operations.
At execution Wasmtime checks the actual path and requested rights on each open
relative to a granted descriptor, and checks descriptor rights on reads.
These controls also apply to imports invoked by the module's start function.

Run the integration checks with the same artifact:

```sh
uv run --python 3.12 --with wasmtime==51.0.0 tools/zeo-policy/test_policy.py build/assets-probe.wasm
```

The prototype bounds guest linear memory, tables, and instruction fuel. Fuel
does not bound compilation cost, wall-clock time, or blocking host I/O. This
first pass exercises the directory policy; production deployment and runtime
overhead measurements remain open.
