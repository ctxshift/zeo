# Windows x64 C driver qualification

On 2026-12-29, automatic MSVC selection was faster on unchanged compiler
builds and the small atomics program. Explicit clang-cl improved several
parser builds and the execution time of a compiler workload. These results
support keeping clang-cl optional.

## Build wall time in seconds

| Workload | Driver | Cold | First unchanged | Next unchanged | Private edit | Public edit |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Self-build | MSVC | 531.91 | 16.66 | 16.10 | 258.22 | 195.03 |
| Self-build | clang-cl | 571.25 | 30.60 | 30.48 | 277.70 | 200.59 |
| Atomics | MSVC | 0.728 | 0.471 | 0.456 | 0.713 | 0.709 |
| Atomics | clang-cl | 0.878 | 0.510 | 0.522 | 0.869 | 0.976 |
| Parser | MSVC | 5.847 | 1.031 | 1.049 | 1.926 | 5.023 |
| Parser | clang-cl | 3.881 | 1.076 | 1.107 | 1.569 | 3.608 |

The self-hosted seed built the same Zeo sources with runtime checks on,
strict floating point, iteration optimization and the system linker.
The host had MSVC tools 14.52.37025, Windows SDK 10.0.26100.0 and
clang-cl 23.1.2. Leave CC unset for MSVC. Explicitly naming cl.exe
bypasses automatic batching. Each driver started with separate empty
build and toolchain caches. Timing includes tracing and excludes toolchain
setup. The locked compiler packages were already available.

Each self-build cell is one observation. Other local work overlapped some
samples, so small differences are inconclusive. Both unchanged builds
skipped checking and reused all 1,773 objects. Only automatic MSVC reused
the system link with staged native libraries. Changing the program label
in the version command rebuilt one object. Checking took 113.84 seconds
with MSVC and 127.46 with clang-cl. Native C compilation took under one
second each.

The initial MSVC public rename exposed a stage notification overflow.
The public column uses a separate matched pair with a seed that drains
notifications between batches. Both drivers started from the same primed
version, renamed the exported version printer and updated both callers.
Both rebuilt three objects, reused 1,770 and printed the new label. The
pair exercised partial reuse. The additional guard correction for zero
reused batches was checked separately against a clean build.

Application cells are medians of three runs per driver with alternating
order using the [incremental latency fixtures](../../docs/incremental-latency.md).
The parser rebuilt one object for a private edit and nine for the public
parameter type change. Exit codes and parser checksums matched the fixture
expectations and a clean public build. Invalid edits produced identical
diagnostics and preserved the prior executable. Both drivers trapped
checked integer overflow with exit code 101.

## Running the resulting compilers

Each cold-built compiler emitted C for 1,000 functions adding their index
to a running total. All output digests matched. After one warmup each,
ten alternating pairs gave median process times of 396 ms for the MSVC
binary and 319 ms for the clang-cl binary. This measures startup through
C emission on one input. It excludes native compilation and linking and
does not establish a general runtime advantage.
