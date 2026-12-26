# Text and owned strings

`Text` is an immutable borrowed view of validated UTF-8 bytes. It stores a pointer
and byte length, without allocation or a terminator. Validation follows the
[Unicode well-formed UTF-8 byte ranges](https://www.unicode.org/versions/Unicode16.0.0/core-spec/chapter-3/):
overlong encodings, surrogates, truncated sequences, and values above U+10FFFF
are rejected. Empty input and embedded zero bytes are valid text.

## Operations

| Operation | Result and behavior |
| --- | --- |
| `std.text.validate(bytes)` | `Result<Text, TextError>`; accepts an immutable `Slice` or shared `&[u8; N]`, scans without copying |
| `std.text.bytes(value)` | Immutable `Slice` of the validated bytes |
| `std.text.len(value)` | `usize` byte length |
| `std.text.is_ascii(value)` | True when every byte is below 128, including for empty text |
| `std.text.starts_with(value, prefix)`, `std.text.ends_with(value, suffix)` | Exact UTF-8 prefix or suffix comparison. Empty prefixes and suffixes match |
| `std.text.find(value, needle)` | First matching `Text` as an `Option<usize>` byte offset. An empty needle matches at zero |
| `std.text.find_byte(value, byte)` | First occurrence of a `u8` as an `Option<usize>` byte offset |
| `std.text.copy(&mut allocator, value)` | `Result<OwnedString, TextError>`; copies into explicitly supplied `FixedAllocator` storage |
| `std.text.view(&owner)` | Borrows an `OwnedString` as `Text` |
| `std.text.c_string(&mut allocator, value)` | `Result<CString, TextError>`; copies text and appends one zero byte |
| `intrinsic.text.copy_heap(&heap, value)` | `Result<OwnedString, TextError>`; copies text using a shared `HeapAllocator` |
| `intrinsic.text.c_string_heap(&heap, value)` | `Result<CString, TextError>`; copies text using a shared `HeapAllocator` and appends one zero byte |
| `intrinsic.text.c_string_into(&mut dst, value)` | `Result<Slice, TextError>` with the terminated bytes in the supplied byte array or `SliceMut` |
| `intrinsic.text.c_string_small(N, &heap, value)` | `Result<SmallCString<N>, TextError>` with up to `N` bytes inline, including the terminator |
| `std.text.c_bytes(&owner)` | Borrows a `CString` as an immutable `Slice`, including its terminator |
| `std.text.c_ptr(&owner)` | Exposes a `CString`'s data as `RawPointer` |
| `std.text.release(move owner)` | Consumes an `OwnedString` or `CString`, releasing its allocator reservation |

The same search operations are available through `core.text`. They borrow their
inputs without allocating. A `find` match begins on a UTF-8 scalar boundary.
A `find_byte` match can point inside a multibyte scalar when searching for a
continuation byte, such as `0xA9` in the UTF-8 encoding of U+00E9.

`std.mem.subslice(value, start, length)` forms an immutable borrowed `Slice` from
another immutable `Slice`. `start` and `length` are byte counts; the operation
checks that the requested range is within the source even when runtime checks
are off, and panics on an invalid range. The result retains the source storage
borrow. To form a smaller `Text`, validate the resulting bytes with
`std.text.validate`; a range that starts or ends inside a multibyte scalar fails
UTF-8 validation rather than becoming malformed Text.

`std.mem.subslice_mut(value, start, length)` forms a mutable checked slice with the
same bounds rule. `std.mem.copy(destination, source)` copies all source bytes into
a `SliceMut`, panicking if the destination is too small. It handles overlapping
slices like `memmove` and performs the copy without a Zeo byte loop.
`unsafe { std.mem.raw_slice(source) }` exposes an immutable slice's address to a C
boundary. The caller must keep the slice's owner alive until native code stops
using that address and must not write through the resulting pointer.

`TextError` has `InvalidUtf8`, `EmbeddedZero`, and `OutOfMemory` variants.
Validation can return `InvalidUtf8`. Copying can return `OutOfMemory`. C-string
conversion first rejects embedded zero with `EmbeddedZero`, then checks capacity
for the bytes plus terminator. Failures leave allocator reservations unchanged.
Arbitrary binary data stays in byte arrays and slices; it need not be text.

With `c_string_into`, the result borrows the destination as a shared slice.
Its length includes the terminator, so even empty text needs one byte.
If the text contains a zero byte or the destination is too small, the entire
destination stays unchanged. On success, bytes after the terminator stay
unchanged. No allocator or release is required.

## Ownership and lifetimes

`Text` copies its view, keeping the backing storage shared and alive until the
last use. The compiler rejects mutation, release, and escapes that invalidate
that borrow. `Text<'a>` can express a function's borrowed lifetime contract.

`"text"` constructs a validated `Text` view of immutable source bytes. It does
not allocate or append a terminator. Its backing bytes live for the program's
duration, so a function returning a literal may declare `Text<'static>`.
`b"bytes"` constructs an immutable `Slice` with the same storage lifetime.
Both support escaped quote, backslash, newline, carriage return, tab, zero,
and `\xNN`; text also supports `\u{...}` Unicode scalar escapes. Raw non-ASCII
text is valid UTF-8; byte literals require raw ASCII or escapes. Malformed
escapes and text that decodes to invalid UTF-8 are compile-time errors. A
borrow from local storage cannot satisfy `Text<'static>`. Declaring a `static`
variable of borrowed `Text` remains outside the current static-storage model.

`OwnedString` and `CString` are non-copy resource owners. Each retains its
allocator dependency, and each must be explicitly released, transferred, or
leaked according to the ordinary resource rules. `OwnedString<'a>` and
`CString<'a>` describe that allocator dependency at function boundaries. A copy
does not retain a dependency on its source text. The fixed allocator supports
one outstanding allocation and never falls back to a heap.
A heap allocator can have multiple live string owners at once. Use
`intrinsic.text.release(move owner)` to free each allocation before ending the
allocator.

`SmallCString<'a, N>` is a non-copy owner with an explicit byte capacity
`N >= 1`. Omit the lifetime as `SmallCString<N>` when it can be elided.
`c_string_small(N, &heap, value)` accepts a compile-time `usize` capacity.
Use `c_string_small(&heap, value)` when the surrounding expression has the
expected type `Result<SmallCString<N>, TextError>`. The heap allocator is
borrowed for the owner's lifetime. The conversion allocates from the heap
only when the text and its terminator exceed the inline capacity.

Use `intrinsic.text.c_bytes(&owner)` or `intrinsic.text.c_ptr(&owner)` on a
`SmallCString` and `intrinsic.text.release(move owner)` on both inline and
heap-backed owners. Request the pointer after moving the owner into its final
binding and keep that binding in place while foreign code uses the pointer.

An empty owned string reserves zero bytes and still requires release. An empty
C string needs one byte for its terminator. Releasing the owner permits allocator
reuse; `std.mem.end(move allocator)` ends the allocator after owners and views end.
Read [`examples/text.zeo`](../../examples/text.zeo) for a complete executable example.

Raw pointers carry no checked lifetime. Code using `std.text.c_ptr` must keep the
owner alive throughout every raw read or foreign call, and must not mutate or
free its bytes through that pointer. A foreign callee must not retain the pointer
beyond the owner's lifetime. Raw dereference and foreign calls require `unsafe`;
conversion to a pointer alone does not relax these contracts.

## Cost and current limits

Validation is linear in input bytes. Copying is linear and allocates only from
the supplied storage; C-string conversion additionally scans for embedded zero.
Views, lengths, and release take constant time. There is no implicit validation,
allocation, Unicode normalization, or destructor insertion.

Explicit validation, capacity failures, and C-string zero checks remain active
with `--runtime-checks off`. Only implicit safety checks, such as slice bounds,
follow that build setting.

Character or grapheme indexing, normalization, resizing, and text editing are
not implemented yet. Byte length is neither character count nor display width.
