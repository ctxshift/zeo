# Zeo runtime bootstrap boundary

The compiler emits C and includes runtime helpers only for features used by a
translation unit. Portable helpers can instead live in Zeo source packages:
the package loader adds their source files to the checked program and to the
source-manifest cache identity. A generated-C directory for a package includes
those helpers as ordinary functions. The two-host bootstrap fixture compiles
an ASCII byte validator from a separate Zeo module, checks that the C UTF-8
validator is absent, and confirms that editing the Zeo helper changes the next
build's result. It uses integer operations and array indexing, so it does not
call the helper it is meant to stand in for.

| Runtime sources | Needed by | Boundary |
| --- | --- | --- |
| `integer.c`, `wide_integer.c` | checked and wide integer operators | Primitive arithmetic and traps; Zeo algorithms may call them. |
| `float.c`, `conversion.c`, `float_conversion.c` | strict floating arithmetic, bit conversions, numeric casts | Strict FP environment and exact primitive conversion remain compiler-owned. Higher-level decimal conversion belongs in Core. |
| `memory.c`, `heap.c`, `buffer.c` | storage layout, allocation, resize, release | Allocator and pointer ABI stay native; policy and loops can use Zeo resources. |
| `utf8.c`, `text.c` | text validation and copy | Portable iteration, validation, and copy policy are Zeo candidates once their public entry points use package source. Allocation still reaches the memory primitive. |
| `atomic.c`, `cpu.c` | atomic operations and worker threads | Atomic instructions and OS thread entry/join stay native; lifecycle policy is a Zeo candidate. |

Today the `std.text` and `std.mem` intrinsics still lower directly to these C
helpers. Replacing one requires changing that intrinsic's implementation and
verifying its call graph does not reach itself. Bundled Zeo helper source must
be an explicit input to the compiler cache and generated-C snapshots; ordinary
package modules already meet that condition. Keeping primitive C functions
available during migration avoids a cycle through the operation being replaced.
