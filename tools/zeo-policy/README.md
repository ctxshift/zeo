# Read-only assets policy prototype

This standalone host runs a core Wasm module with an optional or required
read-only `assets` directory. It uses Node 25's built-in WebAssembly engine
and filesystem APIs. The Zeo compiler has no dependency on this runner.

From the repository root, use Node 25, a Zeo compiler on `PATH`, and the
Wasm SDK selected by `zeo setup wasm`.

```sh
zeo build tools/zeo-policy/example/package.toml --backend direct-wasm -o build/assets-probe.wasm
node tools/zeo-policy/zeo_policy.ts inspect build/assets-probe.wasm tools/zeo-policy/example/request.toml
node tools/zeo-policy/zeo_policy.ts run build/assets-probe.wasm tools/zeo-policy/example/request.toml --invoke read_asset
node tools/zeo-policy/zeo_policy.ts run build/assets-probe.wasm tools/zeo-policy/example/request.toml --invoke read_asset --assets ./assets
```

For the last command, create an `assets` directory containing a file named
`asset` with at least one byte. The Zeo export calls a C function that opens
the file and returns its first byte. The runner prints the result as an integer.
Without the grant the probe returns a negative WASI errno. Set
`assets = "required"` in the request manifest to make an absent grant a launch
error before the guest start function runs. By default the runner invokes
`_start`. The selected export takes no parameters and returns either nothing or
one `i32`. Launch failures and traps exit unsuccessfully.

Inspection compiles the module and validates import signatures and resource
limits. The runtime provides `path_open`, `fd_read`, and `fd_close` from
`wasi_snapshot_preview1`. A directory grant appears as fd 3. The guest can
open regular files relative to that directory and request `FD_READ`. The
runner rejects absolute paths, parent traversal, write rights, creation and
truncation flags, and links whose targets escape the canonical root. The
operator controls the grant and should keep its directory tree stable during
execution. All linked guest code shares the grant.

The runner permits one linear memory of at most 64 MiB and one table of at
most 10,000 elements. It applies these maximums at instantiation when the
module omits them. Instruction fuel requires a fuel-metering engine. Node's
built-in WebAssembly engine supplies no instruction fuel limit.

Run the integration checks against the same artifact. The guest path defaults
to `build/assets-probe.wasm`. When using `node --test`, set `ZEO_POLICY_GUEST`
to override the path. Direct invocation also accepts the guest path as an
argument.

```sh
node --test tools/zeo-policy/test_policy.ts
node tools/zeo-policy/test_policy.ts build/assets-probe.wasm
```
