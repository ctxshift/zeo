# Component map composition tool

The pinned WAC release rejects Component Model `map<K,V>` during composition.
Until upstream ships map support, build a patched WAC from upstream commit
`700ef6a32dddf6834ad4e6817010905fb3409be6` (2026-09-11) and
[the local patch](../scripts/wac-map.patch). The patch SHA-256 is
`11ff6f0c98c45eb2b1f4b9c2b85b55a5481e51d3ffd5c0e08dc239c9aec032af`.
It adds map parsing, type matching, remapping, and encoding; it changes no Zeo
compiler output.

From a normal Windows shell:

```powershell
git clone https://github.com/bytecodealliance/wac.git ../wac-map
git -C ../wac-map checkout 700ef6a32dddf6834ad4e6817010905fb3409be6
git -C ../wac-map apply ../chalk/scripts/wac-map.patch
cargo build --manifest-path ../wac-map/Cargo.toml --locked --release -p wac-cli
$env:ZEO_WAC = (Resolve-Path ../wac-map/target/release/wac.exe).Path
mise run test -- --test wasi_component zeo_and_c_components_interoperate_wit_scalar_maps
```

On WSL, use the same Git and Cargo commands with Unix paths and export
`ZEO_WAC=/path/to/wac-map/target/release/wac`. Use a stable Rust toolchain; a
newer nightly rejects a transitive dependency of this pinned WAC revision.
The test composes Zeo with independent C producer and consumer components,
then runs the composition under Wasmtime with its `component-model-map` feature
enabled. Other WASI 0.3.0 composition fixtures use the same WAC binary.
