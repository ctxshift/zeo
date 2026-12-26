---
name: zeo-port
description: >-
  Port modules and C shims from C, C++, Rust, Zig, or Python into idiomatic,
  type-safe Zeo while preserving observable behavior. Use when replacing C host
  shims, migrating native libraries, or rewriting modules in Zeo using enums over
  magic numbers, resource structs, Result/Option, std.os/std.fs/std.net, and
  comptime platform checks.
---

# Zeo port

Port the observable behavior cleanly using native Zeo idioms rather than a line-by-line
C transliteration. Translating raw `i32` tag codes, `-1`/`-2` sentinels, manual byte
offsets, global mutable tables, and temporary copy buffers into `.zeo` preserves every
C bug while fighting Zeo's ownership checker on top.

## 1. Understand the source before writing Zeo

1. **Read the implementation, header, callers, and existing tests.**
2. **List observable contracts:** every function/operation, valid and invalid inputs,
   error modes, byte limits, platform behavior (`Windows`, `POSIX`, `WASM`), integer
   ranges, and lifetime/thread-safety invariants (for example, retained DLL handles).
3. **Separate essential behavior from incidental source artifacts:**
   - Incidental C artifacts to drop: `malloc`/`free` scratch copies, NUL-copying slices
     before read-only calls taking `(ptr, len)`, `-1`/`-2`/`NULL` sentinels, `#define`
     int codes passed as `i32`, `void *` scratch offsets, and OS `#ifdef` boilerplate
     covered by `std.os` / `std.fs` / `std.net` / `comptime if`.
   - Document any strange edge behavior or legacy quirk instead of silently altering it.

## 2. Pin behavior with tests first

Before removing C or legacy code, ensure characterization/regression tests cover both
success paths and failure cases (empty input, missing path/symbol, invalid variant,
overflow/bounds, reload/unload cycles) using `try std.testing.expect(...)`. Keep
existing test names or note the test mapping.

## 3. Design idiomatic Zeo APIs

Follow `zeo-best-practices` rules while mapping constructs from the source language:

### From C / C++

| In C / C++ | Idiomatic Zeo |
|---|---|
| `malloc`/`free`, `LoadLibrary`/`FreeLibrary`, `open`/`close` | `FixedAllocator`/`HeapAllocator` + `defer`, `std.os`/`std.fs` + `resource struct` |
| `#define` constants, `alg_id`/`op`/`how` ints, flag bits | Named `const` + `enum` with exhaustive `match` methods in `impl` (`Z-ENUM-OVER-INT`) |
| `NULL` / `-1` / `-2` / `errno` return conventions | `Option<T>` and `Result<T, ErrorEnum>` + `try` (`Z-OPTION-RESULT-OVER-SENTINEL`) |
| `foo(int in, size_t *out_a, uint32_t *out_b)` | Return a named `struct` or `Result<Struct, Err>` (`Z-STRUCT-OVER-OUTPARAMS`) |
| `const uint8_t *ptr, size_t len` (read-only) | Pass `Slice`; cross C synchronously via `unsafe { std.mem.raw_slice(s) }` |
| Distinct scalar `typedef` handles/IDs (`typedef uint16_t port_t;`) | `repr(transparent) derive(Eq, Ord) struct Port(private u16);` (zero-cost C ABI `typedef`, direct `HashMap` key) |
| NUL-terminated `const char *` argument | `std.text.validate` -> `std.text.c_string(&mut alloc, txt)` + `c_ptr(&owner)` |
| Manual byte offsets into scratch buffers | `repr(C) struct` + `std.mem.size_of` / `align_of` (`Z-REPR-C-OVER-OFFSETS`) |
| `(ULONG)len` guarded by `len <= 4294967295` | `std.num.exact(u32, len)` (`Z-EXACT-OVER-TRUNCATE`) |
| Global static mutable handle tables | Caller-owned state struct, or `AtomicI32` / `Mutex<T>` if shared |
| `#ifdef _WIN32` / `__wasm__` | `comptime if std.comptime.is_windows()` / `is_wasm()` (`Z-COMPTIME-TARGET`) |
| C++ exceptions across ABI | Keep a thin `extern "C"` C++ catcher returning status/value for `Result<T, E>` |

### From Rust

| In Rust | Idiomatic Zeo |
|---|---|
| `Drop` RAII types | `resource struct` + explicit consuming cleanup paired with `defer` / `errdefer` |
| `match` / `?` | `match` / `try` (on both `Result<T, E>` and `Option<T>`) |
| `Vec<T>` / arenas | `VectorStorage<T>` (`std.storage.fixed`/`heap`) or `Arena`/`OwnerRegion<T>` |
| `String` / `&str` | `OwnedString` (`std.text.copy`) and borrowed `Text` (`std.text.validate`) |
| `#[cfg(...)]` | `comptime if std.comptime.*()` (keep host types out of WASM-reachable signatures) |
| Traits / methods | `interface` + `impl Interface for Type` or inherent `impl Type` methods |
| Newtype tuple structs & `#[repr(transparent)]` (`struct Port(u16);`) | `repr(transparent) struct Port(private u16);` (nominal N-field tuple structs; single-field non-resource wrappers work directly as `HashMap<K, V>` keys) |
| `#[derive(PartialEq, Eq, PartialOrd, Ord)]` / `Ordering` | `derive(Eq, Ord)` or manual `impl Eq` / `impl Ord` returning `Order` (`Order.Less`, `Order.Equal`, `Order.Greater`) |
| `Arc<Mutex<T>>` | `std.sync.arc` / `std.sync.mutex` with explicit `unlock`, `destroy`, `arc_drop` |

### From Zig

| In Zig | Idiomatic Zeo |
|---|---|
| Error unions + `try` + `errdefer` | `Result<T, E>` + `try` + `defer` / `errdefer` (explicit `move` on owners) |
| `comptime if` / `@import("builtin")` | `comptime if std.comptime.*()` |
| `ArrayListUnmanaged(T)` | `VectorStorage<T>` with explicit `HeapAllocator` capacity management |
| `[]const u8` / `[]u8` | `Slice` / `SliceMut` + `std.mem.copy` / `std.mem.subslice` |

## 4. Keep the port proportionate and clean

- **Use `std` before FFI.** Replace host OS shims with `std.os` (`dlopen`, `dlsym`,
  `dlclose`, `random_bytes`, `current_exe`, `cpu_count`), `std.fs` (`mmap_read`,
  `open_read`, `stat_size`), `std.env`, `std.net`, and `std.poll` whenever they cover
  the capability. Leave thin C ABI shims only for genuine C export surfaces (such as
  pre-`main` C plugin registration constructors).
- **Avoid raw C bloat inside Zeo.** Keep `RawPointer`, `RawPtr<T>`, and
  `std.mem.raw_to_callback` isolated to tiny platform-adapter helpers; expose clean
  `enum`/`Result`/`Slice` APIs to the rest of the Zeo codebase.
- **Check all targets upfront.** If the ported module is linked into `wasm32` / `wasm64`
  targets, verify host-only types never leak into top-level signatures or struct fields.

## 5. Verify thoroughly

Run and confirm every check passes after the final edit:

```sh
zeo fmt
zeo check package.toml --target <each-target>
zeo test
```

When retiring C shims in a runtime project (such as a native runtime), also verify host,
WASM, Linux/POSIX, custom NIF, and **Peak RSS / benchmark** gates — dynamically loaded
host libraries (`LoadLibraryA` / `dlopen`) and eager link inputs can affect startup
working set as much as code logic.

## 6. Summarize the port clearly

When handing back a completed port, report succinctly:

- **API & symbol mapping:** what C/source functions were retired and what Zeo types and
  functions replaced them.
- **Behavior or quirk notes:** any boundary validation tightened, retained quirks, or
  platform caveats.
- **Verification run:** exact commands executed across all targets and observed results.
