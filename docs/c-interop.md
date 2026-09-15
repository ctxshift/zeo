# Reviewed C boundaries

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

Use `zeo emit-c` to compile these declarations with externally supplied C
translation units. The native build driver can already call symbols available
from the selected platform's default C libraries. Declaration compatibility
with the actual foreign header remains a reviewed contract.
