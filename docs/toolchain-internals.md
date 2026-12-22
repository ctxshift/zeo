# Toolchain internals and bootstrap notes

Host compiler discovery, pinned WASI component tooling, and runtime bootstrap notes.

## Host toolchains

The repository pins Rust and helper tools in `.mise.toml` and
`rust-toolchain.toml`:

| Component | Version / Baseline | Notes |
| --- | --- | --- |
| Rust toolchain | `1.91.1` (edition 2024) | Pinned via `rust-toolchain.toml` |
| Windows C toolchain | x64 MSVC (`19.44.35222` baseline) | Auto-discovered via `vswhere` |
| Linux / WSL C toolchain | GCC (`11.4.0` baseline) or Clang | Uses `CC` or system `cc` |
| WASI target tools | `wasi-sdk`, `wasm-tools`, `wac`, `wasmtime` | Installed/checked via `zeo setup wasm` / `zeo doctor wasm` |

### C compiler discovery and selection

On Windows, `zeo` and the repository `mise` tasks discover the installed x64
MSVC `cl.exe` and SDK paths automatically without requiring a pre-initialized
Developer Command Prompt. Discovered paths are cached under
`%LOCALAPPDATA%\Zeo\toolchains\msvc-x64.json` (override the directory with
`ZEO_TOOLCHAIN_CACHE_DIR`).

To export that environment into an interactive PowerShell session:

```powershell
zeo env powershell | Invoke-Expression
```

To override the C compiler explicitly, set `CC`:

```powershell
# PowerShell
$env:CC = "clang"
```

```bash
# POSIX / WSL
CC=clang zeo build app.zeo
```

Multi-unit MSVC builds batch compilation units with `/MP` (up to 8 workers) and
response files to stay under Windows command-line length limits.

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
mise run test -- --test wasi_wit_async zeo_and_c_components_interoperate_wit_scalar_maps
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
| Linux x64 and macOS arm64 | `c04481eba27a3401d63e9d1bdbaeb00c08860ae01899688e148e6ce993501454` | `e9ed6a43ad9653368c61afce18ebf3904cf785cc37cbe073a16283a4e0f904a4` |

The inputs are from the pinned [wasi-sdk 34 release](https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-34). The [upstream startup source](https://github.com/WebAssembly/wasi-libc/blob/main/libc-bottom-half/crt/crt1-command.c) names `wasi:cli/run@0.3.0`. This is a version-only patch; it does not adapt changed interface shapes. Zeo validates the linked component against the selected exact world and runs both versions with the pinned Wasmtime host. If an SDK file differs, the build fails rather than patching an unknown object.

Remove this patch when a pinned SDK provides a tested 0.3.1 startup object.
Replace the object hashes, run the command and std consumer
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
| `float.c`, `float_env.c`, `conversion.c`, `float_conversion.c` | boundary FP setup, strict/fast float arithmetic, bit conversions, numeric casts | Boundary FP setup, strict/fast IEEE modes, and exact primitive conversion remain compiler-owned. Higher-level decimal conversion belongs in Core. |
| `memory.c`, `heap.c`, `buffer.c` | storage layout, allocation, resize, release | Allocator and pointer ABI stay native; policy and loops can use Zeo resources. |
| `utf8.zeo`, `decimal.zeo`, `text.c` | text validation, decimal parsing and owned copy | Zeo handles scalar validation and digit accumulation. Owned copies still call the allocator. |
| `atomic.c`, `cpu.c` | atomic operations and worker threads | Atomic instructions and OS thread entry/join stay native; lifecycle policy is a Zeo candidate. |

The compiler bundles the UTF-8 validator from `src/codegen/runtime/utf8.zeo`.
For units using `std.text.validate`, it checks the bundled module for the
selected target and emits its function with the caller's runtime-check setting.
The module is independent of the project's imports. Its source digest contributes
to generated-C cache identity. Standalone WIT boundary adapters use the native
validator when marshalling C strings across the component boundary.

Signed and unsigned decimal parsing share `decimal.zeo`. It validates digits
and checks overflow before multiplication. A C adapter selects the magnitude
limit and applies the sign, including the minimum signed value. The compiler
emits this helper only in units that parse integers.

Fixed allocation, arena reservation and fixed-buffer resize use the same
`capacity.zeo` predicate. It checks the offset before subtracting, so even a
maximum-width length cannot wrap the end address. On failure the allocator
publishes no pointer and advances no offset. Bulk byte initialization stays
in the native fill primitive. Resize passes the old length to preserve the
existing prefix. WIT adapters include only the release primitive they call.

The atomic runtime keeps target-specific memory ordering and instruction
selection. The CPU worker trampoline retains its C ABI function pointer and
opaque frame from thread creation through join. Publishing completion, waiting
for the native thread and closing its handle remain in the same primitive as
the platform call. Higher-level cancellation and cleanup still use the checked
task frame and the existing worker lifetime rules.

## Experimental direct Wasm backend

Build the byte-scan fixture from the repository root with a Zeo executable on
your path. This produces a core WebAssembly module using Zeo alone.

```sh
zeo build tests/fixtures/direct_wasm_scan.zeo -o build/scan.wasm --platform wasm32-freestanding --kind shared-library --backend direct-wasm
node -e "const fs=require('node:fs'); const m=new WebAssembly.Module(fs.readFileSync('build/scan.wasm')); console.log(new WebAssembly.Instance(m).exports.search(0,6,3))"
```

The command prints `4`, the first offset of the byte `b`. The C backend remains
the default. Both paths use the same parser, semantic checks and target settings.
The direct emitter starts from exported functions in the checked program, follows
direct calls and function pointers, and writes a module with the Rust `wasm-encoder` library. A fresh
module is emitted on each build. The usual frontend cache can still be reused.

The emitter supports standard 8-, 16-, 32- and 64-bit integers, raw pointers,
addressable locals, record fields, arrays, byte literals and slices. Internal
functions can pass and return records by value. Control flow includes integer
range loops, conditionals, enum matches and `try` propagation for `Option`
and `Result`, including values that carry a buffer. Freestanding heap buffers
support allocation, resize and release. The allocator grows linear memory in
pages and reuses released space within each module instance. It requires no
host allocation import. Exported C entry points can use scalar values, pointers
and callbacks. The direct backend supports freestanding shared-library targets
on both Wasm32 and Wasm64. Unsupported reachable operations fail before output
publication.

Add `--emit-object` to produce a relocatable `.o` for an external Wasm linker.
Object emission runs without a WASI SDK, Clang or `wasm-ld`, and requires a
build that selects no native sources, native assets or explicit link inputs. Link
Wasm64 objects using `wasm-ld` 18 with `-mwasm64`. These objects use a 32-bit
indirect function table. Mixed builds select the table width used by the
configured SDK.

`VectorStorage<T>` supports caller-owned slots and growable heap storage.
Pushing to a full vector returns the rejected value, and failed growth preserves
the existing elements and capacity. The descriptor and element slots use the
target's C layout, including alignment for the element stored after each slot’s
occupancy flag.

### Incremental builds with C and C++ dependencies

Declare target files in the manifest, for example
`wasi-sources = ["src/shim.c", "src/algorithm.cpp"]`. Expose C++ entry points
with `extern "C"` and declare matching scalar signatures in Zeo. With the Wasm
SDK selected by `zeo setup wasm`, build the manifest target:

```sh
zeo build --target wasm32 --backend direct-wasm --explain
```

On the first build, Clang compiles the foreign files individually. Zeo emits a
relocatable Wasm object directly from the checked program, and `wasm-ld` links
the objects into one module. Editing an existing Zeo function repeats Zeo code
generation and linking. If every foreign object passes its cache checks, the
build can succeed even with the selected Clang executable unavailable. Keep the
toolchain receipt, linker, foreign sources, headers and build cache in place.
Changes to a source or one of its tracked headers require Clang again.
Adding or removing a package file also invalidates the package's foreign
objects because a new local header can change include resolution.
The spike assumes a stable SDK and package-local include search paths. If a new
header outside the package changes a conditional include or shadows a previously
selected header, use a fresh cache directory.

The mixed backend supports freestanding C17 and C++20 through the scalar C ABI.
The linker resolves references to Zeo byte literals in a read-only data segment.
Reachable integer and boolean statics with literal initializers occupy a separate
writable segment. Each Wasm instance starts with its own copy.
A reachable Zeo `extern C` declaration without an object definition becomes
a host function import. Undefined dependencies introduced solely by a C or C++
translation unit fail the link unless explicitly marked for host import there.

Internally, a slice packs its address and length into a private 64-bit value.
An optional index uses the low word for the payload and the high word for the
tag. Exported functions expose scalar values, and imported functions use the
`env` module. Both backends export linear memory. The SDK linker also exports
`__stack_pointer`. Programs that need direct Zeo stack frames reserve an 8 MiB
downward-growing stack before static data. Mixed builds share the linker's
stack pointer with C/C++. The scalar-only fixtures use Wasm locals.
Explicit subslice checks apply to every profile. Indexed byte loads also check
the slice length when runtime checks are enabled.

The integration tests validate and instantiate real modules using the Wasmi
interpreter. They exercise the direct builder with an empty tool search path and
a missing SDK directory, then check the C reference when its SDK is available.
The scan covers every subslice of a six-byte input, including empty slices, a
zero byte, a high-bit byte, and a missing key.

### Verify the Typhon embedding target

With a sibling `typhon-zeo` checkout, its locked packages installed, the Wasm
SDK configured, and Node on the path, run these commands from the Zeo root.
Use the Zeo executable built from the checkout under test for both builds.

```sh
zeo build ../typhon-zeo/package.toml --locked --target wasm32 --profile shipping --backend c -o build/typhon-c.wasm
zeo build ../typhon-zeo/package.toml --locked --target wasm32 --profile shipping --backend direct-wasm -o build/typhon-direct.wasm
node scripts/dev.ts verify typhon-wasm build/typhon-c.wasm build/typhon-direct.wasm
```

The check compares the Typhon exports and host imports and calls the public term, scheduler,
messaging, trust and garbage collection functions. The collector must update a
live root, copy the referenced cons cell and report the dead words. The target
supplies its clock through `env.typhon_host_monotonic_ns`. These calls exercise
the embedding ABI. Measuring bytecode execution requires a Typhon workload
entry point and a separate timing harness.

Typhon revision `56cc511` also exposes a `wasm32-fib` target. Its direct module
executed the original `bench_fib.beam` under Wasmtime 51 with Cranelift,
returning 46368 for Fibonacci(24) and −1 for truncated input. A local workload
target using the same VM loaded the original `estone_lists.beam`, dispatched
`estone_lists:run/0` and returned 0. The harness rejected invalid BEAM magic
and checked the result after every VM reset. A host that also runs Clang-built
modules should set `__stack_pointer` only when the module exports it.

### Typhon HTTP reactor spike

The canonical Elixir HTTP benchmark opens Typhon's TCP reactor port. The
reactor owns the listener, delivers incoming bytes to a BEAM process and
sends that process's response. To run this workload on freestanding Wasm,
the spike connected the reactor to core-module imports for open, bind,
listen, accept, receive, send, poll, close and idle wait. The wait covers
the VM's socket interests and the next guest timer deadline. The host
supplied module bytes separately when the VM requested an Elixir dependency.
The HTTP parser, route selection, response generation and scheduler ran in
the direct Wasm guest under Cranelift.

With a loopback socket adapter, the guest passed the benchmark's response
checks for 80,000 timed requests. This run used one scheduler, four client
connections and both serial and depth-16 pipelined requests. The host mapped
the guest's wildcard bind to loopback and checked the requested port.
These imports are an experimental interface. The compiler and build SDK
have no dependency on the host implementation.

An independent [WASI TCP control](../benchmarks/fixtures/wasi-tcp/README.md)
exercises the standard socket and poll interfaces on Wasmtime.
The [Typhon benchmark and replay instructions](../benchmarks/typhon-http/README.md)
exercise the full guest through either an in-process WASI component or a
separate WASI adapter process. In-process hosting uses a single Cranelift
engine and independent stores for Typhon and the trusted component. The
benchmark compares both transports using the same component binary and
offers a separate process-tree idle CPU measurement.

### Spike measurements

Run the comparison with the pinned SDK installed for the C reference.

```sh
mise run bench -- --direct-wasm --output build/direct-wasm-report --notes "Describe host load"
```

On Windows x64, five fresh-cache shipping builds per fixture gave the medians
below. Both backends used the same release Zeo executable with runtime checks
enabled. Each Node process instantiated its module, warmed it for one million
calls, then timed one million calls and checked the result. Build time includes
compiler process startup. Runtime includes the JavaScript-to-Wasm call and,
for the scalar fixture, the return call to the host.

| Fixture | Backend | Clean build | Module bytes | Time per call |
| --- | --- | ---: | ---: | ---: |
| Scalar host import | C via WASI SDK | 306.44 ms | 376 | 6.82 ns |
| Scalar host import | Direct | 40.69 ms | 80 | 6.52 ns |
| Borrowed byte scan | C via WASI SDK | 310.97 ms | 476 | 4.80 ns |
| Borrowed byte scan | Direct | 39.50 ms | 320 | 5.48 ns |

The two tiny fixtures establish SDK-independent compilation and execution.
They measure primarily fixed build costs. A broader backend decision would
need a representative multi-module program with realistic memory traffic
and independently checked arithmetic behavior.
