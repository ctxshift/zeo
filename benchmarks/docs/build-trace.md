# Native build timing and tracing

## MSVC generated C edit cycle

Run from the repository root on Windows x64 or Arm64 with a self-hosted
compiler and the matching native MSVC build tools installed.

```powershell
mise run bench:generated-cache-cycle -- --compiler ZEO.exe --output artifacts/generated-cache-cycle
```

The fixture defaults to 105 generated C units and spans three preprocessing
batches. Use `--units 49` for a two-batch control.
It builds with checked iteration, strict floating point and the system linker.
The runner records standalone check and build times for a fresh build, an
unchanged build and a private Zeo function body edit. The unchanged build must
reuse all objects and the exact linked image. The edit must compile one unit
and link, and its exit code must match a separate no-cache build.

The receipt records compiler and output digests, tool invocations and phase
times. Instance setup, the standalone checks and the executable oracles are
outside build wall time. Keep the same unit count and matched host conditions
when comparing receipts. The fixture isolates generated units, while the
[self-build edit cycle](compiler-builds.md#trace-the-clean-unchanged-and-private-edit-cycle)
measures the full compiler workload.

Use `--headers` to exercise changed and shadowed runtime headers against
separate clean builds and to check that a missing header preserves the prior
executable and matches the clean build diagnostic. Use `--max-warm-preprocess
COUNT` when the comparison also requires a bound on the number of warm MSVC
invocations. Use `--telemetry` to build a partitioned sensor calibration and
reporting application. Pass `--other-compiler PATH` to compare a changed
compiler and a changed floating-point mode with their clean controls.
Use `--proof-reuse` to require cold publication of the generated dependency
record. The first and second unchanged builds must skip every MSVC
preprocessing invocation, reuse all objects, and preserve the cold image's
SHA-256. The private edit must revalidate one batch and reuse the records for
the other batches. Corrupt and missing records must return to live
preprocessing and repopulate the record. With `--headers`, the control also
publishes an executable beneath a watched include root, then tests invalidation
when a header changes or a shadow appears. The next two unchanged builds check
record recovery and reuse.

### Paired unchanged self-builds

Use the same compiler source checkout and locked package store for both
compilers. Before timing, the runner stages identical runtime files in both
directory layouts. The runner uses
checked iteration, strict floating point and MSVC
with a 2 GiB cache limit and 65,536 entries per compiler. Keep the temporary
directory, toolchain cache, and destination stable during the sequence.

```powershell
mise run bench:msvc-warm-self-build -- --baseline BASE.exe --candidate NEW.exe --baseline-cache BASE_CACHE --candidate-cache NEW_CACHE --package-cache PACKAGES --temp TEMP_DIR --toolchain-cache TOOLCHAINS --image MEASURED.exe --output artifacts/paired-warm --notes "Describe observed background load"
```

Use `--proof-reuse` to require every generated unit in each timed candidate
build to reuse its dependency record, with zero generated preprocessing
calls and transcript bytes. Native C sources can still need live validation.

Supply separate caches and an image path distinct from both compiler
executables. An existing baseline cache can amortize the initial compiler
build. If the candidate cache is absent, the runner seeds it with the
baseline cache after the baseline control. It populates the candidate's
compiler-specific frontend cache in a setup run. The report defaults to two
warm samples per compiler. Use `--samples 1` for a bounded self-build control
after measuring the focused fixture. Each warm sample has no cache evictions,
C compiles or relinks.
Each sample requires a checked frontend hit and preserves the image
previously built by that compiler. The runner rejects overlapping wall-time
ranges. It preserves the exact setup and sample commands, tool and image
digests, cache counters, and logs.

Compilers with generated dependency records report completed generated batch
preprocesses, generated transcript bytes (including any framing), and the
number of generated objects restored without preprocessing. The aggregate
preprocess phase also includes native sources and any single-unit fallbacks.
The candidate setup build can populate the generated record while reusing
objects and preparing its compiler-specific checked manifest. Confirm reuse in the timed build from
the generated proof hits and the absence of generated batch preprocesses.

The receipt records the Git revision and the SHA-256 of
`source-inputs.json`, an ordered map of paths to raw content digests for
the compiler manifest and lockfile, compiler sources, and bundled native
runtime sources. The inventory reads working files directly and includes
untracked files in those source directories. The runner rechecks the
revision and input digest after each build. It also verifies the Windows
power scheme before marking the receipt verified. Record observed
background load with `--notes`. An omitted
note leaves those conditions unknown.

The [Windows qualification observation](../evidence/observations/windows-msvc-generated-preprocessing.md#matched-self-build-after-the-guard-repair)
records the measured self-builds and application edit controls.

To isolate MSVC time on retained compiler-generated sources, supply the
matching native cache, generated-unit index and runtime source revision.

```powershell
mise run bench:msvc-preprocess-replay -- --cache CACHE --index INDEX --output artifacts/preprocess-replay
```

The runner verifies each indexed C blob and supplies the standard MSVC
include environment with checked iteration's native flags. It launches two
generated-only sweeps of up to 48 units per invocation and checks that each
transcript is byte-identical between sweeps. Tool process wall time includes
startup and preprocessor output writes. It excludes source staging, output
digests and the Zeo driver's dependency validation. Supply `--runtime-root`
for an archived runtime. Use this for attribution alongside a full build
trace, where package include switches and native source invocations can add
work. Pass `--native-list FILE` to measure additional C inputs individually in
each sweep. The list contains one path per line relative to the repository root
or an absolute path. Select inputs that use the recorded iteration flags and
include roots.

### MSVC generated C compile replay

On Windows x64, use the configured MSVC environment and a generated cache
from a checked iteration build at the checkout's runtime revision.

```powershell
mise run bench:msvc-compile-replay -- --cache CACHE --index INDEX --output artifacts/compile-replay --work target/compile-replay --batches 1,2
```

The replay verifies the generated index checksum and retained C,
preprocesses it once and compiles the same numbered snapshots in both
schedules with identical flags, paths and worker limits. Fixed groups wait
for every child before starting another group. The rolling schedule starts
the next unit as soon as a slot is free. Both schedules drain at the end of
each preprocessing batch. On a failed compile, the runner stops dispatch,
terminates active children and reports the original error after they close.
The runner alternates schedule order across samples and checks the per-unit
COFF and diagnostic hashes after each run, ignoring only the COFF timestamp.

Omit `--batches` to replay the whole generated index. Batch numbers are
zero-based and follow the driver's 48-unit boundaries. Set `--jobs` to
override the default of up to four workers and `--samples` to repeat the
pair. The receipt records process spans, compile wall time and observed slot
occupancy. Occupancy is child wall time divided by available worker time.
Compile wall includes MSVC process startup and object writes. It excludes
preprocessing, digest checks, and driver work such as cache validation.

To exercise refill and ordered failure reporting through the actual
compiler, run `mise run test:native-cache -- --compiler PATH --output artifacts/generated-compile --generated-compile-only`.
The fixture also checks warm reuse and compares a private edit with a clean
build that falls back to individual preprocessing calls.

See the [retained Windows compilation observation](../evidence/observations/windows-msvc-generated-compilation.md)
for the paired run and startup, batch, and declaration probes.

### Isolated MSVC cache operations

Use any directory containing one complete 48-unit batch of retained
`.i` files. For a fresh replay, use the matching runtime revision and
generated-unit index as described above, then select a directory such as
`initial-generated-0` in that replay's output.

```powershell
mise run bench:msvc-cache-operations -- --compiler ZEO.exe --package-cache PACKAGES --transcripts BATCH_DIR --output artifacts/cache-operations --notes "Describe observed background load"
```

The probe sorts the input filenames and prefixes each unit with
`\r\nzeo_pp_boundary_probe\r\n`. It extracts the portable Zeo digest
from the checkout, compiles a checked iteration fixture, and calls the
checkout's native digest and producer reader. Node SHA-256 supplies
independent digests for the exact unframed units and the complete framed
file. The timed probe verifies all 48 digests and the producer digest in
each of four serial samples. The receipt records input digests and sizes,
operation times, and the Windows power scheme.

The I/O samples time opens including close, reads, the producer's combined
read and hash, a file copy, a rename to an empty destination, replacement
of an existing file, and deletion. The producer read count is calculated
from its 64 KiB chunks plus EOF. These isolated operations use disposable
files and a loaded payload under `target/`. The measurements are distinct
from operations counted by a traced build and do not estimate the total
time of any build phase.

## MSVC native cache edit cycle

From a fresh checkout on Windows x64, provide two self-hosted compilers and
install the pinned Node runtime with `mise install`. The task configures the
installed MSVC build tools and generates its fixture in a new output directory.

```powershell
mise run bench:native-cache-cycle -- --baseline BASELINE.exe --candidate CANDIDATE.exe --output artifacts/cache-cycle --samples 3 --notes "NTFS, Balanced, idle host"
```

The fixture has two generated C units, a native C unit with a quoted sibling
header, and a native C unit using a system header. Both compilers build with
the iteration profile, runtime checks, strict floating-point mode, and the
system linker. Each sequence starts with an empty Zeo cache, rebuilds warm,
edits the native C function body, then edits a public Zeo function body.
Each edit must rebuild one object and relink. The runner checks the warm
image hash and compares the edit results with executables from separate
no-cache builds.

The runner alternates direct MSVC comparison order and measures compiler-process
wall time with tracing enabled. A separate forwarding driver counts emitted
preprocessed files and their bytes. The direct timing samples omit that driver.
The report retains compiler and native tool digests, exact arguments, sample
times, and executable results in `receipt.json`. `summary.json` records the
medians, ranges, process counts and transcript byte counts. The first generated
batch's byte count measures its emitted files or its captured output stream.
Streamed bytes include the translation-unit delimiters. This field is zero
when proofs let the build skip preprocessing for both generated units.
Avoided reads of individual files on a warm object hit are inferred from the
retained-digest path.
The [Windows x64 observation](../evidence/observations/windows-msvc-native-cache-cycle.md)
records a paired run.

## Self-hosted native build trace

Run from the repository root with a self-hosted `zeo-dev` built from the
revision under measurement. Append `.exe` on Windows. Supply a locked package
store with `--package-cache` when tracing a manifest that needs dependencies.

```sh
mise run bench:build-trace -- --compiler target/zeo-dev --output artifacts/atomics-trace --resources --progress -- examples/atomics.zeo --profile iteration --runtime-checks on
mise run bench:build-trace -- --compiler target/zeo-dev --output artifacts/trace-overhead --overhead --samples 5 -- examples/atomics.zeo --profile iteration --runtime-checks on
```

The benchmark creates a new cache and output path for each sample and mode.
The cold build starts with an empty Zeo cache. The warm build restarts the same
compiler against that populated cache and the same inputs. Both use the normal
OS filesystem cache. `--overhead` runs a trace-disabled control with its own
similarly primed cache and alternates which mode goes first. Keep progress and
resource sampling off when isolating timing overhead. Add them explicitly to
measure their cost. Add `--baseline-compiler PATH` to measure the parent
revision in a separate trace-disabled mode. Compare that baseline with the
candidate control to estimate the cost of dormant instrumentation. Compare
cold and warm process-wall medians separately.
Toolchain setup, compiler validation and log analysis occur outside the timer.
The process-wall measurement includes compiler startup, diagnostics and trace
serialization. `--timeout` sets the deadline per invocation in seconds
(default 300). The task reports starts and elapsed time and preserves
`stdout.log`, `stderr.log` and `summary.json`. At the deadline it sends
`SIGTERM` to the process group on Unix so Zeo can reap its native compiler
jobs. After 250 ms it sends `SIGKILL` to the original group. On Windows it
uses `taskkill /T /F`. When `taskkill`
fails or times out, the Windows fallback kills the compiler process, and its
descendants can continue running.
`--progress` also records rate-limited compiler phase updates in stderr. Run an
appropriate executable oracle separately for each workload.

For an individual `check`, native `build`, or `emit-c INPUT -o OUTPUT` invocation, set `ZEO_BUILD_TRACE=1`
in the current shell. `ZEO_BUILD_TRACE_PROGRESS=1` and
`ZEO_BUILD_TRACE_RESOURCES=1` enable the additional measurements independently.
The self-hosted compiler emits one `zeo.build.trace.v1` JSON line to stderr on
normal success or failure. Abrupt termination can leave only the diagnostic and
progress log. `--timings` still emits the inclusive `zeo.timings.v1` record.
The phase names and counters of the two records have different boundaries.
Use the detailed trace for the host native C pipeline. Cross and Wasm backends
can perform backend-specific work in `other`.

| Trace phase | Boundary |
| --- | --- |
| `load`, `parse` | General frontend loading and syntax construction outside the dedicated resolver phases. Reads of `package.lock` and package manifests are charged to `load`. |
| `resolve_packages`, `resolve_payload` | Package graph setup starts after loading the lockfile or observing its optional absence. It includes lock and manifest interpretation. Registry payload traversal and hashing are charged to `resolve_payload`. |
| `resolve_discovery`, `resolve_source_io`, `resolve_parse`, `resolve_collect` | Source directory walks and module probes, reads of selected and test-probed sources, syntax construction, and collection of declarations and references. |
| `resolve_imports`, `resolve_bind` | Import resolution and traversal, followed by declaration indexing and reference binding. Nested source work is charged to its own phase. |
| `resolve_test_scan`, `resolve_test_scan_hit` | Test-presence probes and the number of exact-source cache hits. The read and any parse are charged to the source phases. |
| `check`, `specialize`, `lower` | Semantic checking, generic instance discovery and checking, and checked IR construction including header bindings and layout collection. Semantic rechecking for lowering is charged to `check`. |
| `emit_c` | C emission including the writes that emit C, headers and emission metadata. `generated_files` and `generated_bytes` count those writes, including files later replaced using the cache. |
| `cache_lookup`, `cache_validate`, `cache_publish` | Finding candidate records and staging verified hits, verifying records and their dependencies, and writing cache entries. Dependency verification includes absent paths and MSVC preprocessor replay digest comparisons. |
| `toolchain`, `preprocess`, `compile_c`, `link` | Tool discovery and compiler and linker identity checks, standalone preprocessor and replay invocations, native compiler invocation, and linker or archiver invocation. Integrated preprocessing within a GCC or Clang compile remains part of `compile_c`. |
| `publish`, `cleanup`, `instrumentation`, `other` | Final output installation, staging cleanup, optional footprint scans, and remaining driver work such as argument parsing and phase setup. |

The critical path is the driver's elapsed wall interval from trace start
through the measured invocation. Every
interval is charged to its innermost phase, so all phase wall times sum to the
critical path even when phases call one another. `compiler_cpu_ns` measures the
compiler process across those same intervals. `child_cpu_ns` measures native
tools observed at the process wait boundary. Windows samples the direct tool
process and POSIX uses reaped child usage, which can include descendants reaped
by the tool. `child_samples` and `child_missing` report accounting coverage.
CPU values measure work on any core and can exceed wall time. `slow_units`
contains the ten longest native compile invocations with portable unit labels,
compile-attempt IDs, start offsets and observed child CPU. Attempt IDs distinguish
repeated labels within a build. A scheduled attempt spans launch through
ordered collection. These intervals can overlap each other and other phases,
so the driver CPU for individual scheduled attempts is `null`. The phase wall
totals use the driver's exclusive time. Cancelled attempts still contribute
to child accounting and `native_compiles_cancelled` counts their collection.

Frontend hits count restored checked outputs. Object hits count reused units.
Object and link misses count compiler and linker attempts respectively,
including builds with cache reuse disabled. A process can report completed
lookups and attempted tools before a later failure.

`sampled_peak_scratch_bytes` is the largest logical staging-directory size
observed before publication, at native tool boundaries and before cleanup.
Short-lived files between samples can escape observation. `scratch_samples`
and `scratch_failed_samples` describe coverage. `retained_cache_bytes` is the
logical size of the configured cache after staging cleanup. Both directory
measures count regular files and omit symlinks and external toolchain caches.
`executable_bytes` is the published native executable size.
`peak_compiler_resident_bytes` is the OS high-water resident set or working set
of the compiler process. It excludes tool subprocess memory. `null` indicates
an unavailable or disabled resource measurement. Keep the output and cache
paths private to the sample for consistent disk observations.

## Phase measurements

### Native specialization census

Use a retained native build with generated C. Select the index for one source
snapshot from the cache's `codegen` directory, or a historical `cg-index-*.txt`
inventory in `observed`. Omit `--index` when exactly one supported inventory is
present. Blobs under `generated` can outlive their snapshots or be shared by
several logical units. Preserve the compiler identity and build trace with the
report.

```sh
mise run bench:specialization-census -- --cache CACHE --index SNAPSHOT_INDEX > census.json
```

The census verifies the index, C and specialization-list digests and matches
the indexed owner filenames and labels to the emitted symbols. It groups
instances by definition within that snapshot and counts external bodies,
explicit inline copies, and prototypes. A consumer count represents a pair of
specialization and foreign C unit. References count only code identifiers
outside signatures, directives, quoted text and comments.
These counts describe the C backend output. Compile-time-only instances and
single-TU output without a specialization list fall outside this census.

Use the matching build trace for generated writes and C tool costs. The census
totals only `.c` bytes, including all bytes in specialization owner units. The
trace also includes metadata and any additional writes made during emission.
Report cold and warm object and frontend reuse separately. Whole-build C CPU
includes ordinary C units. Attribute timing to specific owners only when the
trace identifies those attempts or every C compile in the sample is an owner.
The [focused specialization check](../../docs/development/incremental-compilation.md#specialization-consumers)
provides such an edit sample and a clean oracle.
See the [retained compiler and application results](../evidence/observations/native-specializations.md).

### Native compile jobs

Measure the same generated nine-unit fixture with one worker, the default
limit, and two workers. Use a new output directory and a self-hosted compiler
from the revision under test. To repeat the pre-change serial baseline, pass
`--baseline-compiler PATH` with a verified executable built from the parent.

```sh
mise run test:native-jobs -- --compiler PATH --output artifacts/native-jobs
mise run test:native-jobs -- --compiler PATH --baseline-compiler PARENT --output artifacts/native-jobs-paired --samples 3
```

The runner rotates the start order between samples. Every case uses the
checked debug profile and strict floating point. It builds cold, rebuilds
unchanged against the same cache, edits one private function, and executes
each result. A fresh serial build checks the edited result. Additional controls
cover invalid settings, ordered diagnostics from two failing native inputs,
preservation of the previous executable, staging cleanup, and recovery. On
Windows the runner exercises a later preprocessing failure and restricts
worker handle inheritance. On POSIX it checks interrupted and nested builds,
a closed diagnostic stream, a live header edit, and volatile preprocessing.
A second warm build changes the job limit and must reuse the same artifacts.
Pass `--native-only` to isolate native cache behavior from frontend snapshot
reuse. This mode declares a fixed comptime input and prepares empty directories
for the native caches. Record this mode alongside the measurements.
Repeat the same rotated comparison in a separate output directory with
`--timing-only` for process-wall measurements with tracing disabled. That
mode still runs the outputs and clean oracle. Use the traced run for
cache counters and resource measurements.

`samples.json` records wall time, compiler peak resident memory, sampled peak
staging bytes and cumulative native child CPU. The trace field
`peak_native_compiles_in_flight` counts launched compiler jobs awaiting ordered
collection. It measures the occupied job slots, including children that have
exited but remain to be collected. With resource sampling enabled,
`sampled_peak_native_compiles_running` counts live compiler jobs observed at
sampling boundaries. Windows and Linux also sample during compile waits when
the host exposes a waitable process handle. `native_worker_samples` reports coverage.
`sampled_peak_native_workers_resident_bytes` is the largest observed sum of
simultaneous worker-tree resident sets on Windows and Linux. Shared pages
can count for multiple processes. `peak_native_worker_resident_bytes` is the
largest OS-reported per-worker high-water mark, collected at reap. Brief peaks
between aggregate samples can escape observation. The resource fields use
`null` where a measurement is unavailable.

Compare the two job counts with the configured limit and read
launch-to-collection intervals from `slow_units` to identify short groups and
long units. `compile_c.wall_ns` counts the driver's compile wait and collection
time. Overlapping child lifetimes can sum to more than the critical-path time.
`summary.json` records wall medians and compiler digests.

`--timings` emits one `zeo.timings.v1` JSON record on stderr, including failures.
It leaves generated artifacts unchanged. The Rust reference and the self-hosted
compiler expose different sets of counters depending on revision. Phase times
are inclusive. Generic, reflection and comptime work already appear in `check`.
Other phases cover loading, C generation, toolchain identity, native compilation,
and linking. Unattributed setup, cache serialization, filesystem publication and
process overhead remain part of total wall time. Absent counters indicate
no observed events. Cached comptime work yields no execution events.
`emit_frames` and the accumulated `emit_unit` phase are nested within `emit_c`.
For cache-enabled self-hosted builds, `c_units_emitted` counts units written
to the generated C cache, including all units in each new pack.
`c_units_reused` includes units whose cached bytes match after regeneration.
Use `generated_files` to count emission writes and `emit_c` to measure time
spent generating them.
On a checked-build snapshot miss, `semantic_units_rechecked` and
`semantic_units_reused` classify the completed semantic results against the
last valid snapshot. A private edit can affect one reported unit while the
checker processes the full input. Use `checker_invocations` and the `check`
trace phase to observe that work.
During reuse, `toolchain_identity` measures driver discovery, persistent probe
validation, and shared context creation or revalidation.
`native_dependency_validation` separately measures compile and link closure
checks. The nested `native_preprocessor_replay` phase measures running the
preprocessor and checking its output for closures that require a transcript.
`fingerprint_hash` covers file snapshots in either phase, including exact MSVC
and resolved runtime components and captured source, header, and library files.
The [static include closure decision](../../docs/adrs/0037-static-include-closure-proof-for-native-reuse.md)
describes validation without replay. `static_dependency_validations` counts
proof-based validation. `dependency_validations` counts transcript validation
and `native_preprocessor_replay` times that work. A static-only run can omit
both transcript metrics. On misses, `native_dependency_discovery` includes the
initial snapshot and capture work, counted by `static_dependency_captures` or
`transcript_dependency_captures`. `fingerprint_paths`, `fingerprint_files` and
`fingerprint_bytes` count validation across before and after passes. Older
reports may contain `fingerprint_collect` for whole-tree enumeration.
On Apple Silicon, `native_toolchain_probes` counts Apple Clang and linker
discovery attempts. `native_toolchain_probe_hits` counts reuse of a validated
probe record in a restarted process. An ambiguous or incomplete probe disables native reuse. `native_toolchain_watch_paths` counts watched toolchain
paths inspected and `native_dependency_search_paths` counts paths inspected
for Apple static lookups and their source identities. Rechecking a file's
identity or change time contributes to `fingerprint_paths`. It contributes to
`fingerprint_files` and `fingerprint_bytes` when Zeo reads and hashes its contents.
An Apple linker image hit reports `links: 0` and `reused_links: 1`.
`cache_publish` measures temporary-file writes and atomic replacement of
rebuildable cache entries. The checking portion is included in `check`.
`expanded_check` covers declaration/signature construction and function-body
checking after reflection and generic expansion. Its nested `semantic_contract`
and `semantic_plan` phases cover persistent contract fingerprinting and reuse
planning. `semantic_snapshot`, `statics_validate`, and `permissions_validate`
separate the raw checked snapshot and whole-program safety postpasses. `comptime`
continues to cover controlled evaluation and rewriting.
Native compilation time is elapsed wall time for the MSVC batch.
Warm-cache traversal is split into `generated_c_probe`, `observation_load`,
`object_integrity`, `link_input_digest`, and `final_image_publish`.
`observation_load` can overlap `check`, and `object_integrity` covers both native
objects and linked artifacts. A verified object hit has no generated-C probe or
object-observation load, and its integrity digest is reused instead of appearing
again under `link_input_digest`. These phases can therefore be absent or contain
only miss and explicit native-input work. `cache_publish` remains nested inside
operations that publish cache entries. All phase durations are inclusive and
accumulated across calls. Adding overlapping phases double-counts time. Their
counters report successful files and bytes already read, plus calls where a
missing file is a normal cache miss. Instrumentation counts existing filesystem
reads.

Read artifact hashes alongside reuse counters. Checked semantic state follows
the Zeo executable identity. Native objects and images have separate identities
based on exact generated C, profile and artifact settings, debug location,
validated native tools and verified native inputs. A byte-distinct compiler
can recheck and still reuse the same native artifacts. Report conservative
rebuilds when tool or dependency identity is unavailable. See the
[incremental build verification guide](../../docs/development/incremental-compilation.md)
for correctness controls.

## Regression controls

```sh
mise run test:bench:build-trace
mise run test:build-trace -- --compiler target/zeo-dev --output artifacts/trace-regression
```

The regression task uses exit-status oracles for traced and trace-disabled cold and warm builds,
an edit to a native source file, and a failure that preserves the previous
executable. A deep expression fixture exercises C emission and executes a
package build with both arithmetic association directions and a long conditional chain. It preserves
the trace and process logs.

On Windows x64 with the default MSVC toolchain, run the batch path regression
with an ASCII scratch path whose absolute length is at most 96 characters.
This keeps the driver's UTF-8 byte count equal to MSVC's UTF-16 path length.

```sh
mise run test:incremental-build -- --msvc-batch-paths --compiler PATH --work target/batch --output artifacts/batch-paths
```

The checked debug fixture places nine generated units under output parents
of 100, 101, 106, 107 and 145 characters. MSVC counts the full generated path when it
opens a source or preprocessor output. The former nested staging directory
made the `.i` path reach 260 characters at the 101-character parent. The driver
uses an extended-length `/Fi` path when a batch output would reach that limit.
Windows host builds use a compact staging nonce to leave room for generated
source basenames. With the compact nonce, a batch output reaches the threshold
at a 107-character parent. The test compares warm validation CPU time across
that boundary to detect a fallback to portable hashing. It compares generated
C digests, executable behavior and process counts through cold builds, warm
reuse and Zeo edits. A native header edit changes the program's exit status,
and a fresh build checks the edited cached build's result. The regression also
checks that a preprocessing failure reports the individual diagnostic and
preserves the previous executable.

On Windows x64, run the bounded native cache regression with a supplied
self-hosted compiler and a fresh output directory.

```sh
mise run test:native-cache -- --compiler build/zeo-dev.exe --output artifacts/native-cache-test
```

The fixture executes cold, warm and clean builds. It exercises a proven
transitive quoted include chain, macro-include replay, a new header shadow,
proof corruption, toolchain environment and compiler selection changes,
build flags, and recovery from missing or modified output.

Add `--native-replay-only` to test parallel final replay for native sources.
The fixture checks exclusive stdout and diagnostics while two replay children
overlap, then checks ordered failures, retained output, warm reuse, and a
private C edit against a clean build. Additional controls restore an absent
header and a header timestamp during the second replay group, and check that
a descendant holding captures is retired on cancellation and writer timeout.
With LLVM LLD installed, `--native-replay-lld` also checks warm debug
publication with an active generated proof and preservation of the prior
debug PDB on a rejected build.

The native input guard control creates file symlinks on the output volume.
Use a volume that supports file symlinks and enable Windows Developer Mode
or run with the Create symbolic links privilege. Pass `--input-guard-only`
to exercise direct shadow creation and dangling links in search roots and
quoted-include parent directories on their own.

Add `--staged-libraries-only` to exercise explicit and package-provided MSVC
libraries in small programs. The test requires an unchanged image and link
hit with intact metadata, then changes the library without recompiling the Zeo
object. It compares the edited executable with a clean build through their
exit status and checks recovery from corrupted or missing link metadata.
It also checks loose-source link reuse with each stack option, PDB metadata
and artifact recovery, and valid shipping reuse without a PDB. A new earlier
implicit candidate or junction forces a link miss. An uncovered implicit
library leaves the executable usable without a link record. Staged shared
links continue to relink. The fixture checks replacement of an existing
executable when its output directory is a guarded ancestor, with the prior
PDB intact. It also checks executable publication when a guard prevents
publication of the link record.

Use `--link-guard-only` for the native guard control. It measures handle
counts and acquisition time with the configured SDK, attempts a late
replacement while guards are live, and checks release, physical file identity,
new shadows, junctions and uncovered entries. It checks case-distinct SDK
paths when the host permits a case-sensitive test directory. Optionally pass
`--link-transcript PATH` to verify
coverage of absolute library paths in a retained MSVC transcript.

On Windows and Linux, the focused digest probe builds a small package with the
production digest adapter and the locked compiler dependencies. It checks
fallback before a content open, read errors after a host open attempt, pipe
ownership, and the running image digest. Linux also checks symlink resolution,
interrupted reads, and replacement between path lookup and open. The Linux
image controls cover missing and failing SHA-256 providers, replacement
before and during a read, and byte edits that preserve size and mtime.
Windows checks that a substituted file cannot stand in for the mapped running
image.

```sh
mise run test:native-digest -- --compiler PATH --package-cache compiler/.zeo-packages --output artifacts/native-digest-test
```

On Linux with OpenSSL 3 available, measure five paired fresh-process reads
of the same 86 MiB probe image built with the iteration profile. The task
verifies both digests against an independent reader and records phase and
process wall times in
`running-image/timings.json`. Use the ordinary program latency benchmark to
measure whole compiler checks and builds.

```sh
mise run bench:running-image-digest -- --compiler PATH --package-cache compiler/.zeo-packages --output artifacts/running-image-digest
```

## Scaled frontend fixture

Compare two self-hosted executables on the same generated package with 24
functions that each match a 48-variant enum. Every function must select the
right result for the first, middle and last tag. Use new work and output
directories.

```sh
mise run test:incremental-build -- --scaled --compiler PATH --baseline-compiler BASELINE --work target/scaled-match --output artifacts/scaled-match
```

The runner records three fresh-process checks and one cold C export per
compiler. The native sequence measures a cold build, an unchanged build, a
private body edit, an observed signature edit and an exact revert. Native
builds use the debug profile, system linker, runtime checks and strict float
mode. Fresh builds provide an oracle for the edited executables and their
generated units. The paired runs compare emitted C and the non-exhaustive
match diagnostic. Omit `--baseline-compiler` for a single compiler run.

The fresh frontend control uses 193 generated translation units and more
than 1,000 checked shards. It records cold, first unchanged, and steady C
exports, then copies the authoritative cache files and verifies that the
copied cache emits identical C. On Windows, the candidate must use checked
and generated packs. The control damages both kinds of pack, removes a
checked pack, truncates a generated pack, and checks recovery when an intact
pack disagrees with the unit digest in its index.

```sh
mise run test:incremental-build -- --fresh-frontend --compiler PATH --baseline-compiler BASELINE --work target/fresh-frontend --output artifacts/fresh-frontend
```
