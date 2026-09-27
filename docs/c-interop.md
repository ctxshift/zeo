# Reviewed C boundaries

## Selected C header imports

For a host package, select declarations from a header without copying their
signatures into Zeo:

```toml
[c]
include-dirs = ["src/vendor/xxhash"]
```

```zeo
c import hash from "xxhash.h" { XXH32; XXH64; }
```

`c import` requires libclang when checking or building that package. It uses
the package's `c.include-dirs` and optional `c.defines` to inspect the header;
the native build still needs the C source or link input in the manifest.
An unresolved C symbol at `zeo build` points back to the Zeo declaration or
import selection. Set `ZEO_NATIVE_LINK_VERBOSE=1` to see the full linker output.
Imported functions link to their original C symbols and require `unsafe` at
each call. Selected integer macros use `macro NAME;`; enum constants may be
selected by name. Scalar, pointer, and scalar typedef parameters are supported.
Unsupported declarations, including variadic functions and records passed by
value, need a reviewed handwritten binding. The editor shows names and source
locations from the selected header.

Zeo calls C through explicit declarations. Importing a signature does not prove
that C obeys it: every call requires an `unsafe` block with a reviewed contract.
A normal Zeo wrapper exposes checked references and performs the raw conversion
inside that boundary.

```zeo
extern C fn fill_byte(bytes: RawPointer, count: usize) -> void;

fn fill(buffer: &mut Buffer) -> void {
    const view = mem.slice(&*buffer);
    if mem.len(view) == 0 { return; }
    // C writes one byte synchronously,
    // retains no pointer, starts no thread, and never unwinds across this call.
    unsafe { fill_byte(mem.raw(&mut *buffer), 1); }
}
```

The wrapper validates the buffer length before calling C. Pointer validity, size, initialization,
alignment, aliasing, retention, and thread access are the wrapper author's
responsibility. Checked borrowing governs the Zeo side; the compiler cannot
inspect arbitrary foreign implementations. `unsafe` does not disable arithmetic
or bounds checks. Foreign calls are unavailable during compile-time evaluation.

## Declarations and representation

```zeo
repr(C) struct Pair { pub first: u8, pub second: i32 }
repr(C, packed) struct Packet { pub tag: u8, pub value: i32 }
repr(C, align(16)) struct Aligned { pub value: i32 }

extern C fn transform(value: Pair) -> Pair;
export C fn increment(value: i32) -> i32 { return value + 1; }
```

The C symbol is the declared function name. Foreign declarations end in a
semicolon; exports have a checked Zeo body. Generic and file-private boundary
functions, duplicate C symbols across modules, `main`, compiler-prefixed names,
and reserved C identifiers are rejected. Native Zeo function names remain
compiler-controlled.

Supported ABI values are `bool`, `f32`, `f64`, signed/unsigned integers of
8/16/32/64 bits, `usize`/`isize`, `RawPointer`, scalar `Callback` types, and
nonempty `repr(C)` records recursively containing these values. `void` is a
result only. Native records, checked references/slices, resource owners, enums,
arrays, arbitrary-width integers, and variadic calls are outside this boundary.
Use C wrapper functions for unsupported representations.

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
extern C fn invoke(callback: Callback<i32, i32>, value: i32) -> i32;
export C fn increment(value: i32) -> i32 { return value + 1; }

fn answer() -> i32 {
    // Contract: invoke calls this scalar callback synchronously on this thread.
    unsafe { return invoke(ffi.callback(increment), 41); }
}
```

`Callback<ParameterTypes..., ResultType>` is a concrete C function pointer.
`Callback<i32>` takes no parameters and returns `i32`.
`ffi.callback` accepts an `export C` function with scalar parameters and a
scalar or void result. It allocates nothing and captures no local state.
Callback environments, raw pointer callback arguments, and callbacks imported
from C are not supported yet.

The reviewed contract specifies callback retention, invocation thread,
reentrancy, and the lifetime of the containing executable/shared library. C must
not call into an unloaded image. C++ exceptions must be translated before
crossing into Zeo; Zeo panic terminates without unwinding through C.

## ABI evidence

`tests/interop.rs` compiles Zeo-generated C and an independently written C
translation unit. It checks record sizes, alignment, field offsets, record
arguments/results, packed array field access, a borrowed raw-byte wrapper, and
a round trip from Zeo through C into a Zeo callback. The fixture exits with 42
with optimization enabled and disabled. Linux sanitizer runs also check
unaligned packed access. Negative fixtures reject unsupported representations,
safe foreign calls, packed field references, and foreign compile-time calls.

Declaration compatibility with the actual foreign header remains a reviewed
contract.

## Static and shared libraries

An executable requires `fn main() -> i32`. A library requires at least one
`export C` function and emits no process entry point. Select the artifact kind
on the CLI or through a manifest target:

```sh
zeo build api.zeo -o api.lib --kind static-library
zeo build api.zeo -o api.dll --kind shared-library
zeo build app.zeo -o app.exe --link-input api.lib
```

These filenames suit Windows; use `.a`, `.so`, and an executable filename on
Linux. A Windows shared build publishes both the DLL and a sibling `.lib` import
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

`--link-input PATH` is repeatable and ordered. It accepts existing object files
(`.obj`/`.o`) and static/import libraries (`.lib`/`.a`); static-library creation
accepts objects only, leaving dependent archives to the final consumer. Inputs
are snapshotted and hashed before linking and rechecked before publishing.
Changing an archive's bytes invalidates the consuming executable even when its
filename is unchanged. Failed native builds publish no successful cache entry.
Thin archives and linker scripts are outside this explicit-input contract.
Final executable/shared links with supplied native inputs rerun conservatively:
object files can name additional linker dependencies, whose full closure is not
yet modeled. Checked code and generated object reuse remain available.

MSVC uses `lib.exe` and its DLL linker; Linux uses `AR` (default `ar`) for archives
and the C driver for shared objects. Windows exports only explicit C functions.
Linux compilation hides native symbols and marks C exports with default
visibility. Supplied native objects retain their own visibility settings.
Windows x64 MSVC and Linux x64 GCC are the validated library targets; Mach-O,
automatic runtime search-path setup, generated public headers, and a stable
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
linker supplies the C++ runtime. Zeo does not compile `.cpp` inputs, infer C++
runtime dependencies, import classes/templates, or transport exceptions.
