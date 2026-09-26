# WASI 0.3.0 command comparison

Run `mise run bench -- --wasi-command --output NEW_DIRECTORY --notes DESCRIPTION`
from an ordinary shell. The task builds the release Zeo compiler and configures
the native tools before timing starts. The harness fetches locked Core/std 0.2.2
once, then creates a fresh project for each cold sample. Both programs print
the same line, return an error on failed console output, validate as components,
and export `wasi:cli/run@0.3.0`. The C source uses the same pinned wasi-sdk,
`-O1` for iteration and `-Oz` for shipping. No package download, tool setup,
or Rust compiler build is included in build timings.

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
[Windows](reports/57fc7f9a00fbc7ef80aae98090f427db5f2ea953accc48c468e878c4851b4095.json)
and [WSL](reports/1e1d85c3d8998661b9b419aab558ba55ed10e2bc1ec0c2eef16d4c94d504efe0.json)
reports retain every sample, source/lock/compiler/tool hashes, commands, and
artifact hashes. Both hosts used wasi-sdk 34.0, Wasmtime 49.0.1, and
wasm-tools 1.259.0.

This establishes a small command baseline, not the complete WASI release
budget. Peak memory, custom WIT and HTTP service throughput, and exact 0.3.1
consumers remain to be measured. An unchanged Windows shipping build took
2.4 seconds, while `zeo --timings` attributed only about 0.06 seconds to its
named phases. The backend compilation and link are outside those phases, and
`--explain` misleadingly reported no C or link work. That baseline prompted
the cache and timing changes below; a full release budget still needs the
remaining acceptance measurements.

With an integrity-checked WASM component cache, the same three-sample protocol
produced these Zeo build medians. Cold and edited builds still compile and link.
An unchanged build now republishes the cached, validated component.

| Host/profile | Cold | Unchanged | Edit |
| --- | ---: | ---: | ---: |
| Windows iteration | 3.097 s | 0.292 s | 2.851 s |
| Windows shipping | 2.733 s | 0.274 s | 2.565 s |
| WSL iteration | 4.710 s | 1.318 s | 4.844 s |
| WSL shipping | 3.352 s | 1.309 s | 3.456 s |

The cached [Windows](reports/9f093772619fda896498f015e94d9dd64884f3347d3321ee33a10bbdfc579d92.json)
and [WSL](reports/97ea69d2eaed23fdd4dae5250b4edf5b9328d8285600ceba684349e6b45155c5.json)
reports preserve the complete comparison. WSL's remaining unchanged-build cost
is measured on `/mnt/c`; its cause and a numeric budget still need separate
work.
