# Goal for the zeo-build SDK

Extract the reusable parts of Zeo's C and WebAssembly build pipelines into
`zeo-build`. Zeo would depend on this package for its default C backend and
its direct Wasm backend. Another language could depend on `zeo-build` alone,
bring its own frontend and runtime, and use the same build tasks and tools.
This is a design goal. The existing implementation lives in the Zeo compiler.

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

The [direct Wasm spike](toolchain-internals.md#experimental-direct-wasm-backend)
already demonstrates scalar interop and foreign-object reuse. Passing a
frontend-emitted literal buffer exercises the data relocations still missing
from the mixed build.
