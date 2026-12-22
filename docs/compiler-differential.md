# Black-box compiler comparison

Run from the Zeo repository root with the pinned development tools. Supply
the candidate compiler and its language server. The reference defaults to
the Rust executables emitted by the same Cargo invocation that builds the
test harnesses. Use `--rust` and `--rust-lsp` to compare against a particular
Rust build.

```sh
mise run dev -- verify differential --candidate path/to/zeo-dev --candidate-lsp path/to/zeo-lsp --zig zig --wac path/to/wac
```

Use executable names ending in `.exe` on Windows. Run the corresponding
candidate compiler and language server together. The `cli_help` suite checks
that their build identities agree.

For a focused run, select a suite and optionally a libtest name substring.

```sh
mise run dev -- verify differential --candidate path/to/zeo-dev --suite check_graph --filter grouped_callees
```

The default runs `cli_help`, `check_graph`, `integration`, `interop`, `lsp`,
`wasi_wit_async`, and `verify_cli`. It excludes the LSP compiler-library
vocabulary checks and the integration test's host-tool subprocess helper.
Each pair runs the same Cargo-built harness with separate temporary
directories and the original assertions. The checkout's platform-specific
test configuration applies to both runs.

## Prerequisites

- Use an installed host C/C++ toolchain and libclang for native interop.
  The CLI configures MSVC on Windows. Set `LIBCLANG_PATH` to your LLVM
  installation's `bin` directory when needed.
- Install the pinned WASI tools with the Rust reference's `zeo setup wasm`.
  If you use a separate installation, set `ZEO_WASM_TOOLCHAIN_DIR` for both
  sides. The differential command requires the existing WASI and libclang
  assertions when their tests run.
- Supply Zig with `--zig` or `ZEO_TEST_ZIG` and the
  [patched WAC](toolchain-internals.md#component-map-composition-tool)
  with `--wac` or `ZEO_WAC`. Missing tools leave their coverage marked as
  skipped. The full run requires both tools.
- Fetch the [example vendor sources](language-server.md#running-the-diagnostics-server)
  for the LSP package corpus. From each example with a `vendor.json` file,
  run `node ../../scripts/dev.ts examples package fetch`.
- Add `--lean` to run the optional live proof tests with the pinned Lean
  installation on `PATH`. The default records these as optional skips.

## Evidence and exit status

Use `--out` to select a new evidence directory. By default the command
allocates a directory under `target/`. Its `report.json` records the test
checkout, executable paths and SHA-256 digests, selected and excluded tests,
paired outcomes, skip reasons, and counts by failure symptom. Per-process
logs retain build output, libtest listings, and assertion details. Symptom
labels describe observed output and can group several underlying defects.

The command exits nonzero for any candidate, reference, or shared failure,
an incomplete harness run, missing required coverage, or a selection that
exercises zero test pairs. A successful focused run has `passed: true`.
Only a successful, unfiltered run of all seven suites has `qualified: true`.
