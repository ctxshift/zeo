# WASI with the self-hosted Zeo compiler

The self-hosted release includes the official WASI 0.3.0 and 0.3.1 WIT archives.
The managed SDK, component linker, Wasmtime, wasm-tools, and wit-bindgen remain
in the separate toolchain installation. The compiled driver checks the receipt
before using those executables. See [WASI components](wasi-components.md) for
toolchain setup, target declarations, and capability grants.

The command backend emits C for `wasm32-wasip3`, links with the pinned SDK,
and validates the resulting component before publishing it. For 0.3.1 commands
it patches a build-local copy of the pinned startup object. The native WIT
adapter path invokes wit-bindgen on the selected WIT sources and links its C
adapter and component metadata.

Run the [WASI CLI](../tests/suite/wasi_cli.rs),
[WASI HTTP](../tests/suite/wasi_http.rs), and
[async WIT](../tests/wasi_wit_async.rs) integration tests from the
repository root with the pinned toolchain installed.

```sh
mise run test -- --test integration wasi_
mise run test -- --test wasi_wit_async
```

Use the [compiler differential](../scripts/verify/differential.ts) with
`--suite integration --filter wasi_` or `--suite wasi_wit_async` to replay
those tests against an installed self-hosted driver and the Rust reference.
Run `zeo doctor wasm` with the installed compiler to verify the toolchain
receipt and print the selected tools.
