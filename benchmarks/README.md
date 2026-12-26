# Reproducible measurements

For the pinned Rust compiler baseline and candidate comparison, see the
[compiler differential](compiler-differential.md).

For native Clang and Wasm backend optimization quality, run the
[Clang, wasm-opt and Node WebAssembly comparison](optimizer-quality.md).

For read-only Wasm grant checks and steady-state file I/O, see the
[single-module policy benchmark](policy-io.md).

For language-server startup, diagnostics, cancellation and memory, use the
separate [editor benchmark](lsp.md); it requires no native C toolchain.

For WASI component command build, size, and startup comparisons with equivalent
C, use the [WASI command benchmark](wasi-command.md).
For a custom WIT export and equivalent C binding comparison, use the
[custom WIT benchmark](wasi-custom.md).
For a matched WASI HTTP service and concurrent request comparison, use the
[HTTP service benchmark](wasi-http-service.md).
  A separate [TCP readiness probe](fixtures/wasi-tcp/README.md) exercises
  the socket operations needed by an asynchronous WASI HTTP reactor.
The [WASI preview release budget](wasi-release-budget.md) checks these three
reports against measured two-host limits.

For matched Zeo, Rust, and Go compiler-latency measurements, use the separate
[build-equivalence corpus](build-equivalence.md). It generates the same package
graph and edit scenarios for all three languages and does not mix those results
with runtime-equivalence measurements.
For native reuse across compiler restarts, see [Warm native scaling](#warm-native-scaling).
For clean and incremental builds of the self-hosted compiler, see [Compiler self-build](#compiler-self-build).
For paired release builds of the Rust compiler, see [Rust compiler build](#rust-compiler-build).
For cold and warm Lean proof checks, see [Lean verification](#lean-verification).
For direct C++ header imports versus a handwritten C ABI adapter, use the
[C++ interop benchmark](cpp-interop.md).

For a mixed C++17 / prebuilt-asset / float game-loop workload measuring incremental
rebuilds and `strict` vs `fast` floating-point iteration parity, use the
[mixed C++/float game-loop benchmark](game-loop.md).

Run from an ordinary terminal with the C toolchain installed:

```sh
mise run bench -- --output build/bench-build --notes "Describe background load and power conditions"
```

The task builds the release Zeo compiler and configures installed x64 MSVC tools
on Windows before starting the benchmark runner. Neither setup nor the Rust
compiler build is included in benchmark timings. It selects the compiler path
for the host automatically and forwards arguments to `benchmarks/run.ts`.
For direct measurement commands, prefix the documented command with
`mise run toolchain --`; this configures the same native environment without
rebuilding Zeo. Use `mise run build:release` when a fresh compiler is needed.

The core and specialty benchmark runners use Node 25 and its standard library.
Use a new output directory to preserve existing results.
A compiler or executable failure produces a nonzero exit status and
a JSON report, including process-launch errors. Invalid configuration aborts
setup. Unavailable host metadata is recorded explicitly rather than inferred.
Use `--samples`, `--profiles`, `--cases`, and `--timeout` to select explicit run
conditions. Default build profiles are debug, iteration, and shipping, with
three samples per case. Runtime safety checks stay on for all profiles.
`--prime-compiler PATH` uses a distinct compiler only for each warm sample's
independent cache priming run; the required `--compiler` remains the measured
restarted process. Reports retain both executable paths and SHA-256 hashes.

The fixed starting fixture has two handwritten source files in two modules.
It returns 42. Private and signature edits preserve that oracle. Each warm
sample gets an independently primed persistent cache and a restarted compiler;
the priming run is reported separately. Cold means an empty Zeo cache, not an
empty filesystem cache. The timer starts after the source edit is written and
stops after executable process creation, including required linking and output
publication. The executable must then return its expected result. Process launch
time is an operating-system process-creation measurement, not first user code.

Reports record host/disk/power information, native compiler version, compiler
hash, exact command/options, source hashes and scale, per-sample wall time,
phase times, artifact changes, and raw reuse explanations. Background load is a
required operator note. Runtime executable output is retained for verification.
The aggregate shows medians and maxima, not a statistical confidence claim.

## Performance history

`mise run bench` and `mise run bench:acceptance` preserve each produced report,
including failed acceptance runs, in the append-only
[history](history.jsonl) and refresh the [trend tables](history.md). Raw
hash-named JSON reports are written locally under `benchmarks/reports/` (and
ignored via `.gitignore` so transient dumps stay untracked); commit
`benchmarks/history.jsonl`, `benchmarks/history.md`, and any named baseline
reports (such as `benchmarks/reports/cpp-interop-*.json` or
`benchmarks/results/*.json`) with the change measured.

Record an existing report or refresh the tables with:

```sh
mise run bench:history -- record build/benchmark/report.json --label "Describe the change" --compiler-revision COMMIT
mise run bench:history -- render
```

Use `--partial` when preserving an intentionally interrupted corpus run. Unknown
historical compiler revisions stay unknown. Automatic recording captures the
checkout revision separately from the measured executable's hash; it does not
claim that an arbitrary prebuilt executable came from that checkout.

Comparable series require matching source, fixture/harness inputs where recorded,
native environment, selected native variant, compiler timing mode, profile,
scenario and timing definition. Raw samples and failures remain available,
including regressions. Cold compiler duration and edit-to-launch duration are
distinct metrics. Check environment notes and sample counts before interpreting
a downward trend; these short runs do not establish statistical confidence.
Warm samples primed by the measured compiler are separate from cross-revision
samples primed by a byte-distinct compiler; compiler revisions remain comparable
within either priming relationship. If an archived report is unavailable or
fails its content-hash check, its retained samples and failures render under a
separate unverified-priming identity rather than either verified relationship.

New small-fixture runs capture fixture edits, native helpers, harness hashes and
timeout, variant, and compiler timing settings before measurement. Input schema 2
records raw file hashes by sorted, slash-separated repository paths. Its shared
inventory scans nested benchmark sources, helpers, native code, templates and
fixture inputs under `benchmarks/` and `scripts/benchmarks/`. Keep documentation,
logs and measurement output in their designated directories so those files stay
out of the input inventory. The selected fixture also has its own fixture-relative
hashes. Moving an input changes its identity even when its content stays the same.

Legacy input identities retain their own comparison series. History entries are
logically append-only. Atomic file replacement preserves earlier entries if a
write is interrupted. Run `mise run test:bench:identity` to check the inventory,
manifest compatibility and history handling without building a compiler.
An operating-system lock prevents simultaneous writers and releases on process
exit. Ctrl+C preserves available checkpoint reports as partial runs; a forced
kill may require the explicit `record --partial` command above.

## Warm native scaling

Build the release compiler and run the benchmark from the repository root on an
otherwise idle host.

```sh
mise run build:release
mise run toolchain -- node benchmarks/native_warm_curve.ts --compiler target/release/zeo --output build/native-warm-curve --notes "Describe background load and power conditions"
```

On Windows use `target/release/zeo.exe`. On Apple Silicon pass
`--require-apple-reuse` to require one persistent Apple Clang probe hit and
linked-image reuse on every warm run. Each of the four pure Zeo projects uses a
fresh cache and emits 2, 11, 51, or 101 C units. The compiler runs in iteration
mode with runtime checks enabled. The harness runs every output separately and
requires exit status 42. It saves each build's counters, inclusive phase times,
wall time, source hashes, and compiler identity. It reports the third warm run
at every size and the median, using ten warm restarts at 101 units by default.
Compiler setup and executable execution are outside the build timings.

## Compiler self-build

See [self-build measurements](self-build-baseline.md) for host budgets,
cache experiments and the most expensive compiler stages.

Run from the repository root with a prebuilt self-hosted `zeo-dev` seed and a
hydrated package cache containing the exact Core and Std releases in
[`compiler/package.lock`](../compiler/package.lock). Use a seed that supports
the current compiler package and the serial native driver. Supply its SHA-256
and the full source commit recorded by the seed build. The harness verifies
the digest and checks the seed's build identity and offline fetch support.
The source revision you supply describes the seed's provenance. Use the
revision from its build receipt.

```sh
mise run bench:self-build -- --seed /path/to/zeo-dev --seed-sha256 SHA256 --seed-revision COMMIT --package-cache /path/to/packages --output build/self-build-run --notes "Describe background load and power conditions"
```

On Windows x64 use `zeo-dev.exe`, Git, `tar`, MSVC C++ Build Tools and the
Windows SDK. The task configures the x64 toolchain. On Linux x64 use Git,
`tar`, a native C compiler and its system linker. For WSL2 put the output on
the Linux ext4 filesystem, for example under the Linux home directory. The
harness validates the mounted filesystem containing its scratch directory.
On macOS arm64 use Git, `tar` and the current Command Line Tools or Xcode
selection with a macOS SDK. Set `CC` to select a single native driver
executable. The harness rejects cache wrappers and script drivers and sets
`CCACHE_DISABLE=1`. On macOS it resolves system compiler shims through
`xcrun` and revalidates the selected compiler and its digest. The report
records compiler and linker identities, applicable SDK versions, and hashes
of relevant native environment values, including ordered search paths,
deployment settings and flags. For comparisons use the same tool versions,
SDK, seed provenance, and host configuration.

Each invocation takes its compiler and runtime sources from Git `HEAD` with
LF archive conversion and starts with a new output directory. A subprocess
stages only the registry package versions named by the lockfile and rejects
links within those trees. The seed verifies the staged contents offline.
Seed construction,
source and package staging, offline validation, edit writes, and the executable
checks are outside timed wall time. An isolated scratch directory holds the
source copy, cache and build outputs. The harness adds a deterministic marker
to the scratch compiler's existing build identity so it can distinguish its
output from the seed. The five samples run in order with separate seed
processes and the same target, output path, cache path, and working directory.

| Sample | Source and cache |
| --- | --- |
| Fresh | Baseline with the identity marker, absent output, empty Zeo and toolchain cache state. |
| Unchanged | Same bytes and the cache and executable from the fresh build. A verified executable can keep the same hash. |
| Private edit | Change the private manifest parser identity constant, which changes a reported value without changing its type or public declarations. |
| Public edit | Keep the private edit and add a `Text` argument to the exported language-surface function. Both callers pass the marker that the function returns. |
| Revert | Restore the exact fresh sample source bytes and keep the accumulated cache. Reuse of the original executable is valid. |

Every sample builds `compiler/package.toml` with target `zeo-dev`, the
iteration profile, strict float mode, the system linker, and runtime checks
enabled. The serial native driver uses one native compilation worker. Cold
refers to Zeo caches. The operating system's file cache is left to the host.
Each sample measures seed process launch through completion, including output
publication. The harness requires successful exit, verifies the executable's
digest and reported path and markers, and compares the independent
`guide --format json` language-surface field to the expected value. The
rebuilt compiler also compiles a loose Zeo program which must return 42.
Those checks use separate output and cache paths.

Timed invocations use `--timings --explain`. Reports keep the compiler's
cache and work counters, observed link outcome, object miss reasons and
checked-manifest reuse. The per-sample stderr logs preserve the complete
explanation, including diagnostics and fallback details. Matching binary
hashes alone establish output equality.

The default build deadline is 1,800 seconds per sample. Use
`--timeout SECONDS` to set a limit from 1 to 86,400 seconds. The harness gives
archive, offline validation, and oracle processes shorter deadlines. Package
staging is cancellable and has a 120-second deadline.
A failure stops the sequence,
retains the diagnostic logs and writes a failed `report.json`. The report
stores source and package hashes, the seed identity, tool versions, worker
count, options, sample cache states and output identity checks. Its command
uses paths relative to scratch. Raw subprocess logs can include local paths.
Scratch is removed on completion. Use `--keep-scratch` to retain it for
investigation. Use one invocation per independent five-sample series and
compare corresponding scenarios on the same host.

Run `mise run test:bench:self-build` for the fast sequence, unchanged-hit,
stale-output, timeout and failed-oracle controls. The controls simulate build
results. Run the benchmark with a real seed for host qualification.

## Rust compiler build

Run the opt-in comparator from a clean checkout with the pinned
Node and Rust tools, and a host C SDK. Use installed x64 MSVC Build Tools and
the Windows SDK on Windows, a native C toolchain on Linux or WSL2, and the
selected Xcode or Command Line Tools SDK on macOS. Use a native filesystem for
the checkout and output, including an ext4 location on WSL2. Populate Cargo's
source cache ahead of time if needed.

```sh
mise exec -- cargo fetch --locked
mise run bench:rust-compiler -- --output build/rust-compiler-run --samples 3 --jobs 1 --timeout 1800
```

Use a new output directory. The defaults are three pairs, one Cargo worker, and
a per-build deadline of 1,800 seconds. Use matching job counts and standard
host Cargo settings when comparing runs. Clear nonempty Rust flag and Cargo
profile overrides from the environment and Cargo configuration before running.
Each pair builds `cargo build --release
--locked --offline -p zeo --bin zeo` with the default features and a new target
and intermediate build directory. The warm sample follows `cargo clean -p zeo
--release` inside that pair's target. The harness disables rustc wrappers and
incremental compilation. OS file caches and Cargo's downloaded sources remain
available throughout.

Wall time covers each Cargo subprocess through exit and output capture. Toolchain
setup, source downloads, the targeted clean, and the output checks occur outside
the measured interval. For both samples, Cargo must report a rebuilt Zeo
library and executable with the default release settings, including optimization
level 3. It must also report new dependency artifacts for the empty target and
reuse of the same dependency artifacts for the warm target. Each new binary must
report its own path through `--build-info`, compile `examples/atomics.zeo`, and
produce a program that exits with status 42.

`report.json` records raw wall seconds, Cargo and rustc identities, source and
executable digests, and Cargo's reported library and binary profiles. It stores
hashes of active Cargo config files, the directories used to resolve their
relative paths, and relevant toolchain and linker environment values. The harness
removes the scratch target after each pair, with up to three
retries for transient filesystem errors. It reports cleanup failures alongside
any earlier failure and writes a bounded `failure.log` for failed subprocesses
and their validation. Raw logs may include local paths. Run the mocked controls
with `mise run test:scripts`. The controls do not compile Rust.

## Native test scaling

From the repository root, build the release compiler and run the benchmark on an
otherwise idle host.

```sh
mise run build:release
mise run toolchain -- node benchmarks/zeo_test_scaling.ts --compiler target/release/zeo --output build/test-scaling --notes "Describe background load and power conditions"
```

On Windows use `target/release/zeo.exe`. The output directory must be new.
The benchmark generates ten modules with ten `core.testing.expect` cases each.
Before timing, `zeo fetch` validates the checked-in lockfile for `zeo-core` 0.2.7
and downloads the package to an isolated store. Pass `--package-cache DIR` to
reuse a store whose contents `zeo fetch` can verify against that lockfile.

Every sample starts a fresh `zeo test --locked --profile debug --jobs 8` process.
Wall time includes discovery, build and execution. The cold run starts with an
empty build cache. Three warm full runs precede the first and two repeat
`--filter mod_0_case_0` runs. The last full run follows one module edit that
preserves the assertions. The benchmark verifies the exact 100 or one passing
cases and checks the lockfile after every run. `summary.json` and the command
logs retain individual timings, the warm median, input hashes and the final
`workspace/build` footprint.

## Lean verification

Supply Rust `zeo` and self-hosted `zeo-dev` binaries built from the revision
under measurement. Use the pinned Lean installation and run from the repository
root on an idle host. Append `.exe` to both compiler paths on Windows.

```sh
mise run lean:setup
mise run bench:verify-lean -- --rust target/release/zeo --self-hosted target/zeo-dev --output target/lean-timing --samples 3 --notes "Describe background load and power conditions"
```

The task uses the existing Lean resolver, including `ZEO_LEAN_BIN` when set.
It checks the [occupancy example](../examples/verified-occupancy) with the same
Lean executable and the checked-in property proof and witness on every run.
The verification profile is `iteration` with runtime checks enabled.
Each sample requires a successful `verify check`, matching hashes for the
compiler, Lean executable, source, law set and proofs, and the Lean audit
entries for both source theorems and the translation theorem.
The task accepts a new output directory and defaults to one pair per compiler.
`--timeout` sets the deadline per compiler invocation in seconds (default 300).

Every pair gets its own empty `TMPDIR`, `TMP`, and `TEMP` directory. Cold starts
with no support cache there. Warm repeats the check in a new process using the
same temporary directory and a new proof output directory. The support reuse
counter records whether the warm process found and used cached modules. The
current pinned Windows installation has a 23,648-byte `Init.olean`, below
the self-hosted verifier's 65,536-byte support-cache threshold, so cold and
warm runs there both compile the support modules. The task preserves the
temporary and proof output directories. OS page caches remain in their normal
state. The wall clock covers the verifier process
through exit and cleanup. Compiler builds, native toolchain setup, Lean pin
resolution and the benchmark's check of the published report run outside it.

The [Rust verifier](../src/tools/cli/verify.rs) generates the model, obligations
and translation inputs from the checked program, then [copies and hashes](../src/tools/cli/verify/lean.rs)
the selected Lean installation files and builds the embedded support modules.
The [self-hosted generator](../compiler/src/driver/verify_inputs.zeo) produces
the corresponding inputs, and its [Lean driver](../compiler/src/driver/verify_lean_tool.zeo)
uses the installation in place for an ordinary full installation. It uses a
snapshot for small installations or a path containing the host's path-list
delimiter. It can reuse support `.olean` files from the selected temporary
root. Both verifiers check installation identity again before publishing.

The task sets `ZEO_VERIFY_TIMINGS=1`. Completed phases emit
`zeo.verify.timings.v1` JSON lines on stderr with elapsed nanoseconds and
phase-specific counters.

| Phase | Measurement |
| --- | --- |
| `snapshot_copy` | Time spent creating the private Lean installation copy and its logical bytes written. The in-place path reports zero bytes. |
| `installation_hash`, `installation_revalidate` | Initial installation scan and file hashing, and the final rescan and hashing. The Rust initial digest reads the copied files. The self-hosted scan combines enumeration and hashing. |
| `support_compile` | Accumulated time for Lean support compile calls, with counts of compiled and reused modules. Rust compile calls also stage their source and check the output. |
| `generated_inputs` | Staging and compiling the generated `Model` and `Obligations` modules. |
| `source_proof`, `translation_proof` | Checking and auditing the source proofs and checked-IR translation proofs, respectively. The translation phase includes compiling its generated input modules. |

The report retains wall times, phase times, counters, executable and fixture
hashes, host metadata and medians by compiler and cache state. Diagnostics and
the actual proof reports are in each sample directory. Wall time also covers
work outside the listed phases, including generating the Lean inputs,
validating the pin, manipulating cache files and publishing verification
artifacts. Compare the phase and wall times on each host with its own baseline.

## Self-hosted native build trace

On Windows x64, run the bounded native cache regression with a supplied
self-hosted compiler and a fresh output directory.

```sh
mise run test:native-cache -- --compiler build/zeo-dev.exe --output artifacts/native-cache-test
```

The fixture executes cold, warm and clean builds. It exercises a proven
transitive quoted include chain, macro-include replay, a new header shadow,
proof corruption, toolchain environment and compiler selection changes,
build flags, and recovery from missing or modified output.

On Windows, the focused digest probe builds a small package with the production
digest adapter and the locked compiler dependencies. It checks the portable
fallback before open, read errors after a host open attempt, and a named pipe
with one client connection.

```sh
mise run test:native-digest -- --compiler build/zeo-dev.exe --package-cache compiler/.zeo-packages --output artifacts/native-digest-test
```

Run from the repository root with a self-hosted `zeo-dev` built from the
revision under measurement. Append `.exe` on Windows. Supply a locked package
store with `--package-cache` when tracing a manifest that needs dependencies.

```sh
mise run bench:build-trace -- --compiler target/zeo-dev --output artifacts/atomics-trace --resources --progress -- examples/atomics.zeo --profile iteration --runtime-checks on
mise run bench:build-trace -- --compiler target/zeo-dev --output artifacts/trace-overhead --overhead --samples 5 -- examples/atomics.zeo --profile iteration --runtime-checks on
mise run test:bench:build-trace
mise run test:build-trace -- --compiler target/zeo-dev --output artifacts/trace-regression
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
The toolchain setup, executable check and log analysis occur outside the timer.
The process-wall measurement includes compiler startup, diagnostics and trace
serialization. `--timeout` sets the deadline per invocation in seconds
(default 300). The task reports starts and elapsed time and preserves
`stdout.log`, `stderr.log` and `summary.json`. At the deadline it terminates
the process group on Unix and uses `taskkill /T /F` on Windows. When `taskkill`
fails or times out, the Windows fallback kills the compiler process, and its
descendants can continue running.
`--progress` also records rate-limited compiler phase updates in stderr. Run an
appropriate executable oracle separately for each workload. The regression task
uses exit-status oracles for traced and trace-disabled cold and warm builds,
an edit to a native source file, and a failure that preserves the previous
executable. It keeps the same evidence streams.

For an individual native `build` or `emit-c INPUT -o OUTPUT` invocation, set `ZEO_BUILD_TRACE=1`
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
| `load`, `parse` | Resolver and source I/O, with syntax construction charged separately each time it runs. |
| `check`, `specialize`, `lower` | Semantic checking, generic instance discovery and checking, and checked IR construction including header bindings and layout collection. Semantic rechecking for lowering is charged to `check`. |
| `emit_c` | C emission including the writes that emit C, headers and emission metadata. `generated_files` and `generated_bytes` count those writes, including files later replaced using the cache. |
| `cache_lookup`, `cache_validate`, `cache_publish` | Finding candidate records and staging verified hits, verifying records and their dependencies, and writing cache entries. Dependency verification includes absent paths and MSVC preprocessor replay digest comparisons. |
| `toolchain`, `preprocess`, `compile_c`, `link` | Tool discovery and compiler and linker identity checks, standalone preprocessor and replay invocations, native compiler invocation, and linker or archiver invocation. Integrated preprocessing within a GCC or Clang compile remains part of `compile_c`. |
| `publish`, `cleanup`, `instrumentation`, `other` | Final output installation, staging cleanup, optional footprint scans, and remaining driver work such as argument parsing and phase setup. |

The driver waits synchronously for each native tool. The critical path is its
elapsed wall interval from trace start through the measured invocation. Every
interval is charged to its innermost phase, so all phase wall times sum to the
critical path even when phases call one another. `compiler_cpu_ns` measures the
compiler process across those same intervals. `child_cpu_ns` measures native
tools observed at the process wait boundary. Windows samples the direct tool
process and POSIX uses reaped child usage, which can include descendants reaped
by the tool. `child_samples` and `child_missing` report accounting coverage.
CPU values measure work on any core and can exceed wall time. `slow_units`
contains the ten longest native compile invocations with portable unit labels,
compile-attempt IDs, start offsets and CPU measurements. Attempt IDs distinguish
repeated labels within a build. Those intervals are already included in the
phase totals.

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

`--timings` emits one `zeo.timings.v1` JSON record on stderr, including failures.
It does not change generated artifacts. Phase seconds are inclusive: generic,
reflection, and comptime work occur inside `check`; do not add them to `check`.
Other phases cover loading, C generation, toolchain identity, native compilation,
and linking. Unattributed setup, cache serialization, filesystem publication and
process overhead remain part of total wall time. Absent counters mean no events
were observed in that process; cache hits do not pretend to rerun comptime work.
`emit_frames` and the accumulated `emit_unit` phase are nested within `emit_c`.
The `c_units_emitted` and `c_units_reused` counters distinguish generated text
from checked-unit codegen cache hits.
During reuse, `toolchain_identity` measures driver discovery, persistent probe
validation, and shared context creation or revalidation.
`native_dependency_validation` separately measures compile and link closure
checks. The nested `native_preprocessor_replay` phase measures running the
preprocessor and checking its output for closures that require a transcript.
`fingerprint_hash` covers file snapshots in either phase, including exact MSVC
and resolved runtime components and captured source, header, and library files.
For statically proven compile closures (ADR-0037),
`validate_batch` verifies deduplicated file digests, root search order, source
directory identity, and local shadow absence witnesses without invoking
`cl.exe /P`, incrementing `static_dependency_validations` (leaving
`dependency_validations` and `native_preprocessor_replay` absent when no unit
requires preprocessor replay). Units that fall back to controlled `/P`
transcripts record `transcript_dependency_captures` on discovery and
`dependency_validations` on reuse. On an
object miss, the initial dependency snapshot, static proof or transcript
capture run under `native_dependency_discovery`, recording
`static_dependency_captures` or `transcript_dependency_captures`, so
discovery-time hash work is nested there.
`fingerprint_paths`,
`fingerprint_files`, and `fingerprint_bytes` count content validation across the
before/after passes. Older reports can also contain `fingerprint_collect` from
the retired whole-tree enumerator; current closure validation does not enumerate
unused SDK directories.
On Apple Silicon, `native_toolchain_probes` counts Apple Clang and linker
discovery attempts. `native_toolchain_probe_hits` counts reuse of a validated
probe record in a restarted process. The probe checks the ordered include search
report against Clang's typed driver arguments. An ambiguous or incomplete report
disables native reuse. Apple Clang validation shares file digests
across generated and handwritten C units within one build. For generated C,
the static proof also shares literal include and header-query lookup results
within each validation pass. It rechecks path topology before publication and
uses transcript replay for unsupported cases such as framework headers or
macro-generated lookups. `native_toolchain_watch_paths` counts watched toolchain
paths inspected and `native_dependency_search_paths` counts paths inspected
for Apple static lookups and their source identities. Rechecking a file's
identity or change time contributes to `fingerprint_paths`. It contributes to
`fingerprint_files` and `fingerprint_bytes` when Zeo reads and hashes its contents.
An Apple linker image hit reports `links: 0` and `reused_links: 1`.
`cache_publish` measures temporary-file writes and atomic replacement of
rebuildable cache entries; the checking portion is included in `check`.
`expanded_check` covers declaration/signature construction and function-body
checking after reflection and generic expansion. Its nested `semantic_contract`
and `semantic_plan` phases cover persistent contract fingerprinting and reuse
planning. `semantic_snapshot`, `statics_validate`, and `permissions_validate`
separate the raw checked snapshot and whole-program safety postpasses; `comptime`
continues to cover controlled evaluation and rewriting.
Native compilation time is wall time for the MSVC batch, not summed worker time.
Warm-cache traversal is split into `generated_c_probe`, `observation_load`,
`object_integrity`, `link_input_digest`, and `final_image_publish`.
`observation_load` can overlap `check`, and `object_integrity` covers both native
objects and linked artifacts. A verified object hit has no generated-C probe or
object-observation load, and its integrity digest is reused instead of appearing
again under `link_input_digest`; these phases can therefore be absent or contain
only miss and explicit native-input work. `cache_publish` remains nested inside
operations that publish cache entries. All phase durations are inclusive and
accumulated across calls, so overlapping phases must not be summed. Their
counters report successful files and bytes already read, plus calls where a
missing file is a normal cache miss; instrumentation performs no additional
filesystem reads.

Artifact changes describe content hashes, while compiler counters/explanations
describe work performed. Identical output bytes do not prove that compilation
was skipped. Compiler identity changes invalidate prior cached verdicts. Native
reuse supports both MSVC and depfile-enabled GCC/Clang toolchains; unknown
toolchains without validated identity or dependency discovery conservatively
rebuild native objects. Report unknown-toolchain fallbacks rather than
interpreting a correct executable as evidence of reuse.

Checked semantic state always follows the Zeo executable identity. Native
objects and links use separate versioned identities based on exact generated C,
profile and artifact settings, debug location, validated native toolchain, and
verified object/link inputs. A byte-distinct compiler may therefore recheck the
program while reusing native artifacts only when all of those backend inputs
match.

The small fixture is infrastructure validation. It does not establish the
aggregate corpus performance targets in [Core Value 3](../docs/core-values.md#3-fast-sound-incremental-compilation).

For the experimental freestanding Wasm32 emitter and the default C backend,
see the [direct Wasm comparison and measured fixtures](../docs/architecture/toolchain-internals.md#spike-measurements).
The harness runs each Wasm oracle in a Node worker. Use `--timeout SECONDS`
to change the default 300-second deadline per invocation.

## Runtime byte benchmarks

Run `mise run toolchain -- node benchmarks/runtime_map.ts PATH_TO_ZEO` to
measure `std.map.get` with 8, 24, 256 and 16,384-byte keys. Each shipping
build alternates hits and misses in a one-entry map and verifies the hit count.
The median of five processes includes amortized process startup and map setup.
Use an idle host for timing comparisons.

For isolated helper timings, compile `benchmarks/runtime_bytes.c` as an
optimized C11 program and run it. To measure the generated UTF-8 validator,
run `zeo emit-c examples/text.zeo -o build/utf8-unit.c` first, then compile
`benchmarks/runtime_utf8.c` with `build` on the include path. The UTF-8
driver checks both the generated validator and the WIT adapter's validator.

## Workloads and acceptance

- [Bounded parser](parser.md): validated text and typed parsing failures.
- [Containers, serialization and dispatch](containers.md): generic storage,
  schema generation, static calls and manual/dynamic dispatch comparisons.
- [Scoped services](services.md): cancellation, borrowed I/O, explicit task
  storage, shutdown and parallel CPU workers.
- [Bytecode VM](vm.md): bounded dispatch and explicit guest storage.
- [VM iteration follow-up](vm-iteration.md): Windows linker reference elimination,
  alternating runtime pairs, and frozen private-edit results.
- [Frozen corpus evaluation](acceptance.md): source hashes, fixed weights,
  statistical treatment, acceptance criteria and reproducible results.

Saved reports use `<repo>` for the checkout and `<home>` for the user profile. Windows tool paths can begin with `<program-files>` or `<program-files-x86>`. Substitute local directories when replaying a recorded command.
