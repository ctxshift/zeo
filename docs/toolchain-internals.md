# Toolchain internals and bootstrap notes

Operational records for pinned WASI component tooling and the runtime C-to-Zeo bootstrap boundary.

## Component map composition tool

The pinned WAC release rejects Component Model `map<K,V>` during composition.
Until upstream ships map support, build a patched WAC from upstream commit
`700ef6a32dddf6834ad4e6817010905fb3409be6` (2026-09-11) and
[the local patch](../scripts/wac-map.patch). The patch SHA-256 is
`11ff6f0c98c45eb2b1f4b9c2b85b55a5481e51d3ffd5c0e08dc239c9aec032af`.
It adds map parsing, type matching, remapping, and encoding; it changes no Zeo
compiler output.

From a normal Windows shell:

```powershell
git clone https://github.com/bytecodealliance/wac.git ../wac-map
git -C ../wac-map checkout 700ef6a32dddf6834ad4e6817010905fb3409be6
git -C ../wac-map apply ../zeo/scripts/wac-map.patch
cargo build --manifest-path ../wac-map/Cargo.toml --locked --release -p wac-cli
$env:ZEO_WAC = (Resolve-Path ../wac-map/target/release/wac.exe).Path
mise run test -- --test wasi_component zeo_and_c_components_interoperate_wit_scalar_maps
```

On WSL, use the same Git and Cargo commands with Unix paths and export
`ZEO_WAC=/path/to/wac-map/target/release/wac`. Use a stable Rust toolchain; a
newer nightly rejects a transitive dependency of this pinned WAC revision.
The test composes Zeo with independent C producer and consumer components,
then runs the composition under Wasmtime with its `component-model-map` feature
enabled. Other WASI 0.3.0 composition fixtures use the same WAC binary.

## WASI 0.3.1 command startup with wasi-sdk 34

wasi-sdk 34 supplies a WASI 0.3.0 command startup object. Its exported function
and component type metadata carry `0.3.0`, even when a Zeo target selects the
official 0.3.1 WIT world. The SDK release is pinned, so a 0.3.1 command build
would otherwise produce the wrong world.

For a 0.3.1 command, Zeo reads the SDK's `crt1-command.o`, checks its exact
SHA-256, changes the equal-length `0.3.0` version strings to `0.3.1`, checks
the resulting SHA-256, and writes the patched object into that build's scratch
directory. The linker uses `-nostartfiles` and that object. The installed SDK
and its receipt stay untouched. A 0.3.0 command uses the original SDK path.

| Host | SDK 34 input SHA-256 | Patched SHA-256 |
| --- | --- | --- |
| Windows x64 | `8a19f6bf568481e2d7a91caa3b80da7d912a36649db870176f12881f1dd5f420` | `bec7be94f51e1a72cb3932ccb708c5eaeb4b2a1f9a1bf0043b3dacefed5e4011` |
| Linux x64 | `c04481eba27a3401d63e9d1bdbaeb00c08860ae01899688e148e6ce993501454` | `e9ed6a43ad9653368c61afce18ebf3904cf785cc37cbe073a16283a4e0f904a4` |

The inputs are from the pinned [wasi-sdk 34 release](https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-34). The [upstream startup source](https://github.com/WebAssembly/wasi-libc/blob/main/libc-bottom-half/crt/crt1-command.c) names `wasi:cli/run@0.3.0`. This is a version-only patch; it does not adapt changed interface shapes. Zeo validates the linked component against the selected exact world and runs both versions with the pinned Wasmtime host. If an SDK file differs, the build fails rather than patching an unknown object.

Remove this patch when a pinned SDK provides a tested 0.3.1 startup object.
Replace the object hashes, run the Windows and Linux command and std consumer
tests, and retain 0.3.0 as an explicit compatibility world.

## Zeo runtime bootstrap boundary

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
