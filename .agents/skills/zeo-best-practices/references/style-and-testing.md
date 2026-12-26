# Style, Idioms, and Testing in Zeo

Patterns for `Z-RANGE-LOOPS`, `Z-NAMING`, `Z-PORTABLE-TESTS`, and formatting rules
aligned with `docs/reference/formatting-style.md` and `docs/guides/testing.md`.

## 1. Formatting and layout (`zeo fmt`)

- Indent with **4 spaces** (no tabs; do not align arguments under earlier arguments).
- Aim for ~100 columns by breaking at syntactic boundaries; never split string literals,
  identifiers, or comments solely to fit.
- One blank line between top-level declarations; at most one blank line between logical
  steps inside a block. Preserve the file's LF or CRLF line endings.
- Trailing commas: add them when parameter, argument, tuple, record, or list items wrap
  one item per line; omit them when items sit cleanly on one line.
- Keep indexing (`arr[i]`) and fixed array types (`[u8; 256]`) inline.
- Record *declarations* put one field per line; small record *values* stay on one line,
  using field shorthand (`Point { x, y }`) in literals and patterns when names match.
- Keep tuple structs compact (`struct Port(u16);`) and place `repr(...)` / `derive(...)`
  attributes inline on the `struct`/`enum` declaration header.
- Put `{` on the declaration/control-flow header line and `} else {` on one line. A
  `match` arm with one short statement or expression stays on one line (`=> { ... }` or
  `=> expr,`).

## 2. Idiomatic control flow and loops

- **Exclusive range loops:** Prefer `for i in 0..len { ... }` (where `i` infers `usize`
  from `len: usize` or context) instead of `var i: usize = 0; while i < len { ...; i += 1; }`.
  Notice `'outer: for i in 0..rows { ... }` works with `break 'outer;` / `continue 'outer;`.
- **Use `const` over `var` whenever a binding is not reassigned.** Build mutably only
  when needed; avoid leaving unnecessary `var` locals around.
- **Exhaustive `match`:** Omit wildcard `_` arms when switching over package-owned
  enums so new variants fail loudly at compile time.
- **Explicit tail calls:** Use `tail return helper(...)` inside hot interpreters or deep
  self/mutual recursion only when tail-call elimination is part of the stack contract.

## 3. Comments and documentation

- Omit comments that an agent can easily infer from the code. Prefer clearer
  names and types. Use `///` on public declarations for caller obligations,
  failure modes or ownership rules that the signature leaves implicit.
- Keep a non-obvious reason beside the operation it constrains. For example,
  explain why a buffer must outlive a foreign call if the API hides that fact.
- Put `// SAFETY: ...` immediately before every `unsafe { ... }` block, stating why
  pointers, alignments, lifetimes, lengths, and thread access are valid.
- Cite an external specification beside a constant when the reason for its
  exact value would otherwise be lost.
- Keep code comments timeless: explain **why** (invariants, non-obvious protocol rules),
  not temporary PR/task history or issue tracker IDs.

## 4. Organizing and writing tests

- **Same-file `test "name" { ... }`:** Short unit tests needing `private` helpers.
- **Paired `<stem>_test.zeo`:** Larger unit suites beside `<stem>.zeo` (shares module
  `private` visibility when stem and directory match exactly).
- **Integration target (`integration-test = true` in `package.toml`):** Public API
  verification under a distinct `root-module`; cannot reach internal `private` helpers.
- **`std.testing.expect`:** Always propagate with `try std.testing.expect(cond);` inside
  tests so `defer` cleanups execute on failure rather than leaking or panicking early.
- **What to test:** Test observable behavior, boundary values (zero length, exact type
  limits, malformed input, missing resources, `Result.Err` / `Option.None` variants,
  round-trips), not restated constants. When fixing a bug, write the failing test first.
- Run `zeo test --list`, `zeo test --filter "<pattern>"`, and `zeo test --target <t>`
  to iterate quickly, then run full `zeo check` across all targets and full `zeo test`.
