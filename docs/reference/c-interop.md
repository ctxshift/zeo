# Reviewed C boundaries

## Build a C-backed package

This host project imports one function from a C header, compiles its C source,
and tests a reviewed Zeo wrapper:

```text
package.toml
src/app/main.zeo
src/native/bytes.h
src/native/bytes.c
```

`package.toml`:

```toml
manifest-version = 1

[package]
name = "c-bytes-example"
version = "0.1.0"
source-root = "src"

[dependencies]
std = { registry = "zeo", package = "zeo-std", version = "0.2.4" }

[c]
include-dirs = ["src/native"]
sources = ["src/native/bytes.c"]

[targets.app]
kind = "executable"
root-module = "app"
```

`src/native/bytes.h`:

```c
#include <stddef.h>
#include <stdint.h>
uint32_t sum_bytes(const unsigned char *data, size_t length);
```

`src/native/bytes.c`:

```c
#include "bytes.h"

uint32_t sum_bytes(const unsigned char *data, size_t length) {
    uint32_t total = 0;
    for (size_t i = 0; i < length; ++i) total += data[i];
    return total;
}
```

`src/app/main.zeo`:

```zeo
use intrinsic;
c import bytes from "bytes.h" { sum_bytes; }

pub fn sum(input: Slice) -> u32 {
    // C reads only during the call and keeps no pointer after it returns.
    unsafe { return bytes.sum_bytes(intrinsic.mem.raw_slice(input), intrinsic.mem.len(input)); }
}

fn main() -> i32 {
    if sum(std.text.bytes("ABC")) == 198 { return 0; }
    return 1;
}

test "sums borrowed bytes" {
    try std.testing.expect(sum(std.text.bytes("ABC")) == 198);
}
```

Bare `Slice` is shorthand for `Slice<u8>` and bare `SliceMut` is shorthand for
`SliceMut<u8>`; `Slice<T>` and `SliceMut<T>` form typed borrowed slices over any
element value type `T`. `std.text.bytes` creates a byte view here. The wrapper
passes its address with `intrinsic.mem.raw_slice(input)` and its length with
`intrinsic.mem.len(input)`, keeping the borrow live through the synchronous C
call. For a C function that writes elements or bytes, use `SliceMut` (or
`SliceMut<T>`) and `intrinsic.mem.raw_slice_mut(&input)` under a reviewed write
contract.

Valid `Slice<T>`, `SliceMut<T>`, and `Text` values always carry a non-null,
element-aligned data pointer, even at length zero. Pass that pointer and length
directly to APIs that accept empty inputs. A zero-length view grants access to
zero elements.

Use `intrinsic.mem.raw_null()` and `intrinsic.mem.raw_is_null(pointer)` to
construct and test nullable `RawPointer` values in safe code. Inside an
`unsafe` block, `intrinsic.mem.raw_copy(destination, source, length)` copies
bytes between valid writable and readable ranges. The ranges may overlap.
Zero length performs no access and permits null pointers.

Inside an `unsafe` block, `intrinsic.mem.raw_ref(&value)` exposes the address of
an initialized, plain copyable value as a `RawPointer` for reads.
`intrinsic.mem.raw_ref_mut(&mut value)` permits reads and writes through that
address, including a synchronous C call with a `repr(C)` out-parameter. The
caller keeps the value alive and in place throughout foreign use, respects the
reference's mutability and aliasing rules, and ensures C writes valid values of
the Zeo type. The pointer carries no checked lifetime.

From the package directory, run `zeo fetch`, `zeo check --target app`,
`zeo test --target app`, and `zeo run --target app`. `zeo build --target app`
writes the executable under `build/`; `zeo test` writes test artifacts under
`build/tests/`. Use `zeo test --list --target app` to see the discovered test.
The same commands work on Windows x64 and WSL Ubuntu x64 with their native C
toolchains. See [Host toolchains](../architecture/toolchain-internals.md#host-toolchains) for compiler setup.
For a larger runnable C-library package with `c import`, integer macros, nested
`Database` / `Statement<'db>` linear resources, and a progress callback, see the
[SQLite C binding example](../../examples/c-sqlite/README.md). For zero-copy
`Slice` / `SliceMut` buffers and checked integer conversions at C length
boundaries, see the [LZ4 C binding example](../../examples/c-lz4/README.md). For
bidirectional C interop with `export C fn` callbacks and a thread-affine VM
resource, see the [Lua 5.4 C binding example](../../examples/c-lua/README.md). For
single-header C macro instantiation and C-allocated pixel buffers wrapped in a
linear `Image` resource and borrowed `PixelView<'img>`, see the
[stb_image C binding example](../../examples/c-stb-image/README.md). For by-value
`repr(C)` C structs (`TSNode`, `TSPoint`) and lifetime-bound `Node<'tree>` syntax
tree views, see the
[Tree-sitter C binding example](../../examples/c-tree-sitter/README.md).

In VS Code, completion after `bytes.` lists the selected declarations. Hover
shows the header's parameter names, and Ctrl+click on `sum_bytes` opens
`bytes.h`. C imports need libclang at check/build time; set `LIBCLANG_PATH`
to its installed library or directory when discovery fails. The extension's
user-level `zeo.libclangPath` setting applies to its language server.
Packages without `c import` do not load libclang.

`[c].sources` lists host C translation units in build order. Each entry is a
package-relative `.c` path under `source-root`. The native compiler and
libclang both use `include-dirs` in manifest order and apply `defines` as
macro replacements. Define names must be C identifiers and values must be
single-line strings. An empty string defines a macro with an empty replacement.

`language-standard` defaults to `"c11"` and also accepts `"c99"` and `"c17"`.
GCC and Clang compile these sources with the selected standard and without
`-pedantic-errors`. MSVC uses `/TC` with `/std:c11` for C99 and C11 or
`/std:c17` for C17.

Use `[c.windows-x64]`, `[c.windows-arm64]`, `[c.linux-x64]`,
`[c.linux-arm64]`, or `[c.macos-arm64]`
for host-specific `include-dirs`, `defines`, and `sources`. For the active host,
Zeo appends directories and sources after the base lists, skips repeated
include directories, and gives host defines precedence over the base definitions.
Source entries must be
unique across the base list, the active host list, `common-sources`, and
`native-sources`. For example, a library that needs POSIX declarations on Linux
can add this table:

```toml
[c.linux-x64]
defines = { _DEFAULT_SOURCE = "1", _POSIX_C_SOURCE = "200809L" }
```

`zeo check` checks Zeo types and header declarations but does not link native
objects. `zeo build` reports a missing C symbol at its Zeo declaration or
import selection; set `ZEO_NATIVE_LINK_VERBOSE=1` for full linker output.
Select object-like integer macros and typed pointer sentinels with
`macro NAME;` or `macro NAME as Alias;`. A numeric C object pointer becomes
`RawPointer`. A numeric C function pointer with a supported prototype becomes
the corresponding `Callback`. For example, you can pass `raw.SQLITE_TRANSIENT`
directly to SQLite's bind functions after selecting `macro SQLITE_TRANSIENT;`.
The C API defines where a sentinel may be passed. Macros that evaluate to a
symbolic object or function address, or require runtime evaluation, are rejected.
Accessing a nonzero callback sentinel requires `unsafe`. Only pass it to C
APIs that document its meaning.
Select enum constants by name. C enums map to integers with the underlying type's width and signedness
in both signatures and constants. Global `size_t` and `ptrdiff_t` typedefs map
to `usize` and `isize` when their width matches a target pointer and their
signedness matches the standard typedef. Other typedefs use their underlying
type. Variadic functions require a C wrapper.

Use `value StructName;` or `value StructName as Alias;` to import a complete
C struct by tag or typedef. A function that takes or returns a struct by value
requires an explicit selection in the same block. The generated `repr(C)`
struct has public fields in header order. Fields may contain ABI scalars,
pointers, typed callbacks, enums, nested value structs, and positive-length
fixed arrays of supported field types. Nested structs resolve from the field's
C type and use a selected alias when available. Zeo checks the size, alignment,
and field offsets reported by libclang against natural C layout, including
alignment on typedefs and array elements. Zeo rejects packed or aligned
struct attributes that libclang exposes, and any packing or alignment that
changes the layout. A layout-neutral `#pragma pack` can be
imported when libclang does not expose its packing attribute. Unions, bitfields,
unnamed fields, and flexible array members are unsupported.
Imported function parameters are positional. Zeo replaces C parameter names
that are Zeo keywords with valid names in the generated signature.

The wrapper is still a safety contract: the header cannot prove the C code
reads only the supplied bytes, retains no pointer, or uses the declared ABI.
Pointer validity, size, initialization, alignment, aliasing, retention, and
thread access are the wrapper author's responsibility. Checked borrowing
governs the Zeo side; the compiler cannot inspect arbitrary foreign code.
`unsafe` does not disable arithmetic or bounds checks. Foreign calls are
unavailable during compile-time evaluation.

For a C function that reads a NUL-terminated string synchronously, use
`intrinsic.text.c_string_into(&mut buffer, value)` with a byte array or a
`SliceMut` and pass `intrinsic.mem.raw_slice(bytes)` inside the unsafe call
site. Size the buffer for the UTF-8 bytes plus one terminator. When the input
may exceed a practical stack buffer, use
`intrinsic.text.c_string_small(N, &heap, value)`. The resulting
`SmallCString<N>` spills to the heap as needed. Pass its address with
`intrinsic.text.c_ptr(&owner)` and defer `intrinsic.text.release(move owner)`
until C has finished reading. See [Text and owned strings](../language/text.md).

## Declarations and representation

For declarations outside `c import`'s supported subset, write `extern C fn`
with the exact C ABI signature and review it against the header. Zeo cannot
verify a handwritten signature against C; a wrong but linkable signature can
cause undefined behavior. `zeo check` does not link it.

```zeo
repr(C) struct Pair { pub first: u8, pub second: i32 }
repr(C, packed) struct Packet { pub tag: u8, pub value: i32 }
repr(C, align(16)) struct Aligned { pub value: i32 }
repr(transparent) struct Port(pub u16);

extern C fn transform(value: Pair) -> Pair;
extern C fn open_port(port: Port) -> void;
export C fn increment(value: i32) -> i32 { return value + 1; }
```

The C symbol is the declared function name. Foreign declarations end in a
semicolon; exports have a checked Zeo body. Generic and file-private boundary
functions, duplicate C symbols across modules, `main`, compiler-prefixed names,
and reserved C identifiers are rejected. Native Zeo function names remain
compiler-controlled.

Supported ABI values are `bool`, `f32`, `f64`, signed/unsigned integers of
8/16/32/64 bits, `usize`/`isize`, `RawPointer`, `Callback` types (taking ABI
scalars, `RawPointer`, or `repr(transparent)` wrappers around them), `repr(transparent)`
single-field value records wrapping an ABI value, and nonempty `repr(C)` records
recursively containing these values or positive-length fixed arrays of
compatible field types. `void` is a result only. Native records without
`repr(C)` or `repr(transparent)`, checked references/slices, resource owners,
Zeo enums, standalone arrays, arbitrary-width integers, and variadic calls
are outside this boundary. Use C wrapper functions for unsupported
representations. `repr(transparent)` lowers in C directly to a `typedef` of its
single inner field type (`typedef uint16_t ...`), matching the inner C ABI layout
across function boundaries and `RawPtr<T>`.

For a C function that returns a byte pointer and length, use
`intrinsic.mem.slice_from_raw(intrinsic.mem.lease(owner), data, len)` inside an
`unsafe` block to borrow the bytes in Zeo. The owner must keep that range
initialized and readable for the borrow. An empty range may have a null input
pointer. For typed `RawPtr<T>` handles, promote at the boundary with
`intrinsic.mem.borrow_raw` / `intrinsic.mem.borrow_raw_mut` (pinned to the
current call frame for `export C fn` entry points) or `intrinsic.mem.ref_from_raw` /
`intrinsic.mem.mut_from_raw` (anchored to a `Lease<'a>` or `LeaseMut<'a>`) so
internal helpers work with ordinary checked `&T` and `&mut T` references. See
[Borrow leases](../language/memory-and-regions.md#borrow-leases).

Record fields retain their declared C names and order. Ordinary C records use
the selected C compiler's layout. `align(N)` requests at least that alignment
without reducing natural alignment; N must be a decimal power of two up to
8192, and the selected C toolchain must support it. Packing and explicit
alignment cannot be combined. Packing applies to the annotated record, not
recursively to nested records. Packed fields support value reads/writes but
cannot produce aligned checked references, including through nested projections.

Packing uses the selected compiler's `#pragma pack` facility; explicit alignment
uses C11 `_Alignas` on the first member. These are validated on the pinned x64
MSVC and GCC hosts, not yet on microcontrollers or every C compiler. See the
[MSVC packing reference](https://learn.microsoft.com/en-us/cpp/preprocessor/pack?view=msvc-170)
and [C11 alignment reference](https://learn.microsoft.com/en-us/cpp/c-language/alignment-c?view=msvc-170).

## Callbacks

```zeo
use intrinsic;
extern C fn invoke(callback: Callback<i32, i32>, value: i32) -> i32;
export C fn increment(value: i32) -> i32 { return value + 1; }

fn answer() -> i32 {
    // Contract: invoke calls this scalar callback synchronously on this thread.
    unsafe { return invoke(intrinsic.ffi.callback(increment), 41); }
}
```

`Callback<ParameterTypes..., ResultType>` is a concrete C function pointer.
`Callback<i32>` takes no parameters and returns `i32`.
`intrinsic.ffi.callback` accepts an `export C` function with scalar or `RawPointer`
parameters and a scalar, `RawPointer`, or void result. It allocates nothing and
captures no local state. A `RawPointer` passed to a callback is only valid while
the pointed-to storage remains live; an asynchronously retained callback must
not outlive its function image or any state passed through its pointers.
`c import` maps non-variadic C function pointers with compatible prototypes
to `Callback` types, including typedefs. Variadic, unprototyped, or otherwise
unsupported function pointers remain `RawPointer`, including callbacks whose
own parameters or result are function pointers. Use
`intrinsic.ffi.callback_null(Callback<RawPointer, i32>)` to construct a null
callback in safe code. The result has the exact callback type supplied and can
also initialize a static or be returned from `intrinsic.comptime.eval`. Import
named C sentinel macros to pass other documented values. Invoking a null
callback in Zeo panics. Callback environments are unsupported.

The reviewed contract specifies callback retention, invocation thread,
reentrancy, and the lifetime of the containing executable/shared library. C must
not call into an unloaded image. C++ exceptions must be translated before
crossing into Zeo; Zeo panic terminates without unwinding through C.

### Retained callbacks

A binding can encode a native retention interval in a non-copy resource.
The [retained-callback fixture](../../tests/fixtures/retained_callback/src/request/api.zeo)
returns a `Pending<'a>` containing an opaque request handle and the
`SliceMut<'a>` loaned to C. The native request has a stable heap address.
Both callback turns receive that address, so moving the Zeo ticket does
not move the native context. An empty buffer or failed registration returns
`None` without retaining storage.

`cancel(&mut pending)` requests cancellation. `finish(move pending)` drives
the fixture's event loop through the close callback, releases the native
context, and ends the borrow. The compiler rejects releasing the buffer
while a ticket still needs it, including after cancellation or the first
completion callback. The native contract guarantees serialization on one
thread, eventual close, and no access after close. A binding for a real
event loop must establish those guarantees with that library's API.

## ABI evidence

`tests/interop.rs` compiles Zeo-generated C and an independently written C
translation unit. It checks record sizes, alignment, field offsets, record
arguments/results, packed array field access, a borrowed raw-byte wrapper, and
a round trip from Zeo through C into a Zeo callback. The fixture exits with 42
with optimization enabled and disabled. Linux sanitizer runs also check
unaligned packed access. Negative fixtures reject unsupported representations,
safe foreign calls, packed field references, and foreign compile-time calls.

Handwritten declaration compatibility with the actual foreign header remains a
reviewed contract.

## Static and shared libraries

An executable requires `fn main() -> i32`. A library requires at least one
`export C` function and emits no process entry point. Select the artifact kind
on the CLI or through a manifest target:

```sh
zeo build api.zeo -o api.lib --kind static-library
zeo build api.zeo -o api.dll --kind shared-library
zeo build app.zeo -o app.exe --link-input api.lib
```

Use `.a` and `.so` on Linux or `.a` and `.dylib` on macOS. Zeo gives macOS
shared libraries an `@loader_path` install name. When linking a native consumer
against one, place the library beside the consumer for it to load at runtime.
A Windows shared build publishes both the DLL and a sibling `.lib` import
library. Keep the DLL beside its consumer or in an explicitly configured loader
location. Its basename is part of the link cache key because the import library
records that name. Debug information remains in the build cache.

```toml
[targets.api]
kind = "static-library" # or "shared-library"
root-module = "api"
```

Manifest builds use `--target api`; a contradictory `--kind` is rejected. All
three optimization profiles and the independent runtime-check setting apply.
`emit-c --kind static-library` or `shared-library` produces C for manual builds.
For a complete runnable reverse-interop package building static and shared Zeo
library targets consumed by C11 and C++17 host executables, see the
[C/C++ host embedding example](../../examples/zeo-lib-from-c/README.md).

`--link-input PATH` is repeatable and ordered. It accepts existing object files
(`.obj`/`.o`) and static/import libraries (`.lib`/`.a`); static-library creation
accepts objects only, leaving dependent archives to the final consumer. Inputs
are validated and SHA-256 hashed in a streaming pass directly at their paths
(and held read-shared on Windows when permitted across linking, or rechecked
before publishing if unlocked) without copying archives into scratch. Changing
an archive's bytes invalidates the consuming executable even when its filename
is unchanged. Failed native builds publish no successful cache entry.
On macOS arm64, Apple Clang's thin Mach-O relocatable objects and regular
static archives can be supplied when linking a native executable. Universal
Mach-O files, Mach-O executables and dynamic libraries, thin archives, and
linker scripts are outside the explicit-input contract.
Final executable/shared links with supplied native inputs rerun conservatively:
object files can name additional linker dependencies, whose full closure is not
yet modeled. Checked code and generated object reuse remain available.

MSVC uses `lib.exe` and its DLL linker; Linux uses `AR` (default `ar`) for archives
and the C driver for shared objects. Windows exports only explicit C functions.
Linux compilation hides native symbols and marks C exports with default
visibility. Supplied native objects retain their own visibility settings.
Windows x64 MSVC and Linux x64 GCC are the validated library output targets.
Automatic runtime search-path setup, generated public headers, and a stable
native Zeo ABI are outside this slice. See
[MSVC import libraries](https://learn.microsoft.com/en-us/cpp/build/reference/implib-name-import-library?view=msvc-170).

Generic specializations are shared within one checked program and emitted into
separate reusable objects. The fixture calls one specialization from two exports,
observes one specialization artifact per build, rebuilds each library, and runs
C and Zeo consumers. This does not promise one physical specialization, native
symbol identity, or shared generic state across separately linked images.

## C++ wrappers

Compile wrappers with a C++ compiler and expose `extern "C"` functions using the
same reviewed C values. Catch exceptions inside the wrapper and translate them
to a fully initialized status/value record. Zeo can then expose the result as
`Result<T, E>`. `noexcept` alone is not translation: the wrapper must catch and
handle failures before returning through the C ABI.

`tests/interop.rs` compiles such a wrapper with `CXX` (default `cl` on Windows,
`c++` on Linux), adds its object to a Zeo static library using `--link-input`, and
links a C++ executable against it. Both success and a real thrown exception pass
through the Zeo result wrapper; the executable exits with 42. The final C++
linker supplies the C++ runtime. Zeo also supports selected direct C++ header
imports and package-owned C++ sources; see the [C++ interop guide](cpp-interop.md).
Neither route lets C++ exceptions unwind through Zeo.
