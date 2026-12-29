---
name: zeo-review
description: >-
  Review existing Zeo code for magic numbers, linear resource safety, FFI
  soundness, API clarity, target portability, and idioms, producing a prioritized
  report with exact Z-* rule citations and concrete fixes. Use whenever auditing,
  reviewing, critiquing, or checking .zeo files, modules, packages, or diffs.
---

# Zeo review

Review Zeo code against the rules in `zeo-best-practices` and report what to change.
The output is a review, not a rewrite: the caller decides what to fix. Modify source
files only when explicitly asked.

## 1. Establish scope

- **Z-ZEO-FIRST:** Block new or expanded handwritten C without a specific
  compatibility constraint, a required capability missing in Zeo, or a
  matched benchmark showing Zeo misses a required performance target.
  Check that the exception covers only the necessary operations. Apply the
  [implementation language rule](../../../AGENTS.md#implementation-language)
  to compiled helpers even when the surrounding subsystem already uses C.

- **What to read:** Review only what was requested — a file, module, package, or diff
  (for a diff, inspect changed hunks and callers affected by signature or invariant
  changes).
- **Library vs application:** Check `package.toml` (`kind = "static-library"` /
  `"shared-library"`, or exported `pub` module surfaces). Hold library/reusable APIs
  strictly to `enum` over integer codes, typed `Result`/`Option` returns, narrow
  visibility, and zero opaque `bool`s; allow simpler concrete glue in CLI entrypoints.
- **Configured targets:** Check `package.toml` for `wasm32-freestanding`,
  `wasm64-freestanding`, or `wasm32-wasip3` targets so WASM pruning and type-resolution
  invariants are checked too.

## 2. Run Zeo tools first, if available

Run from the package root and fold findings into the report instead of pasting raw logs:

```sh
zeo fmt --check
zeo check package.toml --target <each-target>
zeo test
```

When reviewing the Zeo compiler, use `mise run test:catalog` from its checkout
to identify applicable verification lanes and report which compiler each one
exercised. If no `zeo` binary is available, say so upfront and review by reading.

Use the self-documenting compiler workflow in `zeo-best-practices` to look up
diagnostic codes, inspect public signatures, and trace checked call sites.

## 3. Priority checklist

Flag comments that restate readable code. Ask for a local explanation when
an invariant, external constraint or safety obligation would otherwise be
hidden. Check that ADRs do not link to code and guides avoid source lines.

Examine code in this priority order (real soundness/safety bugs first, then brittle magic
numbers and design smells):

### Correctness, soundness & linear safety

- Unjustified or oversized `unsafe` blocks lacking `// SAFETY:` comments, or `unsafe`
  wrapping safe loops and control flow (`Z-MINIMAL-UNSAFE`).
- Handwritten `extern C fn` mismatching C ABI types across TUs under LTO (prefer
  `c import` or exact scalar/`uintptr_t`/`RawPointer` types) (`Z-C-IMPORT-FIRST`).
- `Callback<...>` / `std.mem.raw_to_callback` with `RawPtr<T>`, references, or
  undocumented calling conventions (`Callback<...>` allows C scalars, `RawPointer`, and
  `repr(transparent)` wrappers around them) (`Z-CALLBACK-CONTRACT`).
- Unsynchronized or overly broad `static mut` state (`Z-AVOID-STATIC-MUT`), or mutexes
  not unlocked immediately via `defer std.sync.unlock(move guard)` (`Z-THREAD-PERMS`).
- Thread-affine native handles missing `local resource struct` (`Z-THREAD-PERMS`).
- Linear resources (`FixedAllocator`, `Buffer`, `File`, `MappedFile`, `DynLib`, locks)
  missing immediate `defer`/`errdefer`, unjustified `std.ownership.leak`, or misused
  `std.ownership.assume_released` (`Z-DEFER-IMMEDIATELY`, `Z-EXPLICIT-LEAK`,
  `Z-ERRDEFER-TRANSFERS`).
- Panicking allocators or `assert_exact` reachable on untrusted/dynamic input
  (`Z-NO-PANIC-ON-INPUT`).
- Host-only types (`DynLib`, `File`, `TcpStream`, `IoError`, `NetError`) in top-level
  signatures or struct fields compiled on WASM targets (`Z-COMPTIME-TARGET`).

### Brittle magic values & type modeling

- Raw integer discriminants (`alg_id: i32`, `op: u8`, `how: i32`) or `if code == 1`
  lookup helpers (`crypto_alg_want`) instead of an `enum` + `impl` with exhaustive
  `match` (`Z-ENUM-OVER-INT`).
- Undocumented bare protocol/OS/capacity literals (`8`, `512`, `4294967295`,
  `2147483647`) instead of named `const` declarations (`Z-NAMED-CONST`).
- Sentinel returns (`-1`, `-2`, `0`) instead of `Option<T>` / `Result<T, E>`
  (`Z-OPTION-RESULT-OVER-SENTINEL`).
- Opaque `bool` flags in public or shared signatures (`Z-NO-BOOL-PARAM`).
- Manual range checks paired with `std.num.truncate` where `std.num.exact` checks range
  and narrows safely in one operation (`Z-EXACT-OVER-TRUNCATE`).
- Manual byte-offset math (`base + 8`, `base + 32`) instead of `repr(C) struct` +
  `std.mem.size_of` / `align_of` (`Z-REPR-C-OVER-OFFSETS`).
- Multiple `&mut` out-parameters where a returned `struct` or `Result` is clearer
  (`Z-STRUCT-OVER-OUTPARAMS`).
- Interchangeable raw scalar IDs/handles where a newtype tuple struct
  (`repr(transparent) derive(Eq, Ord) struct Port(private u16);`) prevents mix-ups
  (`Z-INVALID-STATE`), or manual field-by-field comparison helpers where
  `derive(Eq, Ord)` or `impl Eq` / `impl Ord` applies.

### Ownership, allocation & performance ergonomics

- Raw `i32`/`usize` handles used internally where `resource struct` enforces cleanup
  (`Z-RESOURCE-STRUCT`).
- Allocating and byte-copying read-only `Slice` data into temporary buffers instead of
  passing `unsafe { std.mem.raw_slice(s) }` (`Z-NO-UNNECESSARY-COPY`).
- Overlapping borrows instead of `{ ... }` scoped `slice_mut` blocks (`Z-SCOPE-BORROWS`).

### Idiom, clarity & modularity

- Repetitive `match` boilerplate where `try` propagates cleanly (`Z-TRY-PROPAGATE`).
- Wildcard `_` arms on package-owned enums masking unhandled cases (`Z-MATCH-EXHAUSTIVE`).
- Manual counter `while` loops where `for i in 0..len` is clearer (`Z-RANGE-LOOPS`), or
  hand-written slice copy loops instead of `std.mem.copy` (`Z-NO-UNNECESSARY-COPY`).
- Overlong functions, duplicated platform blocks, verbose `x: x` in record
  literals/patterns where field shorthand (`Point { x, y }`) fits, or non-standard naming
  (`get_` prefix, `Helper`/`Util` names, `var` instead of `const`)
  (`Z-KEEP-FUNCTIONS-SMALL`, `Z-NAMING`).

### Tests

- Missing error-path, empty-input, overflow, or WASM target coverage, or tests omitting
  `try std.testing.expect(...)` (`Z-PORTABLE-TESTS`).

Read `zeo-best-practices` and its `references/` whenever a rule detail needs confirmation.

## 4. Report format

Use this structure:

```markdown
# Zeo review: <target reviewed>

<One paragraph: what the code does, library or application scope, targets checked, overall
verdict, and the highest-impact change.>

## Must fix
### 1. <Short title> (`src/file.zeo:42`)
**Rule:** `<Z-CODE>` (<rule summary, zeo-best-practices>)
**Problem:** <One or two sentences explaining the concrete bug, unsoundness, or hazard.>
**Fix:**
```zeo
<smallest diff or replacement snippet fixing this site>
```

## Should fix
### 2. ...

## Consider
### 3. ...

## What's already good
- <2 to 4 specific strengths worth preserving>
```

Sorting and reporting rules:

- **Must fix:** memory/FFI soundness holes, unreachable cleanup, reachable panics on bad
  input, WASM target breakage, or race/sync bugs.
- **Should fix:** brittle magic IDs/sentinels (`Z-ENUM-OVER-INT`, `Z-NAMED-CONST`),
  manual offset math, unnecessary copies, opaque `bool`s, `truncate` instead of
  `std.num.exact`, or missing tests on failure paths.
- **Consider:** naming polish, `for` loops, `const` over `var`, extracting small helpers.
- Cite `path:line` (or `whole file`), group repeated instances of the same smell into one
  finding listing the lines, respect deliberate documented trade-offs (note under
  *Consider*), and leave source files untouched unless asked to refactor.
