# Zeo documentation

Start with the [language tour](language-tour.md) to read and write Zeo, or read the [core values](core-values.md) that guide language and compiler decisions. To work on the compiler or editor, follow the [contributor guide](contributing.md).

## Start here

- **Use a released compiler** — [Project commands](self-hosted-cli.md), [native cross-compilation](native-cross.md) and [testing Zeo programs](testing.md).
- **Work on the compiler** — [Contributor setup](contributing.md), [test suites and timing](test-suites.md), [compiler comparison](compiler-differential.md) and [bootstrap](self-hosting.md#how-zeo-builds-itself).
- **Understand the design** — [Core values](core-values.md) and [architecture decisions](adr/) explain constraints and trade-offs. [Research](research/) contains evaluations and proposals. [Release notes](releases/) cover shipped changes.

## Language and semantics

- [Language Tour](language-tour.md) — walkthrough of implemented syntax, primitives, structs/enums, errors, ownership, references, and text
- [Generics, Interfaces, and Compile-Time Execution](generics-and-comptime.md) — `std.comptime.eval`, reflection builders, constrained generics, methods, and associated items
- [Memory, Byte Buffers, and Typed Regions](memory-and-regions.md) — `Buffer`, `FixedAllocator`, `VectorStorage`, `Region`, and typed owner slots
- [Source Grammar](source-grammar.md) — lexical structure and parser grammar matching `src/frontend/syntax/`
- [Closures](closures.md) — capture rules, closure types, and calling conventions
- [Text and UTF-8](text.md) — `Text` slices, validation, copying, and C string helpers
- [Interior Mutability](interior-mutability.md) — `Cell`-style patterns and synchronization boundaries
- [Static Storage](static-storage.md) — module-level static state and application lifetimes
- [Thread Permissions](thread-permissions.md) — `Send` / `Sync` rules and thread-transfer contracts
- [Formatting Style](formatting-style.md) — `zeo fmt` conventions and canonical style

## Async, runtime, and interoperability

- [Async Execution](async.md) — `async fn`, `await`, `std.task.*` (`scoped`, `start`, `poll`, `run`, `suspend`), and `std.cancel.*`
- [CPU Executor](cpu-executor.md) — `std.cpu.*` caller-owned worker slots and parallel execution
- [Runtime Interfaces](runtime-interfaces.md) — `View`, `ViewMut`, `OwnedView`, and `dyn` interface erasure
- [C Interoperability](c-interop.md) — `c import ... from`, `extern C fn`, `export C fn`, `repr(C)` layout attributes, and ABI checking
- [C++ Interoperability](cpp-interop.md) — `cpp import ... from` bindings, opaque handles, and C++ wrapper generation
- [WASI Components](wasi-components.md) — WASI 0.3 component builds, capability flags, `wasi-command`, and `wasi-http-command`
- [WASI Async Open Issues](wasi-async-open-issues.md) — current WASI 0.3 async status and tracked edge cases

## CLI, tooling, and testing

- [CLI, Profiles, and Packages](cli-and-packages.md) — commands, build profiles, `package.toml` manifests, lockfiles, and host/target rules
- [Source Verification with Lean](source-verification.md) — export checked functions and laws, construct proofs, and verify them against current source inputs
- [Host Build Steps](host-build-steps.md) — declarative pre-build and host artifact steps
- [Proposed zeo-build SDK](zeo-build.md) — shared C and Wasm build tools for language frontends
- [Toolchain Internals](toolchain-internals.md) — `wac` map patching, `wasi-sdk` command patching, and runtime bootstrap notes
- [Language Server](language-server.md) — `zeo-lsp` protocol coverage, caching, and workspace handling
- [VS Code Extension](../editors/vscode/README.md) — editor installation, configuration, and supported host targets
- [Testing Guide](testing.md) and [Testing Model](testing-model.md) — Zeo test declarations, sidecar files, integration targets, and testing strategy

## Architecture decisions, research, and archive

For current behavior, use the guides above. The records here explain design choices and the history of the implementation.

- [How Zeo builds itself](self-hosting.md#how-zeo-builds-itself) — from the C snapshot to the release compiler
- [Self-hosting plan and parity matrix](self-hosting.md)

- [Core Values](core-values.md): ordered design principles that guide Zeo and inform ADRs
- [Architecture Decision Records](adr/) explain design choices and their trade-offs.
  See [incremental compilation](adr/0044-incremental-compilation.md) for reuse boundaries and performance evidence.
- [Research Notes (`docs/research/`)](research/) — interoperability, backend, WASI 0.3, and Windows build studies
- [Design Archive (`docs/archive/`)](archive/) — frozen v0.1 Q1–Q80 design package, v0.1 grammar draft, and completed `cpp-interop` / `wasi-components` implementation plans
