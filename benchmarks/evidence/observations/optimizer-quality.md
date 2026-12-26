# Compare Clang, wasm-opt and Node WebAssembly

See the [current benchmark procedure](../../docs/optimizer-quality.md).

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
