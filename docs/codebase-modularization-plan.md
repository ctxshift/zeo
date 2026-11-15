# Codebase modularization and file size plan

Status: completed (Phase 1 Sections 1–3 and Phase 2 Section 5 modularization and subsystem decoupling completed). This document records the module splits and directory organization keeping Rust source files and integration test suites maintainable, navigable, and under ~800 lines per file.

## 1. Oversized compiler modules in `src/`

Eight files in `src/` exceed 1,000 lines and combine multiple distinct compiler responsibilities:

| File | Current lines | Target structure |
| :--- | ---: | :--- |
| `src/wit_bindings.rs` | 3,597 | Convert to `src/wit_bindings/`:<br>• `mod.rs` (~300L: public entrypoints and shared binding types)<br>• `model.rs` (~500L: WIT world/interface validation and type mapping)<br>• `zeo_gen.rs` (~850L: synthesized Zeo module source generation)<br>• `c_import.rs` (~800L: canonical ABI C import adapters)<br>• `c_export.rs` (~650L: canonical ABI C export adapters and `cabi_realloc`)<br>• `async_bridge.rs` (~500L: waitable-set, `future`, and `stream` C helpers) |
| `src/check.rs` | 2,871 | Extract from `src/check.rs` into `src/check/`:<br>• `ir.rs` (~450L: `Program`, `Function`, `Statement`, `Expression`, `ExpressionKind`, `Type`)<br>• `declarations.rs` (~450L: top-level item signature and nominal type registration)<br>• `statements.rs` (~450L: block and statement checking)<br>• `expressions.rs` (~750L: core expression and operator checking)<br>• `calls.rs` (~650L: function, method, and intrinsic call dispatch)<br>• `mod.rs` (~350L: `Checker` state and pipeline orchestration) |
| `src/cpp_import.rs` | 2,349 | Convert to `src/cpp_import/`:<br>• `mod.rs` (~250L: public importer API and cache coordination)<br>• `inspect.rs` (~750L: `libclang` AST cursor traversal and C++ symbol extraction)<br>• `render_zeo.rs` (~600L: synthesized Zeo bindings and safe owner wrappers)<br>• `render_cxx.rs` (~450L: `extern "C"` C++ exception/layout shims)<br>• `build.rs` (~350L: C++ adapter compilation and cache persistence) |
| `src/syntax.rs` | 2,204 | Convert to `src/syntax/`:<br>• `ast.rs` (~550L: AST node definitions and `Span`)<br>• `lexer.rs` (~450L: tokenizer and string/byte literal decoding)<br>• `parser.rs` (~750L: declarations, types, and statements)<br>• `expr.rs` (~500L: precedence climbing and primary expressions) |
| `src/project.rs` | 1,737 | Convert to `src/project/`:<br>• `source.rs` (~300L: `SourceProvider`, filesystem and in-memory overlay providers)<br>• `loader.rs` (~700L: module discovery and `_test.zeo` sidecar pairing)<br>• `interop.rs` (~400L: C, C++, and WIT synthetic module wiring)<br>• `index.rs` (~350L: workspace symbol and module queries) |
| `src/c.rs` | 1,597 | Extract from `src/c.rs` into `src/c/`:<br>• `units.rs` (~400L: per-file/per-specialization C unit partitioning and feature scanning)<br>• `types.rs` (~350L: C struct, enum, and prototype emission)<br>• `stmt.rs` (~350L: statement and cleanup lowering)<br>• `expr.rs` (~500L: expression and intrinsic lowering) |
| `src/aggregate.rs` | 1,341 | Convert to `src/aggregate/`:<br>• `shapes.rs` (~500L: `Shape` definitions, built-in shapes, copy/resource queries)<br>• `resolve.rs` (~450L: nominal type resolution and generic specialization)<br>• `layout.rs` (~400L: recursive cycle detection and `repr(C)` layout calculation) |
| `src/cli.rs` | 1,000 | Convert to `src/cli/`:<br>• `args.rs` (~450L: CLI flag parsing and command help text)<br>• `driver.rs` (~550L: `build`, `emit-c`, `check`, and cache execution flow) |

## 2. Grouping top-level `src/` modules by subsystem

`src/` currently places 42 `.rs` files directly at the crate root, scattering related data structures across `src/<feature>.rs`, `src/check/<feature>.rs`, and `src/c/<feature>.rs`. After splitting the monolithic files above, group internal modules into clear domain folders while keeping `src/lib.rs` re-exports stable:

- **Frontend (`src/syntax/`, `src/constants.rs`, `src/reflection/`, `src/generics/`, `src/intrinsics.rs`)**: Lexing, parsing, compile-time reflection, and pre-monomorphization generic specialization.
- **Semantic model (`src/aggregate/`, `src/check/`, `src/permissions.rs`, `src/statics.rs`, `src/comptime.rs`, `src/memory/`, `src/tasks.rs`, `src/closures.rs`, `src/dynamic.rs`, `src/interior.rs`)**: Type shapes, flow/borrow/lifetime checking, and semantic domain models.
- **Codegen & runtime (`src/c/`, `src/runtime/`)**: C11 emission and runtime support sources.
- **Foreign & WASI boundaries (`src/c_import.rs`, `src/cpp_import/`, `src/wit.rs`, `src/wit_bindings/`, `src/wasm_backend.rs`, `src/wasm_toolchain.rs`)**: `libclang` C/C++ importers, WIT canonical ABI bindings, and WASI 0.3 component tooling.
- **Workspace & caching (`src/config.rs`, `src/packages.rs`, `src/project/`, `src/build_steps.rs`, `src/cache/`, `src/identity.rs`, `src/toolchain/`)**: Manifest/lock resolution, content-addressed caches, and host C/C++ toolchains.
- **Developer tools (`src/cli/`, `src/run_command.rs`, `src/test_runner.rs`, `src/init.rs`, `src/formatter.rs`, `src/analysis/`, `src/lsp/`)**: CLI commands, test runner, formatter, and language server.

## 3. Integration test suite (`tests/`) deduplication and decomposition

### Shared test harness (`tests/common/mod.rs`)

Eighteen integration test files in `tests/` duplicate identical temporary workspace setup code (`static NEXT: AtomicUsize`, `struct Workspace(PathBuf)` or `struct Trial(PathBuf)`, `Drop` directory cleanup, and `zeo_bin()` command builders). Extract a single shared helper module in `tests/common/mod.rs` and reuse it across all integration test binaries.

### Splitting 5,000-line test suites

- **`tests/wasi_component.rs` (5,199 lines)**: Split into focused suites by capability so test failures and compile times stay isolated:
  - `tests/wasi_cli.rs` (CLI command worlds 0.3.0 and 0.3.1, host grants, and templates)
  - `tests/wasi_http.rs` (HTTP service and outbound client worlds, `zeo serve`)
  - `tests/wasi_wit_async.rs` (custom WIT worlds, resources, `future`, and `stream` async bridges)
- **`tests/programs.rs` (5,178 lines)**: Split into:
  - `tests/programs.rs` (core language execution, numeric/float semantics, control flow, and cleanup)
  - `tests/build_cache.rs` (incremental compilation, object reuse, `--explain` reason chains, and profile invalidation)

## 4. Verification invariants for refactoring commits

Every modularization step must be a pure behavior-preserving refactor:

1. Preserve all cache digest formats and logical symbol identities (`src/identity.rs`, `src/cache.rs`).
2. Keep `src/lib.rs` public exports compatible with `zeo`, `zeo-lsp`, and integration tests.
3. Pass `mise run precommit` and the relevant `mise run test` targets at each commit boundary.

## 5. Phase 2 remaining >800-line splits and subsystem decoupling (completed)

Phase 1 (Sections 1–3) split the original 8 monolithic `src/*.rs` files, grouped `src/` into `frontend/`, `semantic/`, `codegen/`, `foreign/`, `workspace/`, and `tools/`, extracted `tests/common/`, and split `tests/wasi_component.rs` and `tests/programs.rs`. Phase 2 completed the remaining splits and subsystem decoupling:

1. **Split the remaining seven `src/` modules over 800 lines**:
   - `src/workspace/toolchain/closure/` (`mod.rs`, `exec.rs`, `include_scan.rs`, `tests.rs`, `trace_tests.rs`, reusing `crate::Scratch`)
   - `src/frontend/generics/interfaces/` (`mod.rs`, `contracts.rs`, `generic_impls.rs`)
   - `src/semantic/comptime/` (`mod.rs`, `eval.rs`, `numeric.rs` alongside `config.rs`)
   - `src/frontend/generics.rs` (extracted `generics/specialize.rs` and `generics/bounds.rs`)
   - `src/workspace/cache/native/` (`mod.rs`, `objects.rs`, `link.rs`, `publish.rs`, `tests.rs`)
   - `src/workspace/config/` (`mod.rs`, `validate.rs`, `tests.rs`)
   - `src/workspace/project/loader.rs` (moved `SourceProvider`/`Disk` to `project/source.rs` and extracted `project/snapshot.rs`)
2. **Split the remaining five test suites over 800 lines and removed duplicate test support**:
   - Split `tests/generics.rs`, `tests/interop.rs`, `tests/lsp.rs`, `tests/memory.rs`, and `tests/programs/borrows_resources.rs` (`borrows.rs` + `resources.rs`) using `#[path = "..."]` sub-modules.
   - Removed `tests/support/mod.rs` and migrated callers (`tests/metrics.rs`, `tests/lsp.rs`, and the 16 `tests/support` users) to `tests/common/mod.rs`.
3. **Decoupled downward subsystem dependencies on `tools/`**:
   - Moved `lexical_key` to `workspace/project/source.rs`, shared symbol/index types (`SymbolKind`, `Completion`, `Location`, `symbols::Index`, etc.) to crate-level `src/symbols.rs` (preserving `crate::analysis` re-exports), and `default_output` to `workspace/config/mod.rs` so `frontend/`, `semantic/`, `foreign/`, and `workspace/` no longer import downward from `tools/`.
