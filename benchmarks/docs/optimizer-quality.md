# Clang, Binaryen and Wasm backend benchmark

From the repository root, run the speed and size profiles:

```sh
mise run bench:optimizer
mise run bench:optimizer -- --goal size
```

Install Node 25, Clang with a native linker, Wasm-capable Clang with `wasm-ld`, and
Binaryen's `wasm-opt`. Use `--clang PATH`, `--wasm-clang PATH`, or
`--wasm-opt PATH` when the toolchains are installed separately, or set
`CLANG`, `WASM_CLANG`, and `WASM_OPT` once in your shell. By default
the runner tries the same Clang for both targets. The task builds Zeo and runs
`benchmarks/src/interop/optimizer_quality.ts` with Node. Each run gets a fresh directory under
`build/optimizer`. Use `--output DIRECTORY` to choose a new directory explicitly.

## Optimization paths

| Row | Path from the same Zeo source |
| --- | --- |
| `native` | Zeo emits C, then host Clang compiles the kernel and timing driver into a native executable |
| `llvm` | Wasm-targeting Clang compiles the emitted C into a freestanding Wasm module |
| `llvm+opt` | Binaryen optimizes the linked Clang module |
| `direct` | Zeo emits a freestanding Wasm module directly |
| `direct+opt` | Binaryen optimizes the linked direct module |

All four Wasm rows run in the benchmark process with Node's built-in
WebAssembly runtime. The speed goal selects `-O3` for Clang and Binaryen.
The size goal selects `-Oz`. Zeo uses the shipping
profile and runtime checks for both source paths. The harness sets Clang's
level explicitly so the speed comparison can use `-O3`. Zeo's regular Wasm
C-backend shipping profile selects `-Oz`.

The [integer kernel](../fixtures/optimizer-loop.zeo) runs one million dependent
iterations inside a single call, with unsigned comparisons, branches and
wrapping addition. Each path warms up, then takes turns running the same input
in a rotating order. Every timed call must match the JavaScript reference
checksum. The native driver times a direct C call with a monotonic clock.
Node times each Wasm call with `process.hrtime.bigint()`. The report gives
nanoseconds per loop iteration. Compilation, process startup, instantiation
and optimization happen outside the timed region.

`report.json` includes raw samples, medians, module and compiler identities,
tool versions, and artifact sizes. For Wasm it also reports the code-section
payload in bytes to compare code size independently of metadata. Wasm code-section
size describes portable bytecode. The native executable size includes its
platform container, timing driver and runtime support. The generated C, all
four Wasm modules and the native executable remain available for inspection.

Use this as a quick code-generation check. It exercises one scalar kernel.
Drawing conclusions about a full VM or server workload requires representative
dispatch, memory accesses, and calls across its C/C++ interface.

See the [historical Wasmtime measurements](../evidence/observations/optimizer-quality.md).

## Direct Wasm fixtures

Install the pinned Wasm SDK for the C backend and run:

```sh
mise run bench -- --direct-wasm --output build/direct-wasm-report --notes "Describe host load"
```

The Rust reference builds [a scalar host call](../../tests/fixtures/direct_wasm_scalar.zeo)
and [a borrowed byte scan](../../tests/fixtures/direct_wasm_scan.zeo) as freestanding
Wasm32 shared libraries with both backends. Five fresh builds per fixture and
backend use shipping and runtime checks. Backend order alternates. The direct
backend points to deliberately absent C and Wasm tools to verify SDK independence.
Build time includes compiler startup.

Each Node worker instantiates its module, warms up for one million calls and
times one million calls including the checksum assertion. The scalar times
include the callback to JavaScript. The scan checks offsets including a missing
byte. The worker oracle has a 300-second default deadline, set by `--timeout`.
The report retains build time, module bytes and time per call. These small
fixtures primarily measure fixed build costs. See the
[historical spike measurements](../../docs/architecture/toolchain-internals.md#spike-measurements).
