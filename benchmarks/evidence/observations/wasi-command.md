# WASI command comparison

See the [current benchmark procedure](../../docs/wasi-command.md).

## 0.3.1 command results

On 2026-09-26, release Zeo and the equivalent C program produced these medians
on Windows x64 and WSL Linux x64 (`/mnt/c` NTFS). Times are seconds except
startup (milliseconds); sizes are bytes and peak memory is KiB.

| Host/profile | Zeo cold / unchanged / edit | C cold / rebuild / edit | Zeo / C size | Zeo / C startup | Zeo / C peak |
| --- | --- | --- | ---: | ---: | ---: |
| Windows iteration | 3.401 / 0.322 / 3.154 | 0.333 / 0.320 / 0.336 | 801,575 / 276,774 | 31.6 / 29.3 | 14,616 / 14,444 |
| Windows shipping | 3.003 / 0.309 / 2.859 | 0.343 / 0.315 / 0.329 | 522,807 / 276,774 | 29.9 / 30.3 | 14,604 / 14,476 |
| WSL iteration | 5.597 / 1.580 / 5.756 | 0.344 / 0.332 / 0.340 | 801,301 / 277,639 | 15.4 / 10.1 | 19,220 / 19,328 |
| WSL shipping | 3.971 / 1.569 / 3.999 | 0.333 / 0.344 / 0.333 | 525,124 / 277,639 | 12.6 / 9.7 | 19,328 / 19,200 |

Raw Windows (`e140a884a778`) and WSL (`914e0ff22303`)
reports preserve all samples and hashes. These are single-machine medians, not
confidence intervals; host startup and memory include the Wasmtime runtime.

## Earlier 0.3.0 command results

The September 26, 2026 baseline used three independent build samples and five
new Wasmtime processes per sample. Values below are medians. Windows used
local NTFS; WSL used the `/mnt/c` NTFS mount. Host results are separate.

| Host/profile | Zeo cold / unchanged / edit | C cold / rebuild / edit | Zeo / C bytes | Zeo / C startup |
| --- | --- | --- | --- | --- |
| Windows iteration | 3.047 / 2.689 / 2.778 s | 0.290 / 0.283 / 0.285 s | 801,841 / 276,774 | 27.1 / 26.2 ms |
| Windows shipping | 2.760 / 2.422 / 2.464 s | 0.274 / 0.293 / 0.305 s | 522,807 / 276,774 | 26.5 / 25.5 ms |
| WSL iteration | 4.757 / 4.579 / 4.743 s | 0.285 / 0.286 / 0.278 s | 801,471 / 277,639 | 12.6 / 8.6 ms |
| WSL shipping | 3.431 / 3.336 / 3.390 s | 0.277 / 0.277 / 0.288 s | 525,124 / 277,639 | 10.3 / 8.2 ms |

The C rebuild invokes clang again. Zeo's unchanged build reuses its front-end
cache, but the WASM backend compiles every C unit and links the component again.
The raw reports' "reuses its cache" shorthand refers only to the front end;
the harness now records this distinction explicitly.
Startup includes Wasmtime process creation but excludes compilation. The raw
Windows (`57fc7f9a00fb`) and WSL (`1e1d85c3d899`)
reports retain every sample, source/lock/compiler/tool hashes, commands, and
artifact hashes. Both hosts used wasi-sdk 34.0, Wasmtime 49.0.1, and
wasm-tools 1.259.0.

An unchanged Windows shipping build took 2.4 seconds, while `zeo --timings`
attributed about 0.06 seconds to named phases. Backend compilation and linking
fell outside those phase measurements, and the historical `--explain` output
reported no C or link work.

With an integrity-checked WASM component cache, the same three-sample protocol
produced these Zeo build medians. Cold and edited builds still compile and link.
An unchanged build now republishes the cached, validated component.

| Host/profile | Cold | Unchanged | Edit |
| --- | ---: | ---: | ---: |
| Windows iteration | 3.097 s | 0.292 s | 2.851 s |
| Windows shipping | 2.733 s | 0.274 s | 2.565 s |
| WSL iteration | 4.710 s | 1.318 s | 4.844 s |
| WSL shipping | 3.352 s | 1.309 s | 3.456 s |

The cached Windows (`9f093772619f`) and WSL (`97ea69d2eaed`)
reports preserve the complete comparison. WSL's unchanged-build cost was
measured on `/mnt/c`.
