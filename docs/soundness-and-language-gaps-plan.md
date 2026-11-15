# Compiler soundness and language consistency plan

Status: active Phase 2 remediation plan (Phase 1 Sections 1–4 and 5.1–5.3 implemented; Phase 2 second-pass items and Section 5.4 active). This document captures the concrete soundness bugs, semantic edge cases, parser/codegen defects, and language orthogonality gaps identified during architectural reviews of the compiler in `src/`.

## 1. Deferred cleanup soundness bypass (`defer` / `errdefer`)

### Root cause

In `src/check/cleanup.rs` (`register_cleanup`), deferred blocks are initially typechecked with `self.validating_deferred = true`. While `validating_deferred` is `true`, three core safety checks return `Ok(())` unconditionally:

- Borrow conflict checking in `src/check/borrow.rs` (`check_access`, lines 236–238).
- Uninitialized binding read checking in `src/check/borrow.rs` (`check_initialized_read`, line 281).
- Uninitialized move and use-after-move checking in `src/check/ownership.rs` (`move_value` and `check_moved`, lines 18 and 76).

The checker assumes that `exit_cleanup` (which runs with `validating_deferred = false`) will re-verify every registered cleanup block at each control-flow exit. That assumption fails in three cases:

1. **Unreached `errdefer` in `Ok`-only functions**: In `src/check/cleanup.rs` (`return_cleanup`, lines 228–257), returning `Result.Ok(...)` sets `known = Some(false)`, which runs only `exit_cleanup(0, false)` and skips `errdefer` entries. If a function returning `Result<T, E>` contains no `try` or `Result.Err(...)` return, and ends in `return Result.Ok(...)`, `finish_cleanup` (lines 64–66) also skips `exit_cleanup` because `returns == true`. The `errdefer` body is never checked with `validating_deferred = false`.
2. **Unreached `defer` after diverging control flow**: A `defer` registered before an unconditional `while true {}` loop or diverging path is never reached by `finish_cleanup` or `return_cleanup` with `validating_deferred = false`.
3. **Locals declared inside `defer` or `errdefer`**: Even when `exit_cleanup` runs, bindings declared inside the deferred block itself have their initial registration pass executed with `validating_deferred = true`.

### Required fix

- Track the scope depth at which `register_cleanup` begins so bindings declared inside the deferred block are always checked for initialization, moves, and borrows even during registration.
- Record whether each registered `Cleanup` entry was exercised by at least one `exit_cleanup` pass with `validating_deferred = false`. If any `defer` or `errdefer` remains unexercised when exiting its lexical scope, run a validation pass over a cloned `FlowState` with `validating_deferred = false`.
- Add negative regression tests in `tests/programs.rs` verifying that uninitialized reads, double moves, and conflicting borrows inside an unreached `errdefer` are rejected.

## 2. Unprotected assignment target during RHS evaluation

### Root cause

In `src/c.rs` (`E::Assign`, lines 1498–1505), assignment lowers to C11 by taking the address of the target place before evaluating the right-hand side:

```c
T *zeo_t0 = &(target);
T zeo_t1 = value;
*zeo_t0 = zeo_t1;
```

However, in `src/check.rs` (`Expr::Assign`, lines 2457–2534):

1. `self.check_access(&self.place_origins(&target_place), None, borrow::Access::Write, offset)?;` runs *before* `self.expression_with(value, Some(place.ty))?`.
2. No write loan on `target_place` (or its index subexpressions) is held in `protected_loans` / `temporary_loans` while checking `value`.
3. After `value` is checked, `target_place` is not re-checked for moves (`check_moved`) or conflicting borrows before `self.flow.initialize(binding.id, &path, ...)` marks the destination initialized.

This allows two unsound patterns to compile:

- **Move of LHS root in RHS**: `x.field = consume(move x);` moves `x` inside `value`, then re-initializes `x.field` on a moved value while the emitted C writes through `zeo_t0`.
- **Conflicting mutation of LHS container in RHS**: `arr[idx] = mutate(&mut arr);` mutably borrows `arr` while `zeo_t0` holds `&arr.items[idx]` across the call.

### Required fix

- Align semantic checking and C lowering: evaluate `value` before computing `&target` (or hold an active write loan on `target_place` during `value` evaluation and re-run `check_moved` + `check_access(..., Access::Write)` after `value` completes).
- Add negative regression tests covering `x.field = consume(move x)` and `arr[idx] = mutate(&mut arr)`.

## 3. Composite `resource struct` destruction and `errdefer` return flow

### Composite `resource struct` partial-move catch-22

In `src/check/ownership.rs` (`move_value`, lines 88–96), moving a field out of any `resource struct` is unconditionally rejected with:

```text
designated resource must be transferred whole; use a non-resource aggregate for partial field moves
```

When a user defines a composite `resource struct` that owns an inner resource field (for example, `resource struct Wrapper { buf: Buffer<'static> }`), its release function `fn close(w: Wrapper)` cannot call `std.mem.release(move w.buf)` because moving `w.buf` is rejected as a partial move. Conversely, calling `unsafe { std.ownership.assume_released(move w); }` consumes `w` whole without releasing `w.buf`, leaking the inner resource.

**Fix**: Allow destructuring or moving fields out of a `resource struct` within its defining module (or via an explicit destructuring binding that discharges the outer struct's linear obligation and transfers linear obligations to its constituent resource fields).

### Non-literal `Result` return with active resource-moving `errdefer`

In `src/check/cleanup.rs` (`return_cleanup`, lines 228–258), `known` is `Some(false)` or `Some(true)` only when the `return` operand is syntactically a literal `Result.Ok(...)` or `Result.Err(...)` (`ExpressionKind::Variant`). When a function with `errdefer release(move r);` executes `return helper();` or `return res_var;`, `known` is `None`, and `return_cleanup` runs both `exit_cleanup(0, false)` and `exit_cleanup(0, true)` from the same pre-return `FlowState`.

- If `r` was not moved before `return`, the normal (`Ok`) cleanup path fails `check_exit_obligations` with `unreleased resource owner`.
- If `r` was moved before `return`, the error (`Err`) cleanup path fails inside `errdefer` with `use of moved value`.

**Fix**: Either support `return try expr;` / lower `return non_variant_result;` into a branch that runs `errdefer` only on the `Err` tag when `errdefer` is present, or emit a clear diagnostic instructing the author to use `try` before returning `Result.Ok(...)`.

## 4. Parser, static float codegen, and `comptime` numeric defects

### Nested generic `>>` token splitting (`src/syntax.rs`)

- **Problem**: `src/syntax.rs` (line 2145) lexes `>>` as a single shift token, and `type_parameters` (lines 1471–1478), `generic_arguments` (lines 1560–1575), and `type_expr` call `self.expect(">")`. Nested generic types such as `Option<Option<i32>>` or `Result<Option<i32>, Error>` fail to parse unless written with an interior space (`Option<Option<i32> >`).
- **Fix**: Teach the parser's angle-bracket closing helper in type/generic contexts to consume the first `>` of a `>>` token and leave a single `>` token in the stream.

### Exact static float initializers (`src/c/statics.rs`)

- **Problem**: Runtime float literals in `src/c.rs` (lines 1429–1434) preserve exact IEEE-754 bits via `zeo_f32_bits(0x...u)` / `zeo_f64_bits(0x...ull)`, whereas static float initializers in `src/c/statics.rs` (lines 43–47) format floats with `format!("{:e}f", f32::from_bits(...))`, which can lose `-0.0` sign or exact bit representations.
- **Fix**: Emit exact C hexadecimal floating-point literals or bit-preserving union/macro initializers in `src/c/statics.rs`.

### Deterministic `std.num.*` in `std.comptime.eval` (`src/comptime.rs`)

- **Problem**: `src/comptime.rs` (`eval_expr`, lines 344–411) rejects `E::Numeric` (`std.num.wrapping_add`, `saturating_add`, `checked_add`, etc.) and `E::Convert` (`std.num.exact`, `truncate`), even though those operations are pure, target-deterministic scalar operations already implemented for runtime checking.
- **Fix**: Evaluate `E::Numeric` and `E::Convert` in `src/comptime.rs` using the same logical-width integer and strict float rules used by constant/runtime evaluation.

## 5. Language orthogonality and expressiveness roadmap

Beyond immediate bug fixes, several hardcoded restrictions create expressiveness cliffs that should be addressed systematically:

1. **Local reference rebinding (`src/check.rs:2474-2478`)**: Allow reassigning a `var` binding of reference or view type (`&'a T`, `Slice<'a>`, `Text<'a>`) when the new value's origin set satisfies the binding's lifetime constraints, enabling iterative reference cursor traversal.
2. **Borrow-bearing user aggregates (`src/aggregate.rs:469-485, 621-642`)**: Replace the hardcoded exemption that allows only built-in `Result<T, E>` to hold `Slice`, `SliceMut`, and `Text` with a general lifetime-parameterized aggregate rule so tuples, `Option<T>`, and lifetime-annotated `struct`/`enum` definitions can carry borrowed views safely.
3. **Symmetric generic parameters and bounds (`src/syntax.rs:1457-1479`, `src/generics/interfaces.rs`)**: Extend `struct`, `enum`, and `impl` declarations to support interface bounds, `comptime` value parameters, and lifetime parameters on par with `fn`.
4. **Unifying `Type::Checked` with `Option` / `Result` (`src/semantic/check/ir.rs`)**: Migrate `std.num.checked_*` and `std.num.exact` from the special-purpose `Type::Checked(Number)` representation to standard `Option<T>` or `Result<T, NumericError>` so checked arithmetic composes with `match` and `try`.

## 6. Phase 2 second-pass soundness, runtime, and checked-arithmetic items

1. **Assignment container and index protection (`src/semantic/check/places.rs`, `src/semantic/check/memory.rs`, `src/semantic/check/borrow.rs`, `src/semantic/check/expressions.rs`)**:
   - When assigning to `*p = rhs`, `s[i] = rhs`, or `arr[idx] = rhs`, protect both the referent origin and the pointer/slice container binding (`p` / `s`) during `rhs` evaluation, and re-verify target place and index bindings after `rhs` so `rhs` cannot move, release, or rebind `p`, `s`, or bindings read in `idx`.
2. **Loop `continue` borrow validation and diverging `if` branches (`src/semantic/check/statements.rs`, `src/semantic/check/borrow.rs`)**:
   - Record `self.borrowed` snapshots at `S::Continue` into the loop frame (`continue_borrowed`) and validate all `continue` borrow snapshots at loop exit after the full loop body's accesses are collected; also account for `continue` borrow snapshots across diverging `if` branches and truncate `break_borrowed` alongside `breaks` when `ignored_breaks` is used.
3. **Sequential `defer` borrow persistence (`src/semantic/check/cleanup.rs`)**:
   - Allow `self.borrowed` changes (such as local reference rebinding inside a `defer`) to persist across subsequent deferred cleanups in the same `exit_cleanup` sequence while restoring `self.borrowed` afterward, and save/restore `registration_borrowed` alongside `registration_flow` in `finish_cleanup`.
4. **Scoped task sibling cancellation (`src/codegen/c/tasks.rs`)**:
   - Ensure `TaskScope::poll` sets `requested = true` on the cancellation token whenever any polled task `0..N` finishes with `Result.Err` (`tag == 1`), not only when `ready.len() == 1`.
5. **`dyn` interface methods returning references (`src/semantic/check/dynamic.rs`, `src/semantic/check/expressions.rs`, `src/semantic/check/borrow.rs`)**:
   - Attach a loan to `ExpressionKind::DynamicCall` when returning a reference or borrow-bearing type (tying the loan origin to the receiver) and handle `ExpressionKind::DynamicCall` in `reference_value`.
6. **Generic `impl` reference lifetimes and recursive bound checks (`src/frontend/generics/interfaces.rs`, `src/semantic/aggregate/layout.rs`, `src/frontend/generics.rs`)**:
   - Respect explicit `'static` lifetime requirements on `TypeKind::Reference` in `unify_type_pattern`, include lifetimes in `instantiated_from` equivalence checks, and preserve `instantiate_impls` across recursive calls in `check_type_bounds_with_impls`.
7. **Float results in `std.comptime.eval` and `Option<T>` unification for checked arithmetic (`src/semantic/check/calls.rs`, `src/semantic/comptime.rs`, `src/semantic/check/ir.rs`, `src/semantic/aggregate/shapes.rs`, `src/codegen/c/`)**:
   - Support `Type::Float(_)` results in `std.comptime.eval`.
   - Replace `Type::Checked(Number)` with standard `Option<T>` for `std.num.checked_*` and `std.num.exact` while keeping `std.num.is_valid` and `std.num.value_or` working on `Option<Number>`.
