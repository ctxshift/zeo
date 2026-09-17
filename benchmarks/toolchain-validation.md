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

## Explicit MSVC dependency closures

The subsequent validation design no longer walks the compiler, `INCLUDE`, and
`LIB` trees. It records an explicit, versioned object closure from MSVC
[`/sourceDependencies`](https://learn.microsoft.com/en-us/cpp/build/reference/sourcedependencies?view=msvc-170):
the C compiler components and controlled compile environment, every absolute
header reported for the translation unit, each header's content digest, the
lexical and resolved identities of inputs, and a digest of the complete
controlled `/P` preprocessor transcript. Before object reuse Zeo reruns the
same preprocessing invocation from the controlled generated-C directory and
compares the transcript. This observes the compiler's actual include search,
conditional branches, existence probes, macro expansion, `include_alias`, line
mapping, include guards, and `#pragma once` behavior instead of reconstructing
those decisions from source syntax. Units are replayed concurrently. The exact
used-header hashes remain authoritative as well, so even a used-header edit
that leaves preprocessed output unchanged invalidates reuse. A new earlier
candidate, alias or junction retarget, changed ordered search path, or changed
relevant flag/environment value changes either the transcript, an explicit path
identity, or the recipe. Unrelated SDK files are neither visited nor represented
and therefore do not invalidate an object. Missing, malformed, old-schema, or
partial transcript metadata is a miss.

On an object miss, a controlled `/Zs /sourceDependencies` discovery pass runs
first and snapshots the complete header closure before the artifact-producing
compile, including the preprocessor transcript. The production compile emits a
second structured report; its exact dependency set and the precompile content
snapshot must still match. Newly compiled closures replay the transcript after
native work and before object publication. Every replay is bracketed by exact
source/header snapshots, so a content change during replay cannot authorize the
old identity even when the transcript is unchanged. Reused objects replay before
reuse; their fixed object bytes, rather than headers, are the later link inputs.
Tool components are validated after replay and again before any newly built
candidate is published.
Missing, empty,
malformed, old-schema, incomplete, or ambiguous records are misses. Contents,
rather than timestamps, sizes, or version strings, authorize reuse. Component
identity includes the actual MSVC stages, adjacent runtime and delayed-load
components, `tbbmalloc`, the resolved UCRT and other loaded System32 components.
Static archives use their exact object inputs and include both the `lib.exe`
stub and the `link.exe` component closure.

Final-image reuse additionally requires a complete linker report from
[`/LINKREPROFULLPATHRSP`](https://learn.microsoft.com/en-us/cpp/build/reference/link-repro-full-path-rsp?view=msvc-170).
Microsoft documents that report as the absolute paths of every file consumed by
the linker. MSVC 14.44.35207 on the reference host accepts the option but reports
only explicit object files; it omits the default libraries selected by linker
directives. Zeo requires every explicit input to appear but does not treat any
partial, merely nonempty report as proof of the remaining inputs. Executable and
shared-library reuse is therefore disabled on this toolchain. It does not infer
a library closure from localized `/VERBOSE` output. Ambient `CL`, `_CL_`, `LINK`,
and `_LINK_` option injection is rejected; ordered `INCLUDE`/`LIB` plus relevant
`PATH`, `TMP`/`TEMP`, and `SystemRoot` values are controlled identity inputs.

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
notes are preserved in
the [baseline](reports/89011839cdefc0196c2514d617f5b34a846c286b390981fd4e9efef1a2e6f8f8.json)
and [final replay-bracketed](reports/e76216fc5902604f9d964ea56abc9de7f2bbaa306192fca6977fd3af451eb50e.json)
reports and append-only history.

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
