# FFI, `repr(C)`, Targets, and Concurrency in Zeo

Patterns for `Z-C-IMPORT-FIRST`, `Z-REPR-C-OVER-OFFSETS`, `Z-CALLBACK-CONTRACT`,
`Z-AVOID-STATIC-MUT`, `Z-COMPTIME-TARGET`, and `Z-THREAD-PERMS`.

## 1. C boundaries: `c import` and LTO-safe `extern C fn`

Prefer `c import mod from "header.h" { fn_name; }` whenever C signatures use standard
ABI scalars, pointers, or structs supported by `c import` so types are checked against
the real C header.

When `extern C fn` is required:

- Match the C prototype types **exact-for-exact** (`usize` <-> `uintptr_t`, `RawPointer`
  <-> `uint8_t *`, `bool`/`f32`/`f64`/`i8..i64`/`u8..u64`/`repr(C)` structs). Passing
  `RawPtr<u8>` or `RawPointer` against a C function typed `const MyStruct *` violates
  strict C pointer compatibility and can miscompile under `/LTCG` or `-flto`. If needed,
  expose a thin `uintptr_t` bridge function in C cleanly.
- Never put checked references (`&T`), `Slice`, `Text`, `enum`, or `resource struct`
  across `extern C fn`; convert at the Zeo boundary inside a reviewed wrapper.

## 2. Use `repr(C) struct` instead of manual byte offsets

**Before (fragile pointer arithmetic into an untyped byte buffer):**

```zeo
const base = std.mem.raw_ptr_addr(std.mem.raw_ptr_from_raw(u8, std.mem.raw(&mut meta)));
const mod_len_ptr = std.mem.raw_ptr_from_addr(usize, base);
const fn_len_ptr = std.mem.raw_ptr_from_addr(usize, base + 8);
const arity_ptr = std.mem.raw_ptr_from_addr(u32, base + 16);
```

**After (compiler-enforced C ABI layout + `std.mem.size_of` / `std.mem.align_of`):**

```zeo
repr(C) struct NifMeta {
    pub mod_len: usize,
    pub fn_len: usize,
    pub arity: u32,
}
// Query `std.mem.size_of(NifMeta)` / `std.mem.align_of(NifMeta)` cleanly (safe, no `unsafe`),
// or declare `extern C fn typhon_custom_nif_info(..., out_meta: RawPtr<NifMeta>) -> i32;`.
```

Remember `align(N)` and `packed` are mutually exclusive in `repr(C, ...)` and packed
fields cannot produce aligned checked references. For single-field value newtypes that
must keep exact inner C ABI representation across `extern C fn`, `export C fn`, `RawPtr<T>`,
and `Callback<...>`, use `repr(transparent) struct Port(pub u16);` (emits a direct C `typedef`).

## 3. Dynamic symbol lookup & `Callback<...>` rules

- `Callback<Arg1, ..., Ret>` accepts C scalars (`i32`, `u32`, `usize`, etc.),
  `RawPointer`, and `repr(transparent)` single-field wrappers around them (never `RawPtr<T>`,
  checked references, or slices). The **last** type
  argument is the return type (`Callback<i32>` or `Callback<RawPointer>` takes zero C
  arguments; `Callback<RawPointer, usize, void>` returns `void`).
- Guard `std.os.dlopen` / `std.os.dlsym` / `std.os.dlclose` / `std.mem.raw_to_callback`
  inside `unsafe` on host targets. Close invalid handles with `std.os.dlclose(move lib)`.
  Only retain a handle with `std.ownership.leak(move lib)` when process-lifetime retention
  is required (for instance, preventing concurrent worker threads from executing unmapped
  pages after a reload), and document that invariant with a comment.
- Note for Windows DLLs: `BCrypt*` / `Win32` x64 `WINAPI` matches the standard C x64
  ABI; check `std.comptime.is_windows()` before resolving Win32 vs POSIX symbol names.

## 4. `comptime if` and WebAssembly target rules

Zeo evaluates `comptime if std.comptime.*()` at compile time and **skips checking the
untaken branch**. Keep these target rules in mind whenever a module builds on both Host
and `wasm32`/`wasm64`:

1. **Never mention host-only types in top-level function signatures or `struct` fields**
   of a shared module compiled on WASM. Top-level signatures and record definitions are
   resolved unconditionally even if callers sit inside `comptime if is_host()`. Forbidden
   types on WASM include `DynLib`, `File`, `MappedFile`, `TcpListener`, `TcpStream`,
   `UdpSocket`, `IoError`, `NetError`, and `ExecBuffer`.
   - Keep `DynLib` / `File` / `MappedFile` strictly inside the host branch of `comptime if`,
     or pass portable `Text` / `usize` handles to shared helpers whose signatures are pure
     scalars/slices.
2. In WASM no-op stubs taking `out: &mut [T; N]`, never write `_ = out;` (discarding an
   exclusive reference triggers `[E0302]`). Write `_ = out[0];` or guard the call site
   instead.

## 5. Concurrency, atomics, and `static mut`

- Prefer passing `&mut State` / `&AtomicI32` / `&Mutex<T>` over `static mut`.
- Use `std.sync.mutex`, `std.sync.rwlock`, and `std.sync.arc` when state crosses threads,
  pairing locks with `defer std.sync.unlock(move guard);` and cleaning up handles via
  `destroy` / `into_inner` / `arc_drop`.
- Mark thread-affine C handles `local resource struct` so the compiler prevents `Send`/
  `Sync` transfers across `std.sync.spawn` / `spawn_scoped`.
- If `static mut` is unavoidable (freestanding single-threaded PRNG or lock-free
  process-wide function table), document the synchronization / thread-safety contract on
  the declaration and confine reads/writes to one narrow module.
