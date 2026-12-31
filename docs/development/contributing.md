# Contributing to Zeo

Use the [project quickstart](../../README.md#quickstart) for an installed compiler. From the repository root, run `mise trust` and `mise install` to prepare the pinned development tools. Install the host C toolchain and SDK used by your check.

## Compiler development

Develop the [self-hosted compiler](self-hosting.md) with an installed or locally
built candidate. Run `mise run test -- --compiler PATH` with that executable
for ordinary compiler changes. Keep the [Rust reference](rust-reference.md)
and its Cargo checks available for comparison and qualification.

Use `mise run test:catalog` to choose checks by compiler, coverage and
prerequisites. See [repository test suites and timing history](test-suites.md)
for the timing boundaries and timeout recommendations.

Run the full Rust and end-to-end suite with `mise run test:rust`. To select a
single Rust-reference test by name, pass the Cargo and libtest selectors.

```sh
mise run test:rust -- --test cli_help lists_current_commands_in_order -- --exact
```

From Windows, run the same test inside WSL2 with:

```powershell
mise run test:linux -- --test cli_help lists_current_commands_in_order -- --exact
```

The Windows launcher uses Ubuntu by default. Set `ZEO_WSL_DISTRO` to choose another installed distribution. Install the pinned Rust toolchain and a C compiler inside that distribution. The launcher keeps Cargo output on the Linux filesystem in a per-checkout directory under `~/.cache/zeo/wsl-targets` (or `$XDG_CACHE_HOME/zeo/wsl-targets`). Set `CARGO_TARGET_DIR` in the Linux environment to override it. For a self-hosted check in WSL2, run the root `test` task inside WSL2 with a Linux candidate.

Use `mise run fmt` to format Rust and `mise run clippy` to lint it. For Rust C/C++ interop, install libclang and set `LIBCLANG_PATH` when needed. For native commands that need the configured C compiler environment, use `mise run toolchain -- COMMAND ...`. For repeated direct compiler invocations, see [current-shell setup](../guides/cli-and-packages.md#quick-compile-and-run).

### Pinned LLVM for C/C++ interop on Ubuntu

On Ubuntu 22.04 x86_64, run these commands from the repository root inside Linux
or WSL2. Have `dpkg-deb`, `build-essential`, and current Jammy runtime libraries
available, including `libstdc++6` (12 or newer), `libedit2`, `libffi8`, `libxml2`,
`libz3-4`, `libzstd1`, and `zlib1g`.

```sh
mise run deps:llvm-interop
mise run toolchain:llvm-interop -- mise run test:editor-protocol -- --compiler PATH --lsp PATH
```

Setup downloads and verifies the pinned Jammy packages for Clang and libclang
22.1.8, then extracts them under `$XDG_CACHE_HOME/zeo-tools` (default
`~/.cache/zeo-tools`) without root access. Use `toolchain:llvm-interop` to run
any command with the matching compiler, libraries, and Clang builtin headers.
The environment applies to that command and its children. Both tasks are opt-in.

## Native CI

The [native compiler workflow](../../.github/workflows/native-ci.yml) tests Windows and Linux on x64 and Arm64, and macOS on Arm64. It runs Cargo suites for the Rust reference compiler, C/C++ interop, native runtime and WASI, then installs and activates the host-specific VS Code extension. Linux Arm64 also runs the floating-point suite with Clang.

Dispatch the [release workflow](../../.github/workflows/release.yml) from a CI branch to build and verify Rust release archives. Version-tagged runs publish the verified archives to GitHub Releases. See the [self-hosted release gates](self-hosting.md#release-gates-and-trust) for candidate distributions.

## Hosted release check

After the pinned packages are published and before releasing the hosted template,
run `mise run test:hosted-quickstart` on Windows and Linux (including WSL2). It
builds the release compiler, creates a fresh project and package cache, fetches
the published dependencies, and checks that the generated test passes and the
program prints `Hello from Zeo!`. The check needs the native compiler
prerequisites and network access to the published packages.

## Editor development and precommit

Install the VS Code client dependencies once before building or checking the editor.

```sh
mise install node
mise exec -- npm --prefix editors/vscode ci
mise run precommit -- editor
```

Choose the [precommit scopes](test-suites.md#precommit) that apply to the change.
See the [extension guide](../../editors/vscode/README.md) for editor setup.

## Where changes belong

- **Self-hosted compiler (`compiler/src/`):** Lexer, parser, resolver, checker,
  native lowering, CLI and stdio language server. The locked package and C
  support live under `compiler/`.
- **Rust reference (`src/`):** Lexer, parser, module loader, package/lockfile
  resolver, typechecker, reference/lifetime and resource-ownership analyzer,
  bounded compile-time evaluator, C11 code generator, and native/WASM build
  driver.
- **Shared runtime ([`runtime/`](../../runtime/)):** C11 support used by both
  compilers, including checked arithmetic, text and memory operations, and
  the Zeo sources for bundled helpers.
- **Rust language server and shared editor client (`src/bin/zeo-lsp.rs`, `editors/vscode/`):**
  Incremental diagnostics, hover, go-to-definition, formatting, and semantic
  tokens for VS Code ([VS Code extension](../../editors/vscode/README.md),
  [LSP architecture](../architecture/language-server.md)).

Compiler end-to-end tests live in [tests/suite](../../tests/suite/). For testing a program written in Zeo, see [organizing Zeo tests](../guides/testing.md). Read the [architecture decisions](../adrs/) for design rationale and [toolchain internals](../architecture/toolchain-internals.md) for compiler discovery and bootstrap details. For performance work, use the [benchmark suite index](../../benchmarks/README.md) and [measurement methodology](../../benchmarks/docs/methodology.md).
