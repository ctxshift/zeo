# Rust reference compiler

Use `mise run test:rust` to run the locked Cargo suite against the checkout
Rust implementation. Use [black-box comparison](compiler-differential.md)
to exercise both implementations and select specific reference executables.

The checkout's Rust compiler depends on [the Rust build SDK](../research/zeo-build.md)
for native driver helpers and direct WebAssembly linking. This dependency also
applies to `build:release`, the Rust release archive, and benchmarks that build
the reference. The legacy example and extension jobs still exercise the Rust
builds by default. Native CI separately runs the SDK's independent frontend
probe, with its own Wasm object emitter and C++ linkage. Build the current
compiler from the [self-hosted source distribution](../../scripts/self-hosted-release/README.md)
and use its language server for the
[documentation build](../../scripts/README.md#build-the-documentation-site).
See the [cutover gates](self-hosting.md#release-gates-and-trust) for retirement criteria.

## Historical seed inputs

The historical Rust seed for reproducing the baseline is pinned to
`b5e698e39a356f5495461ce2b74c758d22140e81`, the verification foundation revision. It reports Zeo `0.3.5` in the [manifest](../../Cargo.toml).
Reconstruct the seed by checking out the full commit and running
`cargo build --release --locked --bins`. Keep a separate Rust executable and
target directory for differential runs. The tag and version string alone
cannot identify this checkout.

| Input | Revision or lock |
| --- | --- |
| Rust and Cargo | `1.91.1` from [rust-toolchain.toml](../../rust-toolchain.toml) and [.mise.toml](../../.mise.toml). The observed Rust commit on Windows x64 is `ed61e7d7e242494fb7057f2657300d9e77bb4fcb`. |
| Rust workspace | Root [Cargo.lock](../../Cargo.lock), Git blob `7c333fa3b42b2f2ec35a03626caa6dd79917714b` at the seed, pins registry dependencies and checksums. The local `zeo-build` and `zeo-playground` crates come from the same checkout. |
| C and C++ platform inputs | Capture actual C/C++ driver, linker, archiver, SDK, system headers/libraries, target and flags per host. The Windows native CI recipe pins LLVM `23.1.2` by architecture-specific archive digest for `libclang`. Linux and macOS CI select system tools whose versions must be recorded in each run. See [native CI](../../.github/workflows/native-ci.yml). |
| Guest targets | Managed WASI SDK `34.0`, Wasmtime `49.0.1`, wasm-tools `1.259.0`, wit-bindgen `0.62.0`. Use the per-host SHA-256 pins in [the tool manifest](../../src/foreign/wasm_toolchain.rs) and preserve the selection receipt. Capture any Zig or Binaryen executable version and digest for comparisons that use it. |
| Lean verification | Lean `4.24.0` from [lean-toolchain](../../verification/lean/lean-toolchain). [lake-manifest.json](../../verification/lean/lake-manifest.json) has an empty external package graph at the seed. |
| VS Code | Node `25.6.1`, [package-lock.json](../../editors/vscode/package-lock.json), Git blob `20f2c8354cec7a416269acaf28fef5111c8be011`. Use `npm ci` in `editors/vscode`. Stage the LZ4 editor fixture at `aa4647fad575d01a874aaaadcdbe8e6a40e072f5` with the file digests in [the CI preparation script](../../examples/lz4-inspector/prepare.ps1) before running the full LSP corpus. |
| Benchmark fixtures | Keep the [test runner package lock](../../benchmarks/fixtures/test-runner/package.lock) and [WASI TCP fixture lock](../../benchmarks/fixtures/wasi-tcp/Cargo.lock) at the recorded corpus commit when exercising those workloads. |

From a fresh seed checkout, use `git rev-parse HEAD` and
`git rev-parse HEAD:Cargo.lock HEAD:editors/vscode/package-lock.json` to verify
the source and lock identities. Use `rustc -vV` and `cargo -V` to record
the executable versions. Run Rust builds and tests with `--locked`; initial
registry hydration may be needed. Preserve the locked sources and Rust
toolchain inputs needed to reconstruct the reference independently of the C
snapshot. Use [the contributor check commands](contributing.md#compiler-development)
for native tests.

For the pinned package prerequisite probe see its [manifest](../../tests/fixtures/compiler-prerequisites/package.toml), [lock](../../tests/fixtures/compiler-prerequisites/package.lock), and [runner](../../scripts/verify/compiler-prerequisites.ts).
