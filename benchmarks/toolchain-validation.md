# Native toolchain validation latency

The MSVC validation bottleneck came from rereading the full toolchain closure
serially and repeatedly resolving file paths. An instrumented tiny build visited
11,876 paths and read about 2.4 GB across the two validation passes. Directory
collection took 1.30 seconds, repeated metadata lookup 1.21 seconds, and hashing
2.63 seconds.

## Change and integrity

Directory enumeration now supplies regular-file type and spelling; resolving a
directory once supplies the parent of those files' canonical paths. Directories,
symbolic links, and junctions still resolve through the operating system. File
hashing uses at most eight workers, and results combine in sorted path order.
Small trees use the sequential path.

Every file's contents are still hashed on every scan, both before native work and
before artifact publication. No timestamps, persistent digest shortcuts, narrowed
input sets, or skipped validation passes are used. Changed directory membership,
link targets, compiler inputs, and artifact integrity retain their existing role
in invalidation. Filesystem scans remain non-atomic, as before.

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

Sources: [earlier report](results/build-windows.json) and
[updated report](results/toolchain-validation-windows.json). These are workstation
observations, with the editor open and no concurrent test/benchmark processes
during the new measurements, not population estimates. The old report has one
sample per scenario, so the comparison is indicative rather than a controlled
statistical claim. Cold means an empty Zeo cache, not an empty OS filesystem cache.

Toolchain identity now takes about 0.59–0.62 seconds in this fixture. Tree
collection accounts for about 0.18–0.20 seconds and concurrent hashing/digest
assembly about 0.41–0.44 seconds, including both validation passes. Those nested
phase times must not be added to `toolchain_identity` again.

Reproduce with a new output directory:

```sh
mise run bench -- --output build/toolchain-validation --notes "Record background load" --profiles iteration --samples 3 --cases cold unchanged private
```

## Frozen-corpus private-edit retry

The [retry report](results/toolchain-frozen-private-windows.json) verifies the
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

To retry one workload using the materialized frozen source tree:

```sh
mise run bench -- --fixture build/acceptance-corpus/parser --output build/parser-private-retry --notes "Record background load" --profiles iteration --samples 1 --cases private
```

Use the other frozen workload directories for their corresponding retries. Once
baselines succeed, resume the original three-sample private-edit evaluation.

## Validation

All 181 Windows compiler tests, four focused Linux fingerprint tests, formatting,
and Clippy passed. Coverage includes same-size content changes with restored
timestamps, a changed C header that changes the executable result, membership and
type changes, deterministic serial-compatible digests, overlapping roots, link
retargeting, cycles, and missing targets.
