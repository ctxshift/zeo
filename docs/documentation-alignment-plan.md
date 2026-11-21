# Documentation alignment and reorganization plan

Status: completed. Phase 1 (Sections 1–3) and Phase 2 (Section 4) documentation alignment, post-modularization path updates, language-tour split, and archive status labeling are complete. This document records the resolved discrepancies between compiler behavior and repository documentation, along with the structural cleanup applied across `README.md` and `docs/`.

## 1. Bare intrinsic calls in `docs/` that fail with `E0302`

This section records the earlier namespace migration. For current standalone
and package import syntax, see [CLI and packages](cli-and-packages.md).

The compiler (`src/intrinsics.rs` and `src/check.rs:895-926`) requires `use std;` or `use core;` and qualified `std.<family>.*` / `core.<family>.*` calls for all 18 intrinsic namespaces. Unqualified calls such as `mem.alloc` or `closure.call` are rejected with `E0302`.

While `README.md` and `examples/*.zeo` use `std.*`, nine guides in `docs/` still contain bare intrinsic calls in code blocks, tables, or prose:

| File | Lines | Required updates |
| :--- | :--- | :--- |
| `docs/closures.md` | 6–13, 24, 28 | Add `use std;` to the opening example and change `closure.call` to `std.closure.call` in code and prose. |
| `docs/runtime-interfaces.md` | 86–92 | Prefix `region.reserve_owner`, `region.place`, `view.borrow`, and `view.release` with `std.`. |
| `docs/static-storage.md` | 9, 25 | Add `use std;` to the example and prefix `atomic.i32`, `atomic.load`, `atomic.store`, and `atomic.wrapping_fetch_add` with `std.`. |
| `docs/async.md` | 22–25, 32, 34, 56, 70, 78, 86–118 | Update prose references from bare `task.*`, `cancel.*`, and `ownership.assume_released` to `std.task.*`, `std.cancel.*`, and `std.ownership.assume_released` (matching the code blocks). |
| `docs/cpu-executor.md` | 4, 8, 14, 16, 17, 32 | Update prose references from bare `cpu.*` to `std.cpu.*`. |
| `docs/interior-mutability.md` | 11–12 | Update the operations table from `atomic.*` / `cell.*` to `std.atomic.*` / `std.cell.*`. |
| `docs/thread-permissions.md` | 8 | Update prose from `thread.require_send` / `thread.require_sync` to `std.thread.require_send` / `std.thread.require_sync`. |
| `docs/text.md` | 13–21, 23, 28, 31–35, 70, 74 | Update the operations table and prose from `text.*` / `mem.*` to `std.text.*` / `std.mem.*`. |
| `docs/worked-examples.md` | 104–106 | Update the executable bootstrap slice note from `region.*` / `arena.*` to `std.region.*` / `std.arena.*`. |

## 2. Factual mismatches and stale "future work" claims

### `README.md`

`README.md` (1,554 lines) grew by appending new feature slices at the end of the file without updating earlier sections that still describe those features as unimplemented:

- **Default build profile (`README.md:250, 386` vs. `src/cli.rs:214-216, 483`)**:
  - `README.md` states that `debug` is the default profile for single-file builds and in the profile table.
  - `src/cli.rs` defaults `zeo build`, `zeo run`, and `zeo serve` to `iteration` (including single-file builds), while only `zeo emit-c` defaults to `debug`.
- **Targets, lockfiles, and build steps (`README.md:394-396`)**:
  - Still claims *"Dependency declarations, lockfiles, non-executable targets, Build scripts and machine targets remain future work"*, contradicting implemented `[dependencies]`, `zeo.lock`, `static-library`, `shared-library`, `component` targets (`src/config.rs:146-163`), and `[build-steps]` (`docs/host-build-steps.md`).
- **WASI templates and `zeo-std` version (`README.md:408-413, 505-506, 530-531`)**:
  - Claims `zeo init --template wasi-command` pins `zeo-std` `0.2.2` and that the default `0.3.1` template remains open, whereas `src/init.rs` (lines 22, 119, 147) pins `zeo-std` `0.2.4`, defaults to `wasi:cli/command@0.3.1`, and provides `--template wasi-http-command`.
  - Claims WASI async `future`/`stream` values are still pending, whereas `future<u32>`, `future<result<u32, u32>>`, and `stream<u8>` are implemented (`src/wit_bindings.rs:73-75`).
- **Language status contradictions within `README.md`**:
  - Line 705: Claims *"Nominal user types are not implemented yet"* (implemented at lines 997–1225).
  - Line 749: Links to `docs/source-grammar.md` as the current spelling reference, even though `docs/source-grammar.md` is the pre-implementation Q78 draft with unimplemented syntax (`@repr("C")`, `extern "C" { ... }`, `*const T`, `[captures] |params|`).
  - Lines 811–813: Claims strict floating-point only validates hosted x86-64, whereas `src/runtime/float.c` (lines 5–13) also validates `wasm32-wasip3`.
  - Lines 852–853 and 902: Claim general `Result` construction and matching remain later work (documented as implemented at lines 1148–1225).
  - Line 869: Claims packed records and alignment APIs remain later work (`repr(C, packed)` and `repr(C, align(N))` are implemented).
  - Line 1225: Claims *"General borrowing is the next implementation slice"* immediately above `## References and lifetime contracts` (line 1281).
  - Line 1486: Claims *"General generic collections remain later work"* (`VectorStorage<T>` and generic `struct`/`enum` are implemented).

### Other documentation files

- `docs/async.md`: Line 31 documents generic async function specialization, while line 171 still states *"Generic async declarations... are not yet supported"*.
- `docs/cpp-interop.md`: Lines 193–195 describe only the older `Box_new`/`Box_release`/`Box_METHOD` bindings in "Remaining slices", omitting the direct `Box(...)`, `destroy(move box)`, and `box.method(...)` surface documented at lines 131–160.
- `docs/wac-map-tooling.md`: Line 16 references `../chalk/scripts/wac-map.patch` instead of `../zeo/scripts/wac-map.patch`.
- `editors/vscode/README.md`: Line 144 claims *"Strings and character literals are not part of the current lexer"*, whereas `"..."`, `b"..."`, and `b'x'` are implemented in `src/syntax.rs`.

## 3. Documentation layout and file size plan

### Decompose `README.md` (1,554 lines -> ~300 lines)

Keep the root `README.md` focused on quickstart, toolchain setup, core CLI commands, high-level architecture, and links to topical guides:

- Extract CLI reference, profiles, manifests, and package management (`README.md:236-502`) into `docs/cli-and-packages.md`.
- Extract WASI 0.3 component workflows and capability flags (`README.md:503-624`) into `docs/wasi-components.md`.
- Extract the language tour (`README.md:747-1554`) into `docs/language-tour.md` with stale transition notes removed.

### Separate current reference docs from historical design artifacts

Organize `docs/` so contributors and tools can immediately distinguish current implementation contracts from frozen pre-implementation design documents:

- Move the frozen Q1–Q80 pre-implementation design package (`language-design.md`, `design-overview.md`, `language-spec-draft.md`, `build-and-targets.md`, `worked-examples.md`, `conformance-cases.md`) and completed proposal docs (`wasi-components-plan.md`, `cpp-interop-plan.md`) under `docs/archive/` (or add explicit status banners at the top of each historical file).
- Update `docs/source-grammar.md` to match the grammar actually implemented in `src/syntax.rs` (moving the historical Q78 draft to `docs/archive/source-grammar-v0.1-draft.md`).
- Consolidate the three 25-line operational notes (`docs/wac-map-tooling.md`, `docs/wasi-sdk-command-patch.md`, `docs/runtime-bootstrap.md`) into `docs/toolchain-internals.md`.

### Untrack ephemeral benchmark scratch reports

- `benchmarks/reports/` currently tracks over 115 raw SHA-256 JSON run dumps alongside named baselines (`baseline-*.json`). Keep named baselines tracked and ignore transient hash-named scratch reports in `.gitignore`.

## 4. Phase 2 post-modularization alignment and tour split

Phase 1 (Sections 1–3) resolved the bare intrinsic calls, initial `README.md` contradictions, `README.md` decomposition, and archive moves. Follow-up Phase 2 tasks:

1. **Update stale post-modularization paths, restriction notes, and broken research links**:
   - Update remaining pre-modularization `src/*.rs` and `tests/*.rs` path references in `README.md`, `editors/vscode/README.md`, `docs/source-grammar.md`, `docs/language-server.md`, and `docs/research/windows-build-bottlenecks.md`.
   - Remove stale restriction notes in `docs/language-tour.md` (`std.comptime.eval` float/primitive support, module-local partial `resource struct` moves, borrow-bearing user aggregates, and non-variant `Result` returns with `errdefer`) and `docs/static-storage.md` (float arithmetic and `std.num.*` primitives in static initializers).
   - Fix broken relative links in `docs/research/windows-build-bottlenecks.md` (and `benchmarks/*.md` / `benchmarks/README.md` archival instructions) caused by untracked hash-named `benchmarks/reports/*.json` files and moved `src/` paths.
   - Add explicit completed/archived status banners to `docs/archive/cpp-interop-plan.md` and `docs/archive/wasi-components-plan.md`.
2. **Split `docs/language-tour.md` and refresh planning status headers**:
   - Split `docs/language-tour.md` (currently ~766 lines) into `docs/language-tour.md`, `docs/generics-and-comptime.md`, and `docs/memory-and-regions.md` (keeping topical guides under ~400 lines), and trim or split `docs/cli-and-packages.md` if over 400 lines.
   - Update planning document status headers and links once Phase 2 items are closed.
