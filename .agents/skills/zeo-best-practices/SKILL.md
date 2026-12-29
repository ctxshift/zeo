---
name: zeo-best-practices
description: >-
  Write idiomatic, type-safe, maintainable Zeo code. Use whenever creating,
  refactoring, debugging, reviewing, or explaining .zeo files, modules, packages,
  package.toml targets, FFI wrappers, or tests — including linear ownership,
  enums over magic integers, explicit numeric conversions, comptime target
  branching, and C interop.
---

# Zeo best practices

Write Zeo-shaped systems code that lets the compiler's linear ownership, exhaustive
pattern matching, checked arithmetic, and compile-time target checks carry invariants
instead of duplicating fragile C patterns. Detailed examples and patterns live in
`references/`.

## Z-ZEO-FIRST

Use Zeo for project-owned compiled code. Apply the
[implementation language rule](../../../AGENTS.md#implementation-language)
to handwritten helpers, including code embedded in emitter strings. Expose
only the necessary foreign operation and express ownership, validation and
policy in Zeo. Preserve generated C11 output and foreign interoperability.

## Self-documenting compiler workflow

- Start with `zeo guide` for the offline overview, or run `zeo guide list` to
  find a topic. Use `zeo explain CODE` for a diagnostic's causes and safe fixes.
- From the package root, run `zeo map --pub --sig` to find public declarations
  and their signatures, then `zeo show SYMBOL --callers` to locate calls to a
  declaration. You can also pass a source file, directory, or manifest.
- Use `--diagnostic-format=compact` for one line per diagnostic or
  `--diagnostic-format=json` for tools that read structured diagnostics. Set
  `ZEO_OUTPUT=compact` in the environment to make compact diagnostics the default.

## 1. Mindset

- **Write Zeo-shaped code, not C in `.zeo` syntax (`Z-ZEO-SHAPED`).** Model closed
  choices with `enum`, `match`, and `impl` methods; errors with `Result<T, E>` and
  `try`; absence with `Option<T>`; owned OS handles with `resource struct` and
  `defer`/`errdefer`; bounds-checked slicing and copies with `for i in 0..len` and
  `std.mem.copy`; and FFI layouts with `repr(C) struct` instead of raw integer codes,
  sentinels, manual byte offsets, or manual copy loops.
- **Make invalid states unrepresentable (`Z-INVALID-STATE`).** Push invariants into
  the type system: `enum` variants instead of `i32` tag codes or `u8` state bytes,
  data-carrying enum variants instead of "field B is only valid when flag A == 1",
  tuple/newtype structs (`pub repr(transparent) derive(Eq, Ord) struct Port(private u16);`,
  `pub resource struct Fd(private i32);` — single-field newtypes also work directly as
  `HashMap<K, V>` keys and borrow-compare via `Eq`/`Ord`), and fallible constructors
  (`Port.new(...)`) instead of comments explaining caller preconditions.
- **Application code vs library code (`Z-APP-VS-LIB`).** Module-public and package
  library APIs must strictly use typed errors, named `enum`/`struct` types, explicit
  lifetimes, narrow visibility, and zero magic numbers or `bool` parameters. CLI/binary
  entrypoints may keep concrete glue direct without speculative abstractions.
- **Let the compiler and formatter do the work (`Z-TOOLS`).** `zeo fmt` owns layout;
  the compiler checks move semantics, borrows, exhaustiveness, overflow, and target
  capabilities. Never bypass those checks with global mutable integers or oversized
  `unsafe` blocks.

## 2. Before you hand back code

Run these from the package root and resolve every error:

```sh
zeo fmt
zeo check package.toml --target <target>
zeo test
```

- When a package ships WASM or WASI targets (e.g. `wasm32-freestanding`,
  `wasm64-freestanding`), run `zeo check` / `zeo build` for **every** configured
  target, not only host.
- Run the repository's applicable verification gates after the final edit.
  In the Zeo compiler checkout, use `mise run test:catalog` to choose lanes.

## 3. Types, enums & eliminating magic numbers

- **Replace integer discriminants with `enum` (`Z-ENUM-OVER-INT`).** Never pass raw
  `i32`/`u8` codes (`alg_id: i32`, `op: u8`, `how: i32`) through internal Zeo APIs
  for a closed set of cases. Define an `enum`, attach properties as exhaustive `match`
  methods in an `impl` block, and decode foreign/wire integers once at the boundary:

  ```zeo
  enum HashAlgorithm {
      Sha1,
      Sha256,
      Sha512,
      Md5,
  }

  impl HashAlgorithm {
      pub fn from_code(code: i32) -> Option<HashAlgorithm> {
          if code == 1 { return Option.Some(HashAlgorithm.Sha1); }
          if code == 2 { return Option.Some(HashAlgorithm.Sha256); }
          if code == 3 { return Option.Some(HashAlgorithm.Sha512); }
          if code == 4 { return Option.Some(HashAlgorithm.Md5); }
          return Option.None();
      }

      pub fn digest_len(self: Self) -> usize {
          return match self {
              HashAlgorithm.Sha1 => 20,
              HashAlgorithm.Sha256 => 32,
              HashAlgorithm.Sha512 => 64,
              HashAlgorithm.Md5 => 16,
          };
      }
  }
  ```

- **Name domain constants (`Z-NAMED-CONST`).** Every protocol constant, OS/ABI flag
  bitmask, buffer capacity, or upper limit (anything outside universal `0`/`1`) must
  be a `const SCREAMING_SNAKE_CASE: Type = ...;`. Comment only when the source
  or consequence of the value is unclear from the code. Use digit separators for readability
  (`0x0000_0008`, `1_000_000`). Module `const` bindings are evaluated at compile time
  with zero runtime static cost.
- **No `bool` parameters in public or shared signatures (`Z-NO-BOOL-PARAM`).**
  Call sites like `net_sockname(fd, true)` or `net_poll(fd, true, 25)` obscure intent
  and cannot grow a third mode. Use a two-variant `enum` (`Endpoint.Local`/
  `Endpoint.Peer`, `PollInterest.Read`/`PollInterest.Write`) or distinct functions.
- **Use `Option<T>` and `Result<T, E>`, never sentinels (`Z-OPTION-RESULT-OVER-SENTINEL`).**
  Never return `-1`, `-2`, `0`, or `""` to encode "missing", "would block", or failure
  in Zeo APIs. Return `Option<T>` when absence is normal and `Result<T, ErrorEnum>`
  when callers must handle failure causes.
- **Return structs instead of `&mut` out-parameters (`Z-STRUCT-OVER-OUTPARAMS`).**
  Return a named `struct`, tuple, `Option<T>`, or `Result<T, E>` instead of taking
  multiple `&mut` out-parameters. Caller-owned `&mut [u8; N]` or `SliceMut` buffers
  for I/O or zero-allocation reuse are the intended exception.
- **Use `repr(C) struct` instead of manual byte offsets (`Z-REPR-C-OVER-OFFSETS`).**
  Never compute struct field addresses manually (`base + 8`, `base + 32`, `base + 96`)
  inside raw buffers. Declare a `repr(C) struct` and query `std.mem.size_of(T)` and
  `std.mem.align_of(T)`.
- **Naming & visibility (`Z-NAMING`).** Use `UpperCamelCase` for types, interfaces,
  and enum variants; `snake_case` for functions, methods, modules, and locals;
  `SCREAMING_SNAKE_CASE` for constants and statics. Prefer `Type.new(...)` for primary
  constructors, omit `get_` on getters (`len`, `digest_len`), use field shorthand
  (`Point { x, y }`) in record literals and patterns, avoid weasel suffixes (`Helper`,
  `Util`, `Manager`), and keep symbols module-default or `private` unless external
  modules genuinely call them.

## 4. Numeric safety & explicit conversions

- **Prefer `std.num.exact` over range checks plus `truncate` (`Z-EXACT-OVER-TRUNCATE`).**
  Write `try std.num.exact(u32, len)` or match `std.num.exact(T, val)` instead of
  `if len <= 4294967295 { std.num.truncate(u32, len) }`. Reserve `std.num.truncate`
  strictly for intentional bit masking/wrapping (such as `word >> 56`) and
  `std.num.assert_exact` for compiler/domain invariants whose violation is a bug.
- **Checked arithmetic by default (`Z-CHECKED-ARITH`).** Standard `+ - * / % << >>`
  check overflow, division by zero, and shift width automatically. Reach for
  `std.num.checked_*`, `wrapping_*`, or `saturating_*` when wrap/saturation/Option is
  part of the contract (explicit `std.num.*` ops remain active under
  `--runtime-checks off`).
- **Explicit types & byte literals (`Z-LITERAL-TYPES`).** Annotate literals when
  context defaults to `i32`/`f64`. Use `b'/'` for `u8` ASCII bytes, `b"TAG"` for
  immutable byte `Slice`s, and `"text"` only for validated UTF-8 `Text`.

## 5. Ownership, linear resources & memory

- **Register `defer` or `errdefer` immediately (`Z-DEFER-IMMEDIATELY`).** Immediately
  after creating any linear owner (`std.mem.fixed`, `std.mem.heap`,
  `std.mem.allocate*`, `std.fs.open_*`, `std.fs.mmap_read`, `std.os.dlopen`,
  `std.storage.heap`, `std.sync.lock`), register its cleanup on the next line unless
  returning/moving ownership out.
- **Wrap owned handles in `resource struct` (`Z-RESOURCE-STRUCT`).** Wrap raw OS/FFI
  handles (`fd`, sockets, library handles) in a `resource struct` with explicit
  consuming cleanup methods (`close(move h)`) instead of raw `i32`/`usize` tokens so
  every branch and early return enforces cleanup.
- **Handle `errdefer` resource transfers explicitly (`Z-ERRDEFER-TRANSFERS`).** When an
  `errdefer` moves an owned resource on error, resolve fallible calls with `try` or
  `match` and explicitly return `Result.Ok(...)` / `Result.Err(...)` (Zeo rejects
  unbranched non-variant `Result` returns after a moving `errdefer`).
- **Avoid redundant staging copies (`Z-NO-UNNECESSARY-COPY`).** For synchronous
  read-only C calls taking a pointer + length, pass `unsafe { std.mem.raw_slice(s) }`
  instead of allocating and copying into a temporary buffer. Use `std.mem.copy(dst, src)`
  between slices instead of manual byte loops, `std.text.validate` for zero-copy UTF-8
  views, and `std.text.c_string` + `std.text.c_ptr` only when C requires a NUL byte.
- **Scope borrows cleanly (`Z-SCOPE-BORROWS`).** Wrap `std.mem.slice_mut(&mut buf)`
  mutations in a tight `{ ... }` block so the exclusive borrow ends before calling
  `std.mem.slice(&buf)` or `std.mem.raw(&mut buf)`. Reborrow `&mut` parameters
  explicitly with `&mut *param` if a built-in complains about transfer (`[E0302]`).
- **Justify `leak` and restrict `assume_released` (`Z-EXPLICIT-LEAK`).** Every
  `std.ownership.leak(move x)` requires a comment stating why process-lifetime
  retention is intentional (for instance, keeping a loaded plugin mapped across
  concurrent workers). Never call `std.ownership.assume_released` outside a
  `resource struct`'s own release implementation.

## 6. Errors, panics & control flow

- **Propagate with `try` (`Z-TRY-PROPAGATE`).** Prefer `const v = try expr;` in
  `Result`- and `Option`-returning functions over `match` boilerplate that just
  forwards `Err`/`None`. Remember cleanup registered via `defer`/`errdefer` runs when
  `try` exits early.
- **Never panic on external input (`Z-NO-PANIC-ON-INPUT`).** Use fallible
  `std.mem.allocate`, `std.mem.allocate_heap`, `std.storage.heap`, `std.num.exact`,
  and `std.text.validate` for dynamic sizes, untrusted lengths, and user data. Reserve
  `*_or_panic` and `assert_exact` for tiny fixed stack scratches or invariants whose
  failure indicates a program bug.
- **Exhaustive `match` (`Z-MATCH-EXHAUSTIVE`).** Match package-owned enums without `_`
  catch-all arms so adding a variant becomes a compile-time checklist across all callers.
  Note `Option.None` in patterns takes no `()`.
- **Prefer `for i in 0..len` ranges (`Z-RANGE-LOOPS`).** Use exclusive range loops
  (`for i in 0..len`) instead of manual `var i: usize = 0; while i < len { ...; i += 1; }`.
- **Small functions & shallow nesting (`Z-KEEP-FUNCTIONS-SMALL`).** Use early returns,
  split multi-stage procedures into small helpers, and extract shared logic instead of
  repeating platform or buffer-setup code. Reserve `dispatch match` for VM/bytecode or
  hot state-machine dispatch loops.

## 7. Unsafe, static state & C interop

- **Keep `unsafe` minimal and justified (`Z-MINIMAL-UNSAFE`).** Wrap only the raw
  pointer read/write, C call, `raw_slice`, `raw_to_callback`, or `static mut` access
  in `unsafe { ... }` (note `unsafe` is a statement block, not an expression, and never
  suppresses borrow/ownership/arithmetic checks). Always place a `// SAFETY: ...`
  comment above the block stating what invariant makes it sound.
- **Prefer `c import` and match C ABI types exact-for-exact (`Z-C-IMPORT-FIRST`).** Use
  `c import` for standard C headers so signatures stay type-checked against C. When
  handwriting `extern C fn`, match parameter/return types identically to the C
  header (`usize` <-> `uintptr_t`, `RawPointer` <-> `uint8_t *`); mismatching pointer
  pointee types across TUs causes UB under `/LTCG` or `-flto`.
- **Isolate dynamic callbacks (`Z-CALLBACK-CONTRACT`).** Keep `std.mem.raw_to_callback`
  in thin platform-adapter helpers documenting the C signature and calling convention.
  `Callback<Args..., Ret>` accepts C scalars, `RawPointer`, and `repr(transparent)`
  single-field wrappers around them (never `RawPtr<T>`), with the last type argument
  as the return type (`void` for none, single arg `Callback<R>` for 0-arg returning `R`).
- **Avoid `static mut` (`Z-AVOID-STATIC-MUT`).** Pass state structs cleanly instead of
  mutable globals. When shared concurrent state is needed, use `AtomicI32`, `Mutex<T>`,
  `RwLock<T>`, or `Arc<T>`. If `static mut` is strictly required (such as a single-
  threaded WASM PRNG or process-global provider table), state the synchronization
  contract in a comment on the declaration and isolate access to one small module.

## 8. Targets, comptime & concurrency

- **Respect `comptime if` and WASM pruning boundaries (`Z-COMPTIME-TARGET`).** Guard
  host-only calls (`std.fs`, `std.os`, `std.net`, `std.poll`, `raw_to_callback`)
  inside `comptime if std.comptime.is_wasm() { ... } else { ... }` or `is_host()` /
  `is_windows()`. Because Zeo resolves top-level function signatures and struct
  declarations even on WASM, **never** put host-only types (`DynLib`, `File`,
  `MappedFile`, `TcpListener`, `TcpStream`, `IoError`, `NetError`) in top-level
  function signatures or struct fields of modules compiled on WASM. In WASM no-op
  stubs, never discard `&mut [T; N]` with `_ = buf;` (triggers E0302); touch an
  element (`_ = buf[0];`) or guard callers at `comptime if` instead.
- **Thread safety and lock discipline (`Z-THREAD-PERMS`).** Mark thread-affine native
  handles `local resource struct` so they cannot cross threads. Pin `Send`/`Sync`
  contracts with `std.thread.require_send(&v)` / `std.thread.require_sync(&v)`. Always
  `defer std.sync.unlock(move guard)` immediately and never block or call unknown C
  callbacks while holding a lock.
- **Test layout and assertions (`Z-PORTABLE-TESTS`).** Keep short private checks in the
  defining file, larger unit suites in paired `<stem>_test.zeo`, and public API tests
  in `integration-test = true` targets. Use `try std.testing.expect(...)` so `defer`
  cleanup runs on failure, and cover edge cases (empty inputs, bounds/overflow, error
  variants, and round-trips).

## 9. Final checklist

Before finishing `.zeo` changes, confirm:

- `zeo fmt`, `zeo check` (across every target including WASM if configured), and
  `zeo test` pass cleanly.
- No bare integer/string discriminants (`alg_id`, `op`, `how`) or undocumented magic
  numbers (`Z-ENUM-OVER-INT`, `Z-NAMED-CONST`).
- No opaque `bool` parameters in public/shared APIs and no `-1`/`-2` sentinels where
  `Option<T>` or `Result<T, E>` fits (`Z-NO-BOOL-PARAM`, `Z-OPTION-RESULT-OVER-SENTINEL`).
- No `std.num.truncate` used purely to silence checked narrowing where `std.num.exact`
  applies (`Z-EXACT-OVER-TRUNCATE`).
- No manual byte offsets where `repr(C) struct` applies, and no temporary copy buffers
  for read-only `Slice` C calls (`Z-REPR-C-OVER-OFFSETS`, `Z-NO-UNNECESSARY-COPY`).
- Every linear resource has immediate `defer`/`errdefer` or `move` transfer
  (`Z-DEFER-IMMEDIATELY`), and every `unsafe` block is narrow with `// SAFETY:`
  (`Z-MINIMAL-UNSAFE`).

## References

Read these digests for full patterns, before/after examples, and Zeo compiler details:

- `references/types-and-errors.md`: replacing magic numbers (`crypto_alg_want`), `enum`
  modeling, `std.num.exact`, sentinels -> `Result`, structs vs out-parameters, and
  newtype tuple structs with `derive(Eq, Ord)` / `HashMap` wrapper keys.
- `references/ownership-and-memory.md`: `resource struct`, `defer`/`errdefer` rules,
  allocators, `Arena`/`VectorStorage`, `raw_slice`, `std.mem.copy`, and `Text`/`CString`.
- `references/ffi-and-targets.md`: `c import` vs `extern C fn`, `repr(C)` /
  `repr(transparent)`, `Callback`, `dlopen`/`leak`, `comptime if` WASM rules, and
  `std.sync` concurrency.
- `references/style-and-testing.md`: formatting conventions, visibility, `for` loops,
  and test organization with `try std.testing.expect`.
