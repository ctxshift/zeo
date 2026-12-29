# Windows MSVC compilation of retained generated C

The checked-iteration compiler self-build in the retained snapshot spent
327.36 seconds in the native compile phase across 1,761 calls. Its full wall
time was 690.63 seconds and its separate preprocessing phase was 90.26
seconds. The trace showed several short CPU jobs collected behind a long
job in the same four-worker group.

The self-build used the source revision
`3250e1267dc17eb91a8bcc4fcb74432a9e02f74d` and the retained seed executable
with SHA-256 `8391c5cd777ed0924abbe5da7b6daf13389adc60d7d64d19d1c3687d58c4a864`.
The qualification invoked this command from the repository root with the
x64 MSVC environment, the locked package store, and a dedicated temporary
directory shared by `TMP`, `TEMP`, and `TMPDIR`. It used the default native
worker limit and cache limits of 2 GiB and 65,536 entries.

```powershell
mise run toolchain -- SEED.exe build compiler/package.toml --target zeo-dev --locked --package-cache PACKAGES --runtime-root . --cache-dir CACHE -o OUT.exe --profile iteration --runtime-checks on --float-mode strict --linker system --timings --explain
```

The retained generated index below came from `CACHE/codegen`. Its
authenticated body records the generated pack and unit digests.

The [compile replay](../../docs/build-trace.md#msvc-generated-c-compile-replay)
used two 48-unit batches from the snapshot's 1,744-unit generated index
(`95e26d31ecf3d74d9f6bdb62899ba76042890e6d58048c6f7a23b3536e0fba7e`,
SHA-256). Batch 1 contains `checker/c_memory.zeo` and batch 2 contains
`checker/intrinsics.zeo`. They were chosen because the trace showed idle
slots around those units. The host ran Windows x64 build 26300 on an Intel
Core i7-11700K with 16 logical processors. Both schedules used four
workers, the same MSVC executable
(`87b094e4fb3c646247b8eb515b5daa4fd73f991fe7cc42e98c0c9e3d3805d6fb`,
SHA-256), the same checked-iteration flags and the same immutable
preprocessed inputs.

| Sample | Batch | Fixed groups (s) | Refill (s) | Fixed slot occupancy | Refill slot occupancy |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1, fixed first | 1 | 102.78 | 51.33 | 32.8% | 70.1% |
| 1, fixed first | 2 | 126.08 | 80.78 | 30.7% | 52.5% |
| 2, refill first | 1 | 107.59 | 54.23 | 33.3% | 69.7% |
| 2, refill first | 2 | 133.27 | 84.88 | 30.6% | 52.1% |

The median across paired two-batch totals fell from 234.86 to 135.61
seconds (42.3%). Each run produced matching per-unit diagnostics and COFF
bytes after normalizing the COFF timestamps. The two longest individual
compiles still took 33.08–35.66 and 71.64–75.31 seconds in the refill
samples. Refilling left less wall time in which their peers were idle.
The replay excludes the Zeo frontend, preprocessing, cache validation
and linking. These selected batches do not estimate the whole self-build.

A separate single-worker probe used the 16 smallest snapshots from the two
batches. Sixteen compiles of a minimal source took a median 63 ms each,
including startup, and wrote a COFF object. Compiling the 16 snapshots twice
with one source per invocation took 6.77 seconds. Two sweeps of four sources
per invocation took 5.28 seconds and produced the same timestamp-normalized
objects. A batch-level exit code and combined transcript would require
separate handling to preserve the driver's per-unit completion and error
ordering. Refilling uses one invocation per object.

The 16 smallest snapshots contained 7,309 distinct exact `extern`
declaration lines common to all 16 units, representing about 520 kB per
unit. An MSVC syntax-only sweep took 1.40 seconds across the 16 inputs.
It includes startup and checks other source text too. The probe did not
isolate the time spent parsing the repeated declarations.

## Windows x64 self-build with two C drivers

On 2026-12-29 the same self-hosted Zeo executable built the locked compiler
package with MSVC 19.52.37029 and Clang 23.1.2 in MSVC mode. Both runs used
checked iteration, strict floats, four workers, the system linker and separate
empty 2 GiB caches. The generated index matched byte for byte across all
1,746 generated units. Another 17 native units brought the total to 1,763.
The MSVC run was retained from the same machine. These are individual
observations on separate runs, so small differences can reflect machine load.

| Wall time in seconds | Default MSVC | Explicit clang-cl |
| --- | ---: | ---: |
| Cold build | 559.95 | 591.22 |
| Cold C compilation | 203.16 | 82.63 |
| Cold preprocessing | 90.44 | 268.22 |
| First unchanged build | 15.50 | 288.77 |
| Second unchanged build | 15.06 | 296.29 |
| Preprocessing in second unchanged build | 5.60 | 272.38 |

Both unchanged builds reused every object. MSVC reused the generated
input proofs and the link, leaving 34 native preprocessing processes.
Clang launched 3,526 preprocessors per build, including on object hits.
The package stages a native library, so explicit driver selection also
required a new system link, about 2.2 seconds. Compare [reuse
boundaries](../../../docs/adrs/0044-incremental-compilation.md) when
interpreting an object hit.

To measure the resulting compilers separately, each emitted standalone C
for a single source with 1,000 integer functions. Function N adds N to its
argument. The entry point applies them in order from zero and subtracts
499,500. Across six alternating pairs, median process wall time was 373 ms
for the MSVC-built compiler and 292 ms for the Clang-built compiler.
All outputs matched byte for byte. This measures one emission workload
and does not predict a full bootstrap or direct LLVM IR performance.
