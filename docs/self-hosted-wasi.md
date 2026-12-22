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

Run the dedicated CLI controls from the repository root with a compiled
self-hosted driver, an existing pinned toolchain, and a fresh output directory.

```sh
python compiler/tests/wasi_doctor.py \
  --driver /path/to/installed/bin/zeo-dev \
  --toolchain /path/to/wasm-toolchain \
  --output target/wasi-doctor
python compiler/tests/wasi_driver.py \
  --driver /path/to/installed/bin/zeo-dev \
  --toolchain /path/to/wasm-toolchain \
  --runtime-root /path/to/installed/share/zeo/source \
  --output target/wasi-driver --extra
```

On Windows, use `zeo-dev.exe` and run the controls through `mise run toolchain --`.
Each command retains subprocess results in the output directory. The driver
controls exercise Zeo's WASI CLI and validate the resulting components through
Wasmtime and wasm-tools. Pass `--bundle` with the source release archive and
`--http-adapter tests/fixtures/http_native_service.c` to check the release
inventory and build both HTTP worlds from the archives installed with Zeo.
