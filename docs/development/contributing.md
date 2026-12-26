# Contributing to Zeo

Use the [project quickstart](../../README.md#quickstart) for an installed compiler. From the repository root, run `mise trust` and `mise install` to prepare the pinned development tools. Install the host C toolchain and SDK used by your check.

## Compiler development

Develop the [self-hosted compiler](self-hosting.md) with an installed
candidate. Keep the [Rust reference](rust-reference.md) and its Cargo checks
available for comparison.

Use `mise run test:catalog` to choose checks by compiler, coverage and
prerequisites. See [repository test suites and timing history](test-suites.md)
for the timing boundaries and timeout recommendations.

Run the full Rust and end-to-end suite with `mise run test`. To run a single test by name:

```sh
mise run test -- --test cli_help lists_current_commands_in_order -- --exact
```

From Windows, run the same test inside WSL2 with:

```powershell
mise run test:linux -- --test cli_help lists_current_commands_in_order -- --exact
```

The Windows launcher uses Ubuntu by default. Set `ZEO_WSL_DISTRO` to choose another installed distribution. Install the pinned Rust toolchain and a C compiler inside that distribution. The launcher keeps Cargo output on the Linux filesystem in a per-checkout directory under `~/.cache/zeo/wsl-targets` (or `$XDG_CACHE_HOME/zeo/wsl-targets`). Set `CARGO_TARGET_DIR` in the Linux environment to override it. On Linux, run the test task directly.

Use `mise run fmt` to format Rust and `mise run clippy` to lint it. For Rust C/C++ interop, install libclang and set `LIBCLANG_PATH` when needed. For native commands that need the configured C compiler environment, use `mise run toolchain -- COMMAND ...`. For repeated direct compiler invocations, see [current-shell setup](../guides/cli-and-packages.md#quick-compile-and-run).

## Native CI

The [native compiler workflow](../../.github/workflows/native-ci.yml) tests Windows and Linux on x64 and Arm64, and macOS on Arm64. It runs the compiler, C/C++ interop, native runtime and WASI suites, then installs and activates the host-specific VS Code extension. Linux Arm64 also runs the floating-point suite with Clang.

Dispatch the [release workflow](../../.github/workflows/release.yml) from a CI branch to build and verify release archives. Version-tagged runs publish the verified archives to GitHub Releases.

## Hosted release check

After the pinned packages are published and before releasing the hosted template,
run `mise run test:hosted-quickstart` on Windows and Linux (including WSL2). It
builds the release compiler, creates a fresh project and package cache, fetches
the published dependencies, and checks that the generated test passes and the
program prints `Hello from Zeo!`. The check needs the native compiler
prerequisites and network access to the published packages.

## Editor development and precommit

Install the VS Code client dependencies once before building the editor or running the combined precommit checks:

```sh
mise install node
mise exec -- npm --prefix editors/vscode ci
mise run editor:check
```

Before submitting a change, run `mise run precommit` for formatting, Clippy, and the editor build, then `mise run test` for behavior. See the [extension guide](../../editors/vscode/README.md) for editor setup.

## Where changes belong

- **Self-hosted compiler (`compiler/src/`):** Lexer, parser, resolver, checker,
  native lowering, CLI and stdio language server. The locked package and C
  support live under `compiler/`.
- **Rust reference (`src/`):** Lexer, parser, module loader, package/lockfile
  resolver, typechecker, reference/lifetime and resource-ownership analyzer,
  bounded compile-time evaluator, C11 code generator, and native/WASM build
  driver.
- **C Runtime (`src/codegen/runtime/`):** Minimal C11 support routines for checked math,
  floating-point helpers, UTF-8 text validation, arenas/allocators, closures,
  async tasks, and caller-owned CPU worker slots.
- **Rust language server and shared editor client (`src/bin/zeo-lsp.rs`, `editors/vscode/`):**
  Incremental diagnostics, hover, go-to-definition, formatting, and semantic
  tokens for VS Code ([VS Code extension](../../editors/vscode/README.md),
  [LSP architecture](../architecture/language-server.md)).

Compiler end-to-end tests live in [tests/suite](../../tests/suite/). For testing a program written in Zeo, see [organizing Zeo tests](../guides/testing.md). Read the [architecture decisions](../adrs/) for design rationale and [toolchain internals](../architecture/toolchain-internals.md) for compiler discovery and bootstrap details. For performance work, use the [benchmark suite index](../../benchmarks/README.md) and [measurement methodology](../../benchmarks/docs/methodology.md).
