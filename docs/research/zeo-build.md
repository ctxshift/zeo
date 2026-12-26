---
status: proposed
---

# Reuse native and Wasm build tools across frontends

Extract the reusable parts of Zeo's C and WebAssembly build pipelines into
`zeo-build`. Zeo would depend on this package for its default C backend and
its direct Wasm backend. Another language could depend on `zeo-build` alone,
bring its own frontend and runtime, and use the same build tasks and tools.
The prototype in the Rust reference uses the local crate [zeo-build](../../tools/zeo-build).
Zeo's mixed direct-Wasm backend delegates C/C++ compilation, incremental object
reuse and module linking to it, while native host builds also consume
`zeo_build::parallel` (bounded worker pools), `zeo_build::native`
(Clang/`clang-cl`/GCC driver detection, `lld-link`/`lld`/`mold` linker probing,
include search-root probing, and Make depfile path normalization), and
`zeo_build::link_input` (streaming object/archive/bitcode magic validation,
SHA-256 hashing, and Windows read-shared locking). A caller can also select a Binaryen optimizer
to run before publishing the linked module. Zeo's host cache orchestration and
frontend object emission still live in the compiler.

## Using the first SDK

Call `zeo_build::build_wasm` with the bytes of a relocatable wasm32 object,
a list of freestanding C/C++ translation units, a destination, and a
`WasmBuild` describing the compiler receipt, linker, cache, optimization
settings and optional `wasm-opt`. The frontend supplies symbols and relocations
and reserves a destination distinct from its inputs. Supply absolute source
paths and a fingerprint of the package-local include candidate paths. The SDK
uses this fingerprint to detect changes in include resolution and separately
hashes the contents of the headers Clang selected. Use a fresh cache if
external include search paths change.

The [independent frontend](../../tools/zeo-build/tests/independent_frontend.rs)
compiles a single checksum expression and emits a data relocation for its byte
literal. It links a C++ checksum through the C ABI and executes the result.
To run the integration test, set `WASM_CLANG` to the absolute SDK Clang path
with `wasm-ld` alongside it. Set `WASM_OPT` to an absolute Binaryen executable
to exercise optional optimization as well.

```sh
cargo test --locked -p zeo-build --test independent_frontend -- --ignored
```

## Package boundary

| Responsibility | Proposed owner |
| --- | --- |
| Parsing, type checking, ownership rules, runtime requirements, and lowering language constructs to C or Wasm operations | Each language frontend |
| Compiling generated C, selecting the target toolchain, and linking native artifacts | `zeo-build` |
| Encoding Wasm objects, symbols, and relocations, linking modules, and optionally running Binaryen's `wasm-opt` | `zeo-build` |
| Compiling and caching target-compatible C/C++ objects, tracking headers and build flags, and linking through a documented C ABI | `zeo-build` |
| Mapping source-language types and lifetimes to that ABI, including ownership of buffers and handles exposed by C++ wrappers | Each language frontend |

Expose reusable build operations through an SDK and command-line tasks so a
frontend written in another language can drive the same tools. Inputs should
describe compilation units, target, exports, and foreign dependencies without
requiring Zeo syntax, a Zeo package manifest, or the Zeo standard library.
The C path produces native artifacts directly. The Wasm path produces a
portable module. Ahead-of-time native execution of that module is a possible
downstream consumer with its own runtime and host-import requirements.

The [runtime capabilities proposal](runtime-capabilities.md) describes how
operators could restrict host access for the entire linked Wasm program.

## How to prove reuse

Use Zeo and a small independent frontend to build the same example on Windows
and Linux (including WSL2), with macOS as a later host. Have each frontend pass
a byte buffer to a C++ checksum function through a C wrapper. Check the result
in the native C build and the Wasm build, including after optional optimization.
Change only frontend code and verify that the Wasm build reuses the foreign
objects without invoking Clang. Then change an included header and verify that
the affected object rebuilds and the checksum changes.

The [direct Wasm spike](../architecture/toolchain-internals.md#experimental-direct-wasm-backend)
demonstrates scalar interop, relocations for Zeo byte literals, and foreign-object
reuse. The independent frontend exercises the same linker using its own literal
and C++ checksum call.
