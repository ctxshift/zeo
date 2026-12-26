# Native toolchain validation latency

The MSVC validation bottleneck came from rereading the full toolchain closure
serially and repeatedly resolving file paths. An instrumented tiny build visited
11,876 paths and read about 2.4 GB across the two validation passes. Directory
collection took 1.30 seconds, repeated metadata lookup 1.21 seconds, and hashing
2.63 seconds.

The measured whole-tree optimization resolved parent directories once and
hashed files in parallel, up to eight workers. It still performed full
content checks before native work and again before publication.

## Small-fixture measurements

The existing two-module build fixture, MSVC 19.44.35222, and the release Zeo
compiler were measured on the Windows workstation. Times include the compiler
process, required native compilation/linking, and launching the resulting
executable; shell setup and building the Rust compiler are excluded. Every
executable returned the expected value.

| Iteration scenario | Earlier single sample | New median of 3 | New maximum |
| --- | ---: | ---: | ---: |
| Empty Zeo cache | 5.791 s | 1.151 s | 1.154 s |
| Unchanged, restarted compiler | 5.259 s | 0.751 s | 0.758 s |
| Private implementation edit | 5.629 s | 1.056 s | 1.093 s |

Sources: [earlier report](../named-reports/build-windows.json) and
[updated report](../named-reports/toolchain-validation-windows.json). These are workstation
observations, with the editor open and no concurrent test/benchmark processes
during the new measurements, not population estimates. The old report has one
sample per scenario, so the comparison is indicative rather than a controlled
statistical claim. Cold means an empty Zeo cache, not an empty OS filesystem cache.

Toolchain identity now takes about 0.59–0.62 seconds in this fixture. Tree
collection accounts for about 0.18–0.20 seconds and concurrent hashing/digest
assembly about 0.41–0.44 seconds, including both validation passes. Those nested
phase times must not be added to `toolchain_identity` again.

## Frozen-corpus private-edit retry

The [retry report](../named-reports/toolchain-frozen-private-windows.json) verifies the
original frozen source and benchmark-harness hashes, records the new compiler
hash separately, and retries the iteration baseline needed for private edits.
Workload sizes, safety settings, and the two-second budget are unchanged. Each
workload stops after its first failed baseline; no private-edit sample is claimed.

| Workload | Baseline time to failure | Toolchain identity | Failure |
| --- | ---: | ---: | --- |
| Parser | 42.483 s | 0.368 s | Windows link command length |
| Containers | 0.950 s | Not reached | Reflection execution limit |
| Scoped services | 102.916 s | 0.426 s | Windows link command length |
| VM | 80.886 s | 0.354 s | Windows link command length |

These are failed builds, not successful compile times. Link failures occur before
the post-build validation pass, so their identity times cover only the initial
scan. All full-scale private-edit measurements remain unavailable; the small
fixture does not establish the frozen corpus's two-second target. The remaining
linker and reflection-limit work is unchanged by this optimization.

## Explicit MSVC dependency closures

This experiment compared the whole-tree validator with exact used-header
and component digests plus a replay of the controlled MSVC preprocessor
transcript. The measured implementation disabled final-image reuse when
the linker report omitted implicit libraries. See the [static closure decision](../../../docs/adrs/0037-static-include-closure-proof-for-native-reuse.md) and the
[linked-image decision](../../../docs/adrs/0031-explicit-linked-image-boundaries.md)
for the maintained contracts.

The fixed two-file fixture was measured before and after on the reference host
with iteration optimization, runtime checks on, three independently primed
caches, restarted measured compiler processes, and a 120-second timeout. Both
groups used compiler builds from the same starting checkout
`6963cf8e3fe6ca11e18c1b5a13a852e9ef8453fa`; their compiler SHA-256 values were
`4e7696eaa88ebdbb3d8767f2c8137fc678531025a8ef52f74bf0097730e72853`
and `762d058e86cbdc8978b1af590c983c66c065cb3900adfd50abdc4a2aa6ecd0f4`.
Every executable returned 42.

| Measurement | Whole-tree baseline median (range) | Explicit closure median (range) |
| --- | ---: | ---: |
| Toolchain identity | 0.598 s (0.576--0.602) | 0.214 s (0.208--0.221) |
| Compiler total | 0.625 s (0.604--0.801) | 0.461 s (0.440--0.466) |
| Edit to launch | 0.684 s (0.667--0.866) | 0.525 s (0.513--0.532) |

The changed runs probed and content-hashed 182 closure files
(136,843,158 bytes) during reuse validation, versus 11,876 paths in the
baseline. Both objects were reused in every measured build; the image was
relinked for the documented incomplete-linker-report reason. Raw reports,
commands, source and harness hashes, counters, explanations, and environment
notes are preserved in the
baseline (`89011839cdef`) and final replay-bracketed (`e76216fc5902`)
entries in the append-only [benchmark history](../history.md).

No supported OS cache-flush or reboot measurement was available during this
run. The filesystem cache was not flushed, so these samples are warm/unknown
filesystem state. They are not labeled OS-cold, and empty Zeo caches are not a
substitute for an OS-cold observation.

## Earlier whole-tree validation

All 181 Windows compiler tests, four focused Linux fingerprint tests, formatting,
and Clippy passed. Coverage includes same-size content changes with restored
timestamps, a changed C header that changes the executable result, membership and
type changes, deterministic serial-compatible digests, overlapping roots, link
retargeting, cycles, and missing targets.

The repaired explicit-closure change passed all 253 compiler tests plus formatting,
Clippy, and the editor build on Windows. Focused coverage includes used and
unused headers/libraries, same-size restored-timestamp edits, earlier shadowing
candidates (including commented/spliced and parent-relative directives),
macro-constructed conditional existence probes across transitive, cross-header,
redefined, undefined, `#elif`, and digraph forms, include aliases, junction
retargeting, compiler/linker/archive
components, controlled option variables,
missing/corrupt/old closure records, nested quoted shadowing, alias retargeting,
precompile header snapshotting, deterministic second-pass tool mutation,
deterministic post-replay source/header/component mutation,
unknown/incomplete capture fallback, external link inputs, and executable,
static-library, shared-library, import-library, and PDB behavior.
