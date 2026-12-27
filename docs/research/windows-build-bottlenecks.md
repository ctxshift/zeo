# Windows build bottlenecks

## Outcome

Windows build latency has two different dominant regimes:

1. The two-file fixture is bounded by native MSVC toolchain validation. A warm,
   unchanged compiler process spends about 0.74 of 0.76 compiler seconds walking
   and hashing the toolchain closure.
2. Large warm builds are bounded by per-unit cache traversal and integrity work.
   The 2,491-unit container fixture reuses every native object but spends about
   17.2 of 20.2 compiler seconds outside the named phases.
3. Large clean iteration builds are bounded by MSVC compilation, followed by
   cache publication and the same per-unit traversal. The container fixture spends
   43.5 seconds compiling C and 13.7 seconds publishing cache artifacts in a
   75.5-second clean build.

The first target should be the warm cache hit path, not more frontend or MSVC
parallelism. It is both the largest measured cost and the path that prevents all
four frozen workloads from meeting the two-second private-edit target.

## Current-head small fixture

The current compiler at checkout `d2bfa34` was measured on the Windows reference
workstation with three iteration-profile samples per case. The run is
[preserved in benchmark history](../../benchmarks/evidence/history.md) (report `bef5a8d60338`).
See the [history workflow](../../benchmarks/docs/methodology.md#record-and-render-history)
for local report storage.
The editor and Codex were open, the Balanced power plan was active, and the
samples are observations rather than confidence intervals.

| Scenario | Median edit-to-launch | Median compiler | Toolchain identity | Native compile | Native link |
| --- | ---: | ---: | ---: | ---: | ---: |
| Empty Zeo cache | 1.104 s | 1.032 s | 0.676 s | 0.113 s | 0.155 s |
| Unchanged | 0.839 s | 0.764 s | 0.739 s | 0 | 0 |
| Private edit | 1.131 s | 1.052 s | 0.692 s | 0.106 s | 0.175 s |
| Signature edit | 1.182 s | 1.109 s | 0.697 s | 0.110 s | 0.177 s |

Each build visits 11,876 toolchain paths across the before/after validation
passes. The median warm scan spends about 0.21 seconds collecting entries and
0.46--0.53 seconds hashing them. The first empty-Zeo-cache sample took 6.49
seconds to launch, with 5.61 seconds in toolchain content hashing; the following
samples took about 1.1 seconds after Windows had cached the file contents. This is
an OS-filesystem-cache distinction, not a Zeo-cache distinction.

The existing [toolchain validation investigation](../../benchmarks/evidence/observations/toolchain-validation.md)
records the closure size as roughly 2.4 GB read across both passes. Parallel
hashing already removed most of the original five-second warm cost, but the
remaining scan is nearly the entire unchanged time for a small project.

## Frozen-corpus warm builds

The latest complete frozen-corpus run predates the editor changes at current
head, but the relevant cache implementation differs only in the comptime settings
value used for the checked-program key. Its
[benchmark history](../../benchmarks/evidence/history.md) entry (report `9186c0747f3c`)
contains three independently restored-cache samples per warm case.

The table reports median compiler seconds. `Residual` is total time minus the
non-overlapping named phases `load`, `check`, `emit_c`, `toolchain_identity`,
`native_compile`, `native_link`, and `cache_publish`. It is measured but not yet
split by internal timers.

| Workload | Units | Case | Total | Load | Check | Emit C | Toolchain | C compile | Link | Publish | Residual |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Parser | 257 | Unchanged | 2.256 | 0.455 | 0.018 | 0.053 | 0.642 | 0 | 0.228 | 0.008 | 0.868 |
| Parser | 257 | Private | 2.353 | 0.416 | 0.133 | 0.048 | 0.622 | 0.147 | 0.218 | 0.014 | 0.765 |
| Containers | 2,491 | Unchanged | 20.150 | 0.826 | 0.080 | 0.255 | 0.620 | 0 | 0.828 | 0.031 | 17.221 |
| Containers | 2,491 | Private | 19.837 | 0.777 | 2.503 | 0.241 | 0.637 | 0.088 | 0.814 | 0.042 | 14.802 |
| Services | 201 | Unchanged | 2.691 | 0.417 | 0.041 | 0.656 | 0.668 | 0 | 0.246 | 0.010 | 0.634 |
| Services | 201 | Private | 3.136 | 0.394 | 0.368 | 0.655 | 0.650 | 0.245 | 0.231 | 0.019 | 0.582 |
| VM | 301 | Unchanged | 4.347 | 1.521 | 0.155 | 0.358 | 0.794 | 0 | 0.263 | 0.010 | 1.149 |
| VM | 301 | Private | 5.351 | 1.557 | 0.851 | 0.298 | 0.769 | 0.298 | 0.269 | 0.035 | 1.294 |

The container's unchanged residual is 85% of compiler time. It cannot be native
compilation: the report verifies reuse of all 2,491 objects and records zero
compiled objects. A local retained cache for that run contains 2,491 generated C
files (65.6 MiB), 2,494 objects (32.7 MiB, including native inputs), and 2,734
small observation JSON files. File count and metadata traffic matter more here
than aggregate bytes.

## Source-level attribution of the residual

The following work has no dedicated phase timer today:

- Every unit reads its generated C file in full to compare it with the newly
  emitted text ([cache.rs](../../src/workspace/cache.rs)).
- Every unit reads and deserializes an observation JSON record before cache-hit
  status is known ([cache.rs](../../src/workspace/cache.rs)). These records explain why
  inputs changed; they do not authorize reuse.
- `verified` hashes each cached object and reads its integrity sidecar
  ([cache.rs](../../src/workspace/cache.rs)).
- Immediately afterward, every object is hashed again to build the final link
  input list ([cache.rs](../../src/workspace/cache.rs)).
- Final image reads/publication and several JSON/key serializations are also
  outside named phases.

This audit strongly identifies cache probing as the residual's source, especially
because it scales from hundreds of milliseconds for roughly 200--300 units to
17 seconds for 2,491 units. Add narrow timers before treating the individual
items as separately quantified facts.

## Clean iteration builds

| Workload | Total | Load | Check | Emit C | Toolchain | C compile | Link | Publish | Residual |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Parser | 9.190 | 0.377 | 0.360 | 0.048 | 0.623 | 5.141 | 0.218 | 1.252 | 1.170 |
| Containers | 75.500 | 0.800 | 2.752 | 0.261 | 0.675 | 43.507 | 0.852 | 13.688 | 12.965 |
| Services | 19.807 | 0.420 | 0.909 | 0.776 | 0.718 | 14.291 | 0.239 | 1.711 | 0.742 |
| VM | 23.288 | 1.387 | 1.118 | 0.377 | 0.809 | 15.786 | 0.265 | 1.710 | 1.838 |

MSVC compilation is the clean-build critical path. The compiler already submits
independent inputs in one response-file batch with `/MP8`
([toolchain.rs](../../src/workspace/toolchain.rs)). Further improvement likely needs
fewer translation units or cold-build sharding/unity compilation, not another
process scheduler. Any grouping design must retain fine-grained object reuse for
ordinary edits.

## Recommended experiment order

1. **Split the residual.** Add inclusive timers for generated-C probing,
   observation loading, object verification, link-input hashing, and final-image
   publication. Re-run only `containers/unchanged` and `containers/private` before
   choosing a representation change.
2. **Make cache hits cheap.** Determine the object key before diagnostic
   observation work. On a verified hit, skip reading the observation record and
   generated C cache file. Return the verified object's digest and reuse it for
   the link key rather than hashing the object twice. Observation records can be
   loaded only on a miss, when an explanation is needed. None of these changes
   needs to weaken content validation of the reused object.
3. **Separate semantic and backend compiler identity.** Checked-program reuse must
   remain tied to the Zeo compiler. Native object keys already contain exact
   generated C, profile, artifact kind, debug location, and native toolchain
   identity; the Zeo executable hash appears redundant there. Likewise, the link
   key already contains object digests and native inputs. Prove this with stale
   cache tests before allowing unchanged C/object reuse across compiler revisions.
4. **Reduce the toolchain floor.** The current implementation hashes every file
   below all `INCLUDE` and `LIB` roots before and after native work
   ([toolchain.rs](../../src/workspace/toolchain.rs),
   [fingerprint.rs](../../src/workspace/fingerprint.rs)). Model the actual compiler,
   header, library, and linker dependency closure so fewer files need content
   validation. A timestamp-only shortcut would lose the existing same-size,
   restored-timestamp protection.
5. **Add frontend reuse after the cache path is fixed.** The VM's 1.5-second load
   and 0.85-second private check and the services' 0.65-second full C emission then
   become visible. A persistent source/dependency manifest can bypass parsing an
   unchanged graph; stable per-unit IR/codegen keys can avoid regenerating C for
   unaffected units.
6. **Treat clean builds separately.** Measure translation-unit sharding on the
   frozen clean corpus. Keep edit builds fine-grained, and reject a clean-build
   win that causes broader recompilation after a one-unit edit.

The narrow verification command for build-runner changes remains:

```powershell
mise run bench -- --output build/<new-name> --profiles iteration --samples 3 `
  --cases cold unchanged private --notes "Describe load, power, and editor state"
```

Use the frozen acceptance harness for scale after the focused cache timers and
hit-path changes show a clear result. Preserve compiler hashes and raw samples so
the history does not merge incomparable runs.

## Focused warm-cache attribution

The frozen container fixture was measured again with compiler SHA-256
`e2e92a3a841208c2c704065a3902eac739ed9e8d7d8a33f7972f214b3320a108`.
The timed run ([benchmark history](../../benchmarks/evidence/history.md), report `31549a3d0d73`)
retains three independently primed, restarted-compiler samples for only the
unchanged and private cases. It uses the frozen variant-4 serializer oracle,
iteration profile, runtime checks on, unchanged source/native inputs, and the
environment notes in the report. All six samples passed; these observations are
not confidence intervals.

The unchanged medians below use compiler time, not edit-to-launch time. The
private ranges are shown separately because one object is rebuilt.

| Operation | Unchanged median | Unchanged range | Private median | Private range |
| --- | ---: | ---: | ---: | ---: |
| Generated-C probe | 0.188 s | 0.182--0.193 | 0.234 s | 0.189--0.259 |
| Observation load | 0.185 s | 0.181--0.188 | 0.242 s | 0.201--0.265 |
| Object/artifact integrity | 0.378 s | 0.376--0.387 | 0.433 s | 0.359--0.475 |
| Link-input digest | 0.166 s | 0.160--0.167 | 0.205 s | 0.196--0.208 |
| Final-image publication | 0.400 s | 0.011--1.424 | 0.011 s | 0.010--0.011 |
| Compiler total | 5.221 s | 4.099--7.565 | 7.114 s | 6.599--7.151 |

Each unchanged build probed 2,491 generated-C files (70,708,596 bytes), loaded
2,493 observation records (1,558,208 bytes), verified 2,493 cached artifacts
(65,568,271 content bytes plus 159,552 sidecar bytes), and digested 2,494 link
inputs (34,332,173 bytes). All 2,491 native objects were reused. The final-image
phase read and published one 4,071,424-byte executable. The final publication
outliers and the remaining uninstrumented total need more samples before they
can be treated as stable costs.

The matching untimed run ([benchmark history](../../benchmarks/evidence/history.md), report `4d5b09289bee`)
uses the same compiler, fixture, profile, checks, native inputs, serializer oracle,
and immediate-prime/restarted-compiler method. Its three compiler times are
7.059, 3.805, and 4.457 seconds, versus 4.099, 7.565, and 5.221 seconds with
timings enabled. The medians differ by 0.764 seconds, but the ranges overlap and
the separately validated MSVC closure changed between attempted interleaved
runs, so these short groups do not isolate instrumentation overhead.

The bookkeeping itself was therefore measured directly in release mode with
the same phase/counter call pattern used by 2,491 units:

```powershell
mise run test:rust -- --release traversal_instrumentation_overhead_is_bounded -- --nocapture
```

Across 21 alternating in-process trials, the median disabled path took 78.8
microseconds and the enabled path took 1.0293 milliseconds, for 950.5 microseconds
of overhead. That is under 0.02% of the 5.221-second timed median and cannot
materially account for the multi-second filesystem/toolchain variation above.
The end-to-end samples and the isolated measurement support only that bounded
overhead conclusion; they do not establish statistical confidence about build
latency.

## Verified-hit cache traversal

The object-hit path now computes the content-addressed object key before opening
diagnostic cache state. A valid object and integrity sidecar yield the object's
content digest in one pass; the link key consumes that digest directly. Generated
C and per-object observation files are opened only after an object miss, where
they are needed to compile and explain the invalidation.

The focused run ([benchmark history](../../benchmarks/evidence/history.md), report `ad60e3a3894a`)
uses the same frozen 241-file, 2,491-unit container serializer, variant 4,
iteration profile, runtime checks, three independently primed persistent caches,
120-second timeout, and restarted compiler method as the attribution run. The
compiler SHA-256 is
`7cf048f9ef7ac382d0c5d37e3f1189bebcf01f79d61570b7abab7428f5994679`.
All six builds and executable checksum oracles passed.

| Case | Compiler median (range) | Residual median (range) | Reused / compiled |
| --- | ---: | ---: | ---: |
| Unchanged | 3.064 s (2.955--4.699) | 0.947 s (0.932--0.994) | 2,491 / 0 |
| Private edit | 5.641 s (5.594--5.726) | 0.924 s (0.917--0.932) | 2,490 / 1 |

Residual uses the same calculation as the earlier 17.221-second baseline: total
compiler time minus load, check, C emission, toolchain identity, native compile,
native link, and cache publication. The 0.947-second unchanged median is a 94.5%
reduction from that baseline. With no source change, all 2,491 objects reported a
reused verification digest, no generated-C probe or object-observation load was
recorded, and link-input hashing covered only the three explicit native inputs.
Each private edit probed and observed the single missed unit, compiled that one
object, and reused the other 2,490 verified digests. Short three-sample groups do
not establish a confidence interval, and frontend checking plus MSVC toolchain
validation remain outside this cache-path improvement.

## Cross-revision native reuse

The native object and link formats now have independent, explicit key-schema
versions. Checked-program identity still includes the Zeo executable hash, but
the native keys depend on exact generated C, serialized profile (including
runtime checks), artifact kind, debug location, validated MSVC closure, verified
object digests, image name where relevant, and explicit native inputs. This
implements the earlier semantic/backend identity recommendation without
weakening content sidecars, before/after toolchain validation, or conservative
handling of unvalidated toolchains and external link inputs.

The fixed two-file fixture was measured in iteration mode with runtime checks
on. Every sample used a fresh independently primed persistent cache, then a new
process running a byte-distinct compiler copy made by appending an inert marker.
All six executables returned 42. The baseline compiler was preserved from tree
`a0903e00f9af5a6a03479aef549d7936de5ca715`; its ordinary and marked executable
SHA-256 values were `7cf048f9ef7ac382d0c5d37e3f1189bebcf01f79d61570b7abab7428f5994679`
and `4c691a63c1887a8327742889677ae7a6924a251356f0edbd16c079c710064bae`.
The final changed ordinary and marked compiler hashes were
`4e7696eaa88ebdbb3d8767f2c8137fc678531025a8ef52f74bf0097730e72853`
and `cf5ea8acc2dbd819097e8441adf12703dca05d80309d8ad2b839b46ec1339fd9`.

| Compiler behavior | Edit-to-launch samples | Median | Native result |
| --- | --- | ---: | --- |
| Baseline key includes Zeo identity | 1.617, 0.993, 0.988 s | 0.993 s | semantic recheck; 2 objects compiled and image linked per sample |
| Separate native identity | 0.828, 0.710, 0.710 s | 0.710 s | semantic recheck; 2 verified objects and image reused per sample |

The median observation decreased by 0.282 seconds (28.5%). Three samples do not
establish statistical confidence. Raw commands, explanations, artifact changes,
phase counters, environment details, and failures are preserved in the
baseline (`114b2d0d2aaa`) and changed (`be56f82f4aa0`) runs in the append-only
[benchmark history](../../benchmarks/evidence/history.md).

## MSVC closure validation

Whole-tree validation has been replaced by persisted per-object dependency
closures captured from structured MSVC output. The closure contains the exact
compiler and loaded runtime components, used headers, lexical and resolved path
identities, controlled environment and command policy, and a digest of the
complete controlled `/P` preprocessor transcript. Reuse reruns the exact
preprocessing invocation, in parallel across candidate units, and compares the
transcript. This delegates include search, conditional existence probes,
macro-expanded pragmas, line mappings, include guards, and parent/root-clamped
path semantics to MSVC itself instead of approximating its preprocessor with a
syntax scanner. Exact used-header content hashes remain required, so an edit
that happens to preserve the transcript still invalidates. Discovery snapshots
dependencies and the transcript before artifact production; the production
compile must report the identical used-file set and the snapshot must still
validate. Newly compiled closures rerun after native work and before object
publication. Exact source/header snapshots bracket each replay, and tool
components are revalidated afterward, so semantic-neutral content or component
changes during the native replay cannot authorize the old identity. Missing,
malformed, older, partial, or ambiguous transcript
metadata cannot authorize a hit. Unrelated SDK files are no longer visited. The
native object and link key schemas were advanced accordingly.

The reference MSVC 14.44.35207 linker does not satisfy its documented
`/LINKREPROFULLPATHRSP` completeness contract for Zeo's driver invocation: its
report contains explicit objects but omits default libraries. Executable and DLL
image reuse is therefore disabled on that layout, while validated objects and
static archives remain reusable. This deliberately trades a relink for soundness
until an installed linker can prove the complete input set.

On the fixed two-file unchanged workload, three restarted-process samples
reduced median `toolchain_identity` from 0.598 to 0.214 seconds. Median compiler
time fell from 0.625 to 0.461 seconds and median edit-to-launch time from 0.684
to 0.525 seconds, despite the conservative relink. The new validation probed
and read 182 files (136.8 MB) during reuse instead of visiting
11,876 paths. The raw
baseline (`89011839cdef`) and final changed (`e76216fc5902`) runs in
[benchmark history](../../benchmarks/evidence/history.md) retain the compiler hashes, per-sample ranges, counters, and exit-42
oracle. The OS filesystem cache was not flushed; true OS-cold behavior remains
unavailable rather than being approximated by an empty Zeo cache.

## Checked-program frontend reuse

The persistent frontend cache now records an integrity-protected source and
dependency manifest beside the checked program. A restarted build validates
exact source membership and bytes, package/dependency/build-step identities,
compiler identity, target, artifact kind, and comptime settings before it
reconstructs the minimal project view needed by C emission. Any missing,
malformed, incomplete, unknown-schema, or inconsistent record falls back to the
ordinary deterministic loader and checker; mtimes are not an authority.

The focused VM run ([benchmark history](../../benchmarks/evidence/history.md), report `8b1e1aef9863`)
uses a newly generated 150-module, size-48 fixture with 301 source files and
69,165 generated lines. Each of three iteration-profile samples independently
primed a persistent cache, restarted the compiler, kept runtime checks on, and
passed the exit-42 oracle. The unchanged `load` samples were 0.0842107,
0.0871175, and 0.0789884 seconds, for a 0.0842107-second median. This is a 94.5%
reduction from the historical frozen-VM 1.521-second median. Every measured
sample reported one source-manifest hit and no parser or checker invocation.

The corresponding edit-to-launch samples were 7.867, 7.687, and 7.850 seconds.
They are not a frontend regression: the load target is met, while C emission,
native dependency validation, linking, publication, and remaining cache
traversal still dominate the complete unchanged build. Three samples are direct
observations, not a confidence interval.

## Static MSVC include-closure proof

To eliminate per-unit `cl.exe /P` preprocessor replay from incremental native
builds without weakening soundness, MSVC compile closures now prove static
include resolution (`zeo-msvc-context-v4`, `zeo-msvc-dependency-closure-v5`,
see [ADR-0037](../adrs/0037-static-include-closure-proof-for-native-reuse.md)).
During `/Zs /sourceDependencies` discovery, Zeo scans the generated `.c` unit
and all unique dependencies once per batch (`compile_many_static`), verifies an
anchored prefix/suffix/ordered-substring token-paste taint fixed point across
the closure, checks literal `_Pragma` / `__pragma` / `#line` constraints, and
proves every reported dependency path is explained by active `#include` search
precedence (`accounted_targets == selected_targets`). Any unit touching dynamic
constructs (`__has_include`, macro-expanded `#include`, `#pragma include_alias`,
`..` traversal, non-UTF-8 files, or tainted paste chains) falls back per unit to
controlled `cl.exe /P` transcript capture. On reuse, `validate_batch` checks
deduplicated file digests, `source_dir` identity, root search order, and local
shadow absence witnesses without spawning `cl.exe /P`.

All measurements below were collected in restarted compiler processes (`iteration`
profile, runtime checks on, 3 samples per scenario) before (`bc0c611cba27`) and
after (`3668f31d6296`) the change using the same frozen fixtures:

| Workload | Scenario | Baseline median E2L (`toolchain_identity`) | Static proof median E2L (`toolchain_identity`) | Change |
| --- | --- | ---: | ---: | ---: |
| `build` (2 files) | `cold` | 0.7806 s (0.180 s) | 0.6485 s (0.106 s) | -16.9% |
| `build` (2 files) | `unchanged` | 0.2309 s (0.147 s) | 0.1328 s (0.052 s) | -42.5% |
| `build` (2 files) | `private` | 0.8242 s (0.270 s) | 0.5880 s (0.106 s) | -28.7% |
| `parser` (257 files) | `cold` | 78.2391 s (3.323 s) | 72.4347 s (1.369 s) | -7.4% |
| `parser` (257 files) | `unchanged` | 3.3021 s (3.000 s) | 0.4609 s (0.119 s) | -86.0% |
| `parser` (257 files) | `private` | 4.2676 s (3.217 s) | 1.2231 s (0.171 s) | -71.3% |
| `services` (201 files) | `cold` | 44.8097 s (7.824 s) | 33.9423 s (4.368 s) | -24.3% |
| `services` (201 files) | `unchanged` | 7.4040 s (7.012 s) | 0.9218 s (0.410 s) | -87.6% |
| `services` (201 files) | `private` | 8.8093 s (7.202 s) | 2.2109 s (0.482 s) | -74.9% |

Across all three final runs (`build`: `5f314d3deb5d` vs `fafcbd009eb1`;
`parser`: `303d45632569` vs `e22c63298bb1`; `services`: `a63dbd363c54` vs
`17b6bb5d7a9e` in [benchmark history](../../benchmarks/evidence/history.md)),
`dependency_validations`, `transcript_dependency_captures`, and
`native_dependency_validation` dropped to zero (`0` `/P` replays), with
`static_dependency_validations` equal to `2`, `257`, and `201` respectively —
confirming that even the 148+ Windows SDK headers pulled in by `<windows.h>` and
`<process.h>` in `services` validate statically without preprocessor replay.
Three samples per scenario are direct observations, not a confidence interval.
