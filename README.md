# Zeo bootstrap

Zeo is a systems programming language compiler implemented in Rust. It compiles
`.zeo` source programs and packages into C11 and builds native executables,
native libraries, freestanding C output, and WASI 0.3 WebAssembly components.

Key language and compiler properties include:

- **Explicit memory and ownership:** Checked `&T` / `&mut T` references,
  `Slice` / `SliceMut` / `Text` views, linear `resource struct` values with
  explicit `move`, scoped arenas, and typed regions (`std.mem`, `std.storage`,
  `std.arena`, `std.region`) without hidden GC or exceptions.
- **Explicit errors and control flow:** Checked `Result<T, E>` and `Option<T>`,
  `try` propagation, synchronous `defer` / `errdefer`, exhaustive `match`, and
  bounded integer safety with opt-in `wrapping_` / `saturating_` / `checked_`
  operations.
- **Generics and bounded compile-time execution:** Constrained generic
  functions, `struct` / `enum` / `impl` blocks with interface bounds, `comptime`
  parameters, lifetimes, and sandboxed `std.comptime.eval` with schema
  reflection (`reflect.*`).
- **Async and WASI 0.3:** `async fn`, `await`, `std.task.*` (`scoped`, `start`,
  `poll`, `run`, `suspend`), `std.cancel.*`, caller-owned worker slots in
  `std.cpu.*`, and component-model bindings (`wasi-command`, `wasi-http-command`).
- **Native and C/C++ interop:** Direct C header imports with ABI checks
  ([C interop](docs/c-interop.md)), cached C++ bindings
  ([C++ interop](docs/cpp-interop.md)), and incremental C11/native caching.

For an illustrated walkthrough of the implemented language, see the
[Language Tour](docs/language-tour.md),
[Generics, Interfaces, and Compile-Time Execution](docs/generics-and-comptime.md),
and [Memory, Byte Buffers, and Typed Regions](docs/memory-and-regions.md).

## Architecture

- **Compiler (`src/`):** Lexer, parser, module loader, package/lockfile
  resolver, typechecker, reference/lifetime and resource-ownership analyzer,
  bounded compile-time evaluator, C11 code generator, and native/WASM build
  driver.
- **C Runtime (`src/codegen/runtime/`):** Minimal C11 support routines for checked math,
  floating-point helpers, UTF-8 text validation, arenas/allocators, closures,
  async tasks, and caller-owned CPU worker slots.
- **Language Server & Editor (`src/bin/zeo-lsp.rs`, `editors/vscode/`):**
  Incremental diagnostics, hover, go-to-definition, formatting, and semantic
  tokens for VS Code ([VS Code extension](editors/vscode/README.md),
  [LSP architecture](docs/language-server.md)).

## Toolchain

The repository pins Rust and helper tools in `.mise.toml` and
`rust-toolchain.toml`:

| Component | Version / Baseline | Notes |
| --- | --- | --- |
| Rust toolchain | `1.91.1` (edition 2024) | Pinned via `rust-toolchain.toml` |
| Windows C toolchain | x64 MSVC (`19.44.35222` baseline) | Auto-discovered via `vswhere` |
| Linux / WSL C toolchain | GCC (`11.4.0` baseline) or Clang | Uses `CC` or system `cc` |
| WASI target tools | `wasi-sdk`, `wasm-tools`, `wac`, `wasmtime` | Installed/checked via `zeo setup wasm` / `zeo doctor wasm` |

### C compiler discovery and selection

On Windows, `zeo` and the repository `mise` tasks discover the installed x64
MSVC `cl.exe` and SDK paths automatically without requiring a pre-initialized
Developer Command Prompt. Discovered paths are cached under
`%LOCALAPPDATA%\Zeo\toolchains\msvc-x64.json` (override the directory with
`ZEO_TOOLCHAIN_CACHE_DIR`).

To export that environment into an interactive PowerShell session:

```powershell
zeo env powershell | Invoke-Expression
```

To override the C compiler explicitly, set `CC`:

```powershell
# PowerShell
$env:CC = "clang"
```

```bash
# POSIX / WSL
CC=clang zeo build app.zeo
```

Multi-unit MSVC builds batch compilation units with `/MP` (up to 8 workers) and
response files to stay under Windows command-line length limits. See
[Toolchain Internals](docs/toolchain-internals.md) for `wac`, `wasi-sdk`, and
runtime bootstrap details.

## Build and run

Install the pinned toolchain and editor dependencies once:

```powershell
mise install
npm --prefix editors/vscode ci
```

### Quickstart

Build and run a `.zeo` file directly via `mise` (uses `--profile debug` for
fast iteration checks):

```powershell
mise run example -- examples/vec_storage.zeo
```

Or build the release binaries (`zeo` and `zeo-lsp`) and invoke `zeo` directly:

```powershell
cargo build --locked --release --bin zeo --bin zeo-lsp
```

Check available commands, build metadata, and flags:

```text
zeo --help
zeo COMMAND --help
zeo --version
zeo --build-info
zeo-lsp --build-info
```

To initialize a new package project:

```text
zeo init hello
cd hello
zeo test
zeo run
```

### Core CLI overview

| Command | Purpose | Default profile |
| --- | --- | --- |
| `zeo init [DIRECTORY]` | Scaffold a default executable project or WASI component (`--template wasi-command\|wasi-http-command`) | — |
| `zeo check` | Typecheck, check ownership/lifetimes, and validate modules | — |
| `zeo lint` / `zeo fmt` | Run lint checks or format `.zeo` source files | — |
| `zeo test` | Compile and run unit and integration tests | `debug` |
| `zeo build` | Compile to native binary, library, or WASI component | `iteration` |
| `zeo run` / `zeo serve` | Build and execute a binary or WASI HTTP component | `iteration` |
| `zeo emit-c` | Emit standalone C11 source without linking | `debug` |
| `zeo lock` / `zeo fetch` | Resolve and cache locked source package dependencies | — |
| `zeo setup wasm` / `zeo doctor wasm` | Install or inspect WASI 0.3 component tooling | — |
| `zeo component inspect` | Inspect a built WASI component's imports, exports, and worlds | — |
| `zeo env powershell` | Print PowerShell environment commands for the MSVC x64 toolchain | — |

See [CLI, Profiles, and Packages](docs/cli-and-packages.md) for the full flag
reference, manifest (`package.toml`) schema, profiles (`debug`, `iteration`,
`shipping`, plus `runtime-checks = false` / `--runtime-checks on|off`),
platforms (`--platform host|wasm32-wasip3`), and lockfile (`package.lock`)
details. See [WASI Components](docs/wasi-components.md) for WASI 0.3 templates,
WIT bindings, and capability flags.

## Rust development checks

Run the repository checks through `mise` so Windows MSVC discovery and tool
versions match CI:

```powershell
mise run precommit   # cargo fmt --check, cargo clippy, and VS Code extension checks
mise run test        # full Rust unit, integration, and end-to-end compiler suite
mise run fmt         # format Rust sources
mise run fmt:check   # check Rust formatting only
mise run clippy      # clippy with -D warnings
```

Pass Cargo filter arguments after `--`:

```powershell
mise run test -- --test cli_help
```

To run arbitrary commands under the discovered MSVC x64 toolchain environment:

```powershell
mise run toolchain -- COMMAND ...
```

### Benchmarking

Compiler throughput and LSP latency are measured using the dedicated benchmark
harness (outside `cargo test` debug overhead). See the
[Benchmark Runner](benchmarks/README.md) and [LSP Benchmarks](benchmarks/lsp.md)
for methodology and required flags:

```powershell
mise run bench -- ...
```

## Documentation index

### Language and semantics

- [Language Tour](docs/language-tour.md) — walkthrough of implemented syntax, primitives, structs/enums, errors, ownership, references, and text
- [Generics, Interfaces, and Compile-Time Execution](docs/generics-and-comptime.md) — `std.comptime.eval`, reflection builders, constrained generics, methods, and associated items
- [Memory, Byte Buffers, and Typed Regions](docs/memory-and-regions.md) — `Buffer`, `FixedAllocator`, `VectorStorage`, `Region`, and typed owner slots
- [Source Grammar](docs/source-grammar.md) — lexical structure and parser grammar matching `src/frontend/syntax/`
- [Closures](docs/closures.md) — capture rules, closure types, and calling conventions
- [Text and UTF-8](docs/text.md) — `Text` slices, validation, copying, and C string helpers
- [Interior Mutability](docs/interior-mutability.md) — `Cell`-style patterns and synchronization boundaries
- [Static Storage](docs/static-storage.md) — module-level static state and application lifetimes
- [Thread Permissions](docs/thread-permissions.md) — `Send` / `Sync` rules and thread-transfer contracts
- [Formatting Style](docs/formatting-style.md) — `zeo fmt` conventions and canonical style

### Async, runtime, and interoperability

- [Async Execution](docs/async.md) — `async fn`, `await`, `std.task.*` (`scoped`, `start`, `poll`, `run`, `suspend`), and `std.cancel.*`
- [CPU Executor](docs/cpu-executor.md) — `std.cpu.*` caller-owned worker slots and parallel execution
- [Runtime Interfaces](docs/runtime-interfaces.md) — `View`, `ViewMut`, `OwnedView`, and `dyn` interface erasure
- [C Interoperability](docs/c-interop.md) — `c import ... from`, `extern C fn`, `export C fn`, `repr(C)` layout attributes, and ABI checking
- [C++ Interoperability](docs/cpp-interop.md) — `cpp import ... from` bindings, opaque handles, and C++ wrapper generation
- [WASI Components](docs/wasi-components.md) — WASI 0.3 component builds, capability flags, `wasi-command`, and `wasi-http-command`
- [WASI Async Open Issues](docs/wasi-async-open-issues.md) — current WASI 0.3 async status and tracked edge cases

### CLI, tooling, and testing

- [CLI, Profiles, and Packages](docs/cli-and-packages.md) — commands, build profiles, `package.toml` manifests, lockfiles, and host/target rules
- [Host Build Steps](docs/host-build-steps.md) — declarative pre-build and host artifact steps
- [Toolchain Internals](docs/toolchain-internals.md) — `wac` map patching, `wasi-sdk` command patching, and runtime bootstrap notes
- [Language Server](docs/language-server.md) — `zeo-lsp` protocol coverage, caching, and workspace handling
- [VS Code Extension](editors/vscode/README.md) — editor installation, configuration, and supported host targets
- [Testing Guide](docs/testing.md) and [Testing Model](docs/testing-model.md) — compiler test harness, C11 validation, and testing strategy
- [Documentation Alignment Plan](docs/documentation-alignment-plan.md) — completed documentation alignment checklist

### Architecture decisions, research, and archive

- [Architecture Decision Records (`docs/adr/`)](docs/adr/) — numbered ADRs (`0001`–`0036`) documenting core design choices
- [Research Notes (`docs/research/`)](docs/research/) — interoperability, backend, WASI 0.3, and Windows build studies
- [Design Archive (`docs/archive/`)](docs/archive/) — frozen v0.1 Q1–Q80 design package, v0.1 grammar draft, and completed `cpp-interop` / `wasi-components` implementation plans
