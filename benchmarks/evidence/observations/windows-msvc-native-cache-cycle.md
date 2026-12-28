# MSVC native cache edit cycle on Windows x64

The [native cache cycle runner](../../docs/build-trace.md#msvc-native-cache-edit-cycle)
compared two optimized checked self-hosted compilers on Windows x64 with NTFS,
the Balanced power plan, an Intel Core i7-11700K, MSVC 19.52.37029, and the
system linker. The baseline compiler and runtime sources match revision
`5fe21d190e71fd015132fea373b5d5db9e5ca05b`.

The fixture has two generated C units and two native C units. One native
unit includes a quoted sibling header and the other includes a system header.
The runner alternated seven direct samples per compiler. It used fresh Zeo caches,
the iteration profile, runtime checks, and strict floating-point mode. The
operating system file cache stayed in its normal state. The timer covers the
traced build process. A separate forwarding-driver pair measured unit passes
and emitted transcript bytes.

The cold and warm outputs exit 42. A private C edit and a subsequent public
Zeo function body edit each recompile one object, reuse three, and relink.
Their executables agree with no-cache controls and exit 43 and 44. The warm
build reuses all four objects and the link and preserves the executable hash.

| Compiler | Executable SHA-256 |
| --- | --- |
| Baseline | `1ba5975452699a60b453ee520dcb5b5bd00c705687dd61e4776de5ee1a071f70` |
| Candidate | `0992cbd1bb276afac1b45400a78dd773a4591379d7ad4e2487cd3bec2b939b6a` |

```powershell
mise run bench:native-cache-cycle -- --baseline BASELINE.exe --candidate CANDIDATE.exe --output artifacts/cache-cycle --samples 7
```

| Scenario | Unit passes | Preprocessor processes | Transcript bytes | Baseline median and range (ms) | Candidate median and range (ms) | Preprocessing median (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cold | 8 → 7 | 6 → 5 | 1,153,108 → 1,153,068 | 1,012.48 (988.38–1,033.38) | 995.83 (981.47–1,013.54) | 400.16 → 388.29 |
| Warm | 6 → 6 | 4 → 4 | 1,153,028 → 1,153,028 | 605.58 (588.67–625.13) | 619.88 (604.40–635.13) | 307.11 → 330.19 |
| Private C edit | 8 → 7 | 6 → 5 | 1,153,114 → 1,153,071 | 819.41 (796.97–864.68) | 803.72 (770.30–848.71) | 409.13 → 387.52 |
| Public Zeo body edit | 6 → 6 | 4 → 4 | 1,153,028 → 1,153,028 | 788.54 (785.68–818.84) | 801.79 (791.69–815.68) | 307.68 → 329.87 |

The candidate skips one preprocessing pass on a miss for the native unit
with a quoted sibling header. Both generated passes still run. On warm
hits the driver retains the first batch digest, avoiding a reread of
565,579 bytes inferred from the batch size. Transcript bytes exclude
dependency reports.

All four wall-time ranges overlap. The warm and Zeo edit medians increased.
These measurements establish the reduction in work on eligible misses.
They do not establish a warm speedup or predict compiler self-build latency
on Windows or other platforms.
