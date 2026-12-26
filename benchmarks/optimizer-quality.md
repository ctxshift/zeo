# Compare Clang, wasm-opt and Node WebAssembly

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
`benchmarks/optimizer_quality.ts` with Node. Each run gets a fresh directory under
`build/optimizer`. Use `--output DIRECTORY` to choose a new directory explicitly.

### What each row measures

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
level explicitly so the speed comparison can use `-O3`; Zeo's regular Wasm
C-backend shipping profile selects `-Oz`.

The [integer kernel](fixtures/optimizer-loop.zeo) runs one million dependent
iterations inside a single call, with unsigned comparisons, branches and
wrapping addition. Each path warms up, then takes turns running the same input
in a rotating order. Every timed call must match the JavaScript reference
checksum. The native driver times a direct C call with a monotonic clock.
Node times each Wasm call with `process.hrtime.bigint()`. The report gives
nanoseconds per loop iteration. Compilation, process startup, instantiation
and optimization happen outside the timed region.

`report.json` includes raw samples, medians, module and compiler identities,
tool versions, and artifact sizes. For Wasm it also reports the code-section
payload in bytes so metadata does not obscure differences. Wasm code-section
size describes portable bytecode. The native executable size includes its
platform container, timing driver and runtime support. The generated C, all
four Wasm modules and the native executable remain available for inspection.

Use this as a quick code-generation check. It exercises one scalar kernel.
Drawing conclusions about a full VM or server workload requires representative
dispatch, memory accesses, and calls across its C/C++ interface.

### Historical Wasmtime measurements

Median warm nanoseconds per guest loop iteration over 20 samples per row.
The two hosts ran sequentially on the same machine, after the compiler suites
finished. Lower values indicate faster execution.

| Pipeline | Windows speed | Windows size | WSL2 speed | WSL2 size |
| --- | ---: | ---: | ---: | ---: |
| Native Clang | 0.992 | 0.779 | 0.988 | 0.843 |
| Clang Wasm | 1.576 | 1.004 | 1.104 | 0.962 |
| Clang Wasm + wasm-opt | 1.552 | 1.049 | 1.628 | 1.011 |
| Direct Wasm | 0.723 | 0.709 | 0.620 | 0.614 |
| Direct Wasm + wasm-opt | 0.795 | 0.699 | 0.631 | 0.618 |

On both hosts Binaryen reduced the direct module's code section from 81 to 68
bytes and the entire module from 130 to 114 bytes. It delivered no consistent
runtime improvement on this kernel. Windows used native Clang 23.1.2 and
Binaryen 125. Ubuntu under WSL2 used native Clang 14.0.0 and Binaryen 130.
Both used SDK Clang 23.1 builds for Wasm and Wasmtime 51.0.0.
