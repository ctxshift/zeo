# Ownership, Linear Resources, and Memory in Zeo

Patterns for `Z-DEFER-IMMEDIATELY`, `Z-RESOURCE-STRUCT`, `Z-ERRDEFER-TRANSFERS`,
`Z-NO-UNNECESSARY-COPY`, `Z-SCOPE-BORROWS`, and `Z-EXPLICIT-LEAK`.

## 1. Linear `resource struct` handles and `errdefer`

Wrap OS file descriptors, sockets, or C handles in a `resource struct` so the compiler
rejects forgotten cleanup on any branch, loop break, or `try` error path. Inside the
defining module, module-private field moves allow destructuring during teardown:

This example assumes the package declares `zeo-std` as `std`.

```zeo
use std;

resource struct NativeHandle {
    id: i32,
}

impl NativeHandle {
    pub fn open(id: i32) -> Result<NativeHandle, i32> {
        if id <= 0 {
            return Result.Err(1);
        }
        return Result.Ok(NativeHandle { id });
    }

    pub fn close(handle: NativeHandle) -> void {
        // SAFETY: `handle` is consumed once and its underlying handle is released.
        unsafe {
            std.ownership.assume_released(move handle);
        }
    }
}
```

When an `errdefer` transfers a resource out (such as `errdefer NativeHandle.close(move h);`),
do **not** end with an unbranched `return helper_returning_result();`. Resolve the call
with `try` or `match` and return `Result.Ok(...)` or `Result.Err(...)` explicitly:

```zeo
fn prepare_pair(fail_second: bool) -> Result<(NativeHandle, NativeHandle), i32> {
    const first = try NativeHandle.open(1);
    errdefer NativeHandle.close(move first);
    const second_id: i32 = if fail_second { 0 } else { 2 };
    const second = try NativeHandle.open(second_id);
    return Result.Ok((move first, move second));
}
```

## 2. Explicit allocators and immediate `defer`

Pair every allocator and buffer with `defer` on the next line so early returns never leak
or fail compilation:

```zeo
var storage: [u8; 256] = [0; 256];
var alloc = std.mem.fixed(&mut storage);
defer std.mem.end(move alloc);

var buf = try std.mem.allocate(&mut alloc, 128, 0);
defer std.mem.release(move buf);
```

- Use `std.mem.fixed(&mut array)` for fixed stack buffers (one active allocation per
  fixed allocator until `release`).
- Use `std.mem.heap()` + `std.mem.allocate_heap(&heap, len, 0)` when sizes are dynamic
  or multiple simultaneous buffers are needed.
- Prefer fallible `allocate` / `allocate_heap` / `std.storage.heap` + `try` whenever size
  comes from runtime data; reserve `*_or_panic` only for fixed compile-time sizes.

## 3. Eliminate unnecessary temp copies and byte loops

**Before (allocating and byte-copying read-only input):**

```zeo
var tmp = std.mem.allocate_heap_or_panic(&pheap, plen, 0);
defer std.mem.release(move tmp);
{
    var s = std.mem.slice_mut(&mut tmp);
    var i: usize = 0;
    while i < plen {
        s[i] = path[i];
        i += 1;
    }
}
unsafe { rc = c_inspect(std.mem.raw(&mut tmp), plen); }
```

**After (zero-copy `raw_slice` when C only reads, `std.mem.copy` for slices):**

```zeo
// SAFETY: `c_inspect` reads `plen` bytes synchronously during this call without retaining the pointer.
unsafe {
    rc = c_inspect(std.mem.raw_slice(path), std.mem.len(path));
}
```

When copying between Zeo slices, use `std.mem.copy(dst_slice_mut, src_slice)` (which
handles overlap like `memmove`) instead of hand-written `while` copy loops. When copying
to a fixed array, prefer `for i in 0..n { out[i] = src[i]; }`.

## 4. Scoping mutable slice borrows

`std.mem.slice_mut(&mut buf)` holds an exclusive borrow of `buf` for as long as the
resulting `SliceMut` stays in use. End that borrow with an inner `{ ... }` block before
reading `std.mem.slice(&buf)` or calling `std.mem.raw(&mut buf)`:

```zeo
{
    var dst = std.mem.slice_mut(&mut buf);
    std.mem.copy(move dst, src);
}
const ro = std.mem.slice(&buf);
```

Note on helpers taking `dst: &mut Buffer`: if a built-in reports `[E0302]` (`exclusive
reference transfer requires explicit move or reborrow`), write `std.mem.slice_mut(&mut *dst)`.

## 5. `Text`, `OwnedString`, and `CString`

- `"..."` literals produce `Text<'static>`; `b"..."` produces `Slice<'static>`.
- `std.text.validate(bytes)` produces a zero-copy borrowed `Text` view (`Result<Text, TextError>`).
  Validate slices before passing paths/keys to `std.os.*`, `std.fs.*`, or `std.env.*`.
- When C specifically requires a NUL-terminated string (`const char *`) and zero
  embedded NULs, allocate a `CString` explicitly into caller storage using
  `try std.text.c_string(&mut alloc, text)` with `defer std.text.release(move cstr)`
  and read its pointer via `std.text.c_ptr(&cstr)` inside `unsafe` while `cstr` lives.

## 6. Typed containers: `VectorStorage<T>` and `OwnerRegion<T>`

- Prefer `VectorStorage<T>` (`std.storage.fixed(&mut slots)` or `std.storage.heap(T, &heap, cap)`)
  over untyped byte buffers plus raw pointer casts when managing arrays of structs or
  resource owners. Clear, pop, or release every stored element before `std.storage.end`.
- Use `Arena` / `Region` for scoped bump-allocated byte slices, and `OwnerArena<T>` /
  `OwnerRegion<T>` (`std.region.reserve_owner`, `place`, `borrow`, `take`, `cancel`)
  for fixed-slot heterogeneous/dynamic resource lifetimes.
