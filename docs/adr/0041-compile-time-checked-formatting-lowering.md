---
status: proposed
---

# Compile-time checked formatting lowering and `fmt` namespace coexistence

Unblock pure-Zeo formatting libraries (`core.fmt`, `std.fmt`) immediately by allowlisting legacy `intrinsic.fmt.*` paths, identify the interface/view extensions needed for streaming formatters, and specify a sink-first, compile-time checked formatting lowering targeting `core.fmt.Writer` and `Display`.

## Context

Zeo [core values](../core-values.md) prioritize soundness (#1), explicitness over hidden allocation/panics (#2), fast incremental compilation (#3), freestanding execution without OS or heap (#4), local readable semantics (#5), and clear diagnostics (#7). Several existing architecture decisions shape how structured formatting must fit the compiler:

- [ADR-0007](0007-check-generics-against-constraints.md): generics are checked against explicit interface bounds at definition time rather than duck-typed after monomorphization.
- [ADR-0009](0009-freestanding-core.md): Core primitives must compile on freestanding targets (including `direct-wasm`) without libc or a heap.
- [ADR-0011](0011-errors-as-values.md): I/O and capacity failures remain explicit `Result` values rather than hidden panics.
- [ADR-0017](0017-package-owned-interface-implementations.md): coherence relies on package ownership of either the interface or implementing type.
- [ADR-0027](0027-target-aware-controlled-comptime.md): compile-time evaluation is bounded, typed, and restricted from general runtime reflection/string synthesis.
- [ADR-0032](0032-explicit-runtime-interface-views.md): dynamic dispatch uses explicit `View`/`ViewMut`/`OwnedView` values.

Meanwhile, `zeo-stdlib` ADR-0021 proposes pure-Zeo `core.fmt`, `std.fmt`, and buffered `std.console.Writer` APIs ("Stage 1"). Inspecting the Zeo 0.3.2 compiler reveals four concrete compiler interactions with that design:

1. **`intrinsic.fmt` wildcard capture:** In [src/frontend/intrinsics.rs](../../src/frontend/intrinsics.rs), `"fmt"` is listed in `NAMESPACES`, and `is_builtin_path` matches `"text"` against `TEXT_OPERATIONS` and `"ffi"` against `FFI_OPERATIONS`, but forwards **every** `"fmt.*"` path unconditionally. As a result, `use core; core.fmt.*` and `use std; std.fmt.*` resolve to compiler intrinsics instead of library modules, whereas [src/semantic/check/fmt.rs](../../src/semantic/check/fmt.rs) only implements 8 operations (`format_i64`, `format_u64`, `format_usize`, `format_hex_u64`, `format_f64`, `format_bool`, `write_text`, `parse_i64_slice`). Moreover, `ExpressionKind::Fmt` is lowered only in the C backend ([src/codegen/c/fmt.rs](../../src/codegen/c/fmt.rs), [src/codegen/runtime/fmt.c](../../src/codegen/runtime/fmt.c)), not as a freestanding operation in `direct_wasm` ([src/codegen/direct_wasm/lower/visit.rs](../../src/codegen/direct_wasm/lower/visit.rs)).
2. **Inherent generic method restriction:** [src/frontend/generics/interfaces/mod.rs](../../src/frontend/generics/interfaces/mod.rs) rejects generic methods inside `impl` blocks (and generic interface methods), requiring Stage 1 `write_display<T: Display>` helpers to be free functions rather than writer methods.
3. **Borrowed runtime view restrictions:** [src/semantic/dynamic.rs](../../src/semantic/dynamic.rs) filters out `View`/`ViewMut` methods whose parameters borrow (`Text`) or whose result contains a `Result`, and [src/semantic/aggregate/shapes.rs](../../src/semantic/aggregate/shapes.rs) forbids storing `View`/`ViewMut` inside structs. Consequently, `core.fmt.Formatter<'a>` starts on a fixed `BufWriter<'a>` (Stage 1a) until borrowed streaming sinks are expressible (Stage 1b).
4. **Ergonomics gap for multi-argument formatting:** Without compile-time checked format-string lowering (Stage 2), callers still write sequential `try out.write_text(...)` / `try out.write_i32(...)` calls.

## Decision

Deliver compiler support in three decoupled phases so Stage 1 stdlib work ships immediately without waiting on macro or syntax features:

### Phase A — Allowlist `FMT_OPERATIONS` for `core.fmt` / `std.fmt` coexistence (immediate)

1. In [src/frontend/intrinsics.rs](../../src/frontend/intrinsics.rs), add `FMT_OPERATIONS` containing only the 8 existing primitives (`format_i64`, `format_u64`, `format_usize`, `format_hex_u64`, `format_f64`, `format_bool`, `write_text`, `parse_i64_slice`) matching [src/semantic/check/fmt.rs](../../src/semantic/check/fmt.rs).
2. Update `is_builtin_path` so `"fmt" => FMT_OPERATIONS.contains(&operation)`, matching the existing pattern for `"text"` and `"ffi"`.
3. Add positive/negative resolution tests verifying:
   - Legacy `std.fmt.format_i64(...)`, `std.fmt.write_text(...)`, and `intrinsic.fmt.*` continue compiling identically.
   - `core.fmt.BufWriter`, `core.fmt.Writer`, `core.fmt.write_i32`, etc. resolve to library modules in `zeo-core` and `zeo-std`.
   - An exact legacy name can still select the intrinsic under root-qualified lookup. Use a distinct module alias such as `use core.fmt as core_fmt;` to call the library function and keep explicit `intrinsic.fmt` calls available in the same file. Resolving overlaps at the package root requires coordinated changes to module discovery, call resolution, and cached source-graph validation.
4. **Deprecation path:** Once `zeo-core` / `zeo-std` formatting stabilizes and workspace examples migrate away from `intrinsic.fmt.*`, emit an opt-in deprecation warning on `std.fmt.<legacy_intrinsic>` paths that duplicate pure-Zeo replacements while retaining `intrinsic.fmt.*` for backwards compatibility during 0.x.

### Phase B — Streaming `Formatter` and method ergonomics (Stage 1b prerequisites)

Enable two targeted compiler improvements already anticipated in the generics/views roadmap:

1. **Generic inherent methods in `impl` blocks:** allow type parameters on inherent `impl` methods while keeping interface methods non-generic (preserving `View`/`ViewMut` vtable simplicity). This lets `BufWriter`, `StringBuilder`, and `std.console.Writer` expose `out.write::<T>(&value)` instead of `core.fmt.write_display::<W, T>(&mut out, ...)`.
2. **Checked sink-drain views for `Formatter<'a>`:** permit a constrained `ViewMut` (or explicit scoped sink adapter) whose method accepts `Text` (shared input borrow with no return capture) and returns `Result<void, E>`, and permit storing that view inside a lifetime-parameterized wrapper `Formatter<'a>`. `Formatter<'a>` then upgrades internally to a caller-buffer-backed streaming drain across `BufWriter`, `StringBuilder`, `std.console.Writer`, and `std.file.Writer` without changing any `impl Display` signature.

### Phase C — Compile-time checked formatting lowering (Stage 2)

Add a narrow, **sink-first** compiler-checked formatting expression rather than a general syntactic macro system or Zig-style `anytype` duck typing:

1. **Design principles:**
   - **No hidden allocation, no hidden panics:** Formatting targets an explicit `&mut W` (where `W: core.fmt.Writer` or `&mut core.fmt.Formatter`) and evaluates to `Result<void, core.fmt.FormatError>`.
   - **Checked at compile time, zero runtime format parsing:** The format pattern must be a compile-time string literal. Parsing, placeholder indexing, specifier validation, and interface bound checks happen during semantic checking, emitting byte-accurate spans inside the literal.
   - **Incremental compilation safety (`Core Value #3`):** Desugaring occurs purely inside the caller function's typechecking/lowering pass (`semantic/check`), introducing no whole-program macro registry or cross-module invalidation beyond the referenced `Writer`/`Display` signatures.
   - **Dual-backend parity (`ADR-0009`, `ADR-0012`):** Because Stage 2 desugars into ordinary typed calls on `core.fmt` interfaces/primitives rather than C-only `ExpressionKind::Fmt`, formatted code compiles identically on C11 and `direct-wasm` freestanding targets.

2. **Format-string specification and static checks:**
   - Literal text runs and escaped braces (`{{`, `}}`).
   - Placeholders `{}` (auto-incrementing index), `{N}` (explicit zero-based positional index), and optional format specifiers after `:` (`:x` lowercase hex, `:X` uppercase hex, `:b` binary, `:o` octal, `:.P` float precision, width/alignment/zero-pad `:[fill][<|>|0]W`).
   - Compile-time rejection with diagnostic spans on:
     - Unmatched `{` or `}`, out-of-range `{N}`, or non-literal format argument.
     - Unused positional arguments or missing arguments.
     - Specifier incompatible with expression type (for example `:.2` on `Text`, `:x` on `bool`).
     - Argument type missing the required formatting contract (`Display`, or future `LowerHex`/`UpperHex`/`Binary`/`Octal` interfaces in `zeo-core`).

3. **Argument evaluation order, ownership, and lowering:**
   - **Borrow soundness:** All value arguments are evaluated left-to-right **before** taking `&mut` access to the destination writer for formatting calls. Consequently, mutating the writer inside an argument expression (`fmt!(&mut w, "{}", helper(&mut w))`) triggers normal exclusive-borrow diagnostics rather than silent aliasing or evaluation-order surprises.
   - **IR lowering:** During checking, a formatting call lowers into an ordered block executing sequential checked steps:
     - Literal segments → `try W.write_text(writer, "segment")` (coalescing adjacent literal segments cleanly).
     - Typed primitive segments without alignment/padding modifiers (`Text`, `i8`..`i64`, `u8`..`u64`, `usize`, `bool`, `f64:.N`) → direct `BufWriter` / `core.fmt` primitive calls without intermediate `Formatter` boxing when static specialization applies.
     - General `Display` segments (or modified width/align segments) → `try T.fmt(&arg, &mut formatter)`.
   - Moves and borrows follow standard Zeo argument rules: `arg` is borrowed (`&arg`) rather than moved, preserving resources and non-copy values after formatting.

## Alternatives Considered

- **General hygienic / procedural macro system (`macro_rules!` / token proc macros):** Rejected for this goal. A general macro system creates large parser, hygiene, IDE (`zeo-lsp`), and incremental caching complexity disproportionate to checked string formatting.
- **Zig-style `comptime fmt: Text` + `args: anytype` tuple:** Rejected. Requires unconstrained generic parameters, heterogeneous anonymous tuples, and general `comptime` string/type-reflection execution, all of which conflict with [ADR-0007](0007-check-generics-against-constraints.md), [ADR-0027](0027-target-aware-controlled-comptime.md), and `Core Value #5`.
- **Expanding C-only `intrinsic.fmt.*` into a compiler `printf` intrinsic:** Rejected. Couples formatting to C11 codegen (`src/codegen/runtime/fmt.c`), cannot support user-defined types cleanly, and leaves `direct-wasm` behind.
- **Panicking `println!(...)` built into the compiler:** Rejected. Violates `Core Value #2` (no hidden panics/syscalls) and `Core Value #4` (freestanding core). Hosted convenience wrappers over buffered `std.console.Writer` belong in `zeo-std` and still return `Result`.

## Consequences

- **Phase A** is small, localized to [src/frontend/intrinsics.rs](../../src/frontend/intrinsics.rs) plus tests, and immediately unlocks all of `zeo-stdlib` Stage 1 (`core.fmt`, `std.fmt`, `std.console.Writer`) without breaking any existing example or test.
- **Phase B** cleanly lifts two pre-existing generics/view limitations that also benefit non-formatting libraries (`Iterator`/`Sink`-style adapters).
- **Phase C** gives Zeo Rust-grade compile-time format safety with Zig-grade explicit destination/allocation transparency and zero runtime format-string overhead.

## Open Questions

The following compiler design choices remain open for ratification prior to Phase C implementation:

1. **Concrete Stage 2 call syntax:**
   - Option A: builtin marker `fmt!(&mut out, "area({}, {}) = {}\n", width, height, result)` (makes compiler-checked format lowering visually explicit, matching Rust's visual boundary without committing to general macros).
   - Option B: builtin function-like syntax `core.fmt.write(&mut out, "area({}, {}) = {}\n", width, height, result)` with checked variadic lowering on that specific builtin.
   - Option C: restricted variable capture `{width}` alongside `{}` (`fmt!(&mut out, "area({width}, {height}) = {result}\n")`) while disallowing arbitrary expressions inside `{...}` to preserve formatting/IDE simplicity.
2. **Compiler contract recognition for `core.fmt`:** Whether `core.fmt.Writer` and `core.fmt.Display` are recognized via well-known package contracts (similar to built-in `Eq`/`Ord`) or require normal module imports at Stage 2 call sites.
3. **Console line convenience helper:** Whether `std.console` should also offer a one-line buffered `writef!` / `writeln!` helper over a fixed stack scratch buffer (explicitly returning `Result<void, WriteError>`) for scripts and tutorials.
