# Verify incremental compilation changes

Use [the incremental compilation decision](../adrs/0044-incremental-compilation.md)
to identify the reused computation, its observed inputs, and its consumers.
Use the [native cache protocol](../../.agents/skills/verify-native-cache-protocol/SKILL.md)
for changes to native caching, dependency revalidation, link slots, or output
publication.

1. Prepare a small fixture that exercises the boundary and establish a clean
   oracle. Run an unchanged warm control, a private edit, and an edit that
   changes an observed dependency. Compare diagnostics, exit status and
   observable behavior with fresh outputs for the same inputs.
2. Record which checks, generated units, tool invocations, and links actually
   ran. Verify the warm control reuses the intended results. For publication
   changes, interrupt the build and verify recovery and prior output validity.
3. Qualify representative applications and the compiler on Windows, Linux
   including WSL2, and macOS. Measure cold, unchanged, edited and reverted
   runs under comparable host, tool, flag and cache conditions. Report
   fresh-process check and linked-build times separately.

Use the [benchmark methodology](../../benchmarks/docs/methodology.md) for sample
selection and comparable measurements. Compare iteration and shipping runtime
under the same safety settings. Report missing coverage and keep results with
the benchmark output.

Use the [ordinary program latency suite](../../benchmarks/docs/incremental-latency.md)
to measure the five cache states with a one-file program and a multi-module app.
Its separate timing and trace cycles show process startup, validation costs,
and the work invalidated by each edit.

Keep separate observations for a compiler restart, a private body edit,
changes to exported signatures or layouts, specialization dependencies,
comptime inputs, and caller-observed async frame facts. A changed lifetime
or thread-permission contract can require a safety recheck even with identical
machine layout. A clean debug build and a failing check establish different
baselines from a warm edit. For diagnostics, record time to the first useful
diagnostic and overall check time.

Run the focused scenario with an existing self-hosted compiler from the
repository root. Supply new evidence and scratch directories.

```sh
mise run test:incremental-build -- --compiler PATH --output artifacts/incremental --work target/incremental
```

The runner records separate fresh-process check and native build times and
keeps stderr traces for each control. It compares incremental and fresh
diagnostics, executable behavior and generated C digests. Body edits that
move same-name methods and a static in the parser's node array must preserve
the native objects for unchanged source files, including the caller.
Adding an unrelated private function must also preserve those objects.
The runner checks recovery when an index from another source snapshot,
profile or emission mode appears
at the current cache path. It also exercises source edits during cold and
warm publication, warm builds and C emission with a header import, comptime
file and limit changes, template and comptime input races, exact build-step
environment values, damaged content,
missing sidecars and a cache below the fixture's working set.
It verifies that a byte limit removes the oldest entry first, breaks equal
timestamps by path and excludes in-progress temporary files and Windows
link-slot PDBs. Qualified enum match controls cover guarded arms, an
unreachable duplicate with trivia, and a variant from the wrong enum.
It rejects malformed or overflowing edge records before caching metadata.
The C header case needs libclang and the configured native toolchain.
For comptime file inputs, the runner measures checking inside the build
trace because the manifest check command accepts no file input options.

Use `--fresh-frontend` with separate `--work` and `--output` directories to
measure scaled C export on the first unchanged build, a steady build, and
builds with fresh copies of the checked shards and generated files. The
fixture verifies matching emitted bytes, cache hits for identical copies,
and recovery from corrupt content. On Linux and macOS it also checks that
recovery from a named pipe in place of a checked shard finishes within the
deadline.
Use `--baseline-compiler PATH` for a paired comparison.

The Windows x64 native cache suite exercises the MSVC preprocessing boundary.
It checks that a closed quoted include chain needs one preprocessing pass on a
miss and zero on a hit. Removed and shadowed headers, volatile macros, and
input changes during preprocessing or linking exercise closure revalidation
and the replay path. The suite checks a private copy changed before pinning
and attempts writes to pinned copies and staged transcripts during MSVC's
work. It attempts writes to stdout files after MSVC finishes literal
preprocessing, initial dependency collection, and final replay. It
exercises shared headers across literal and replayed units, transient
existence probes in sources and shared headers, nested probes, absent
include roots that appear between builds, and transient timestamp changes.
It covers junction-backed sources and outputs, runs generated executables,
and checks cache records and prior output after rejected publication.
The link publication cases exercise cached DLLs and import libraries,
`zeo run` with cached debug data, and cached executable restoration.
They replace cache files after validation and verify that a rejected build
preserves the previous executable or DLL and its published companions.

```sh
mise run test:native-cache -- --compiler PATH --output artifacts/native-cache
```

Pass `--link-publication-only` to run the cached link publication cases alone.
Pass `--small-generated-only` to check generated C that fits in one MSVC
batch and ordinary replay for a singleton. It exercises the first unchanged
build, steady reuse, private and public edits, revert, corrupt records, failed
preprocessor subprocesses, header search changes, unsafe presence probes, and
shadows introduced during linking and delayed image publication.

The [MSVC generated C edit cycle](../../benchmarks/docs/build-trace.md#msvc-generated-c-edit-cycle)
checks cold proof publication across multiple batches. With `--proof-reuse`, it
requires zero generated preprocessing and full object and link reuse on both
unchanged builds. The receipt records cold validation costs separately from
the first and second unchanged builds.

With `clang-cl.exe` on `PATH`, run the Windows x64 generated C reuse
control against the supplied self-hosted compiler.

```sh
mise run test:clang-cl-cache -- --compiler PATH --output artifacts/clang-cl-cache
```

The control exercises cold capture, first and steady reuse, a private edit,
flag and compiler changes, corrupt records, changed and shadowed headers,
direct and macro-wrapped include probes, include-next precedence, missing
pragma dependencies, and a search change during linking. The linker control
checks that both fresh and restored objects are read-only during linking.
Fallback controls check staged source replacement, preprocessor transcript
locks and ambient packing options. The control
compares successful outputs with uncached builds and checks that rejection
leaves the prior image in place.

To isolate eviction cost, compare warm builds with the same cache contents
under a limit that fits them and a limit that evicts a known number of old
entries. Record entry and byte counts alongside evictions. Check that both
builds reuse the frontend, objects and link before attributing the wall time
difference to cache retention.

Use the [scaled frontend fixture](../../benchmarks/docs/build-trace.md#scaled-frontend-fixture)
to compare check, C export and linked-build performance across two executables.
Its fresh-cache control copies the authoritative Windows packs, then exercises
cache recovery when a pack is corrupt, missing, or truncated.

On Linux, the native frontend cache binds snapshots to the executable loaded
by the kernel. Run the identity fixture with an unstripped checked debug
compiler and new work and evidence directories.

```sh
mise run test:incremental-build -- --linux-image-identity --compiler PATH --output artifacts/image-identity --work target/image-identity
```

The fixture checks the recorded compiler digest against the executable bytes.
It moves between equal compiler images at different paths, then appends a byte
to one copy and verifies that the frontend selects a new snapshot. It also
replaces the executable path during hashing and checks the recorded identity
and cache reuse for both the running process and a fresh invocation. An
ordinary private edit recompiles one object and agrees with a clean
executable. The trace records running-image identity time in
`check_compiler_identity`.

On Linux and macOS, the compiler search path fixture checks named `CC`
resolution across byte lengths and search orders. It verifies object and link
reuse with the same selected driver and compares a changed driver with a clean
build by executing both programs.

```sh
mise run test:incremental-build -- --posix-compiler-path --compiler PATH --output artifacts/compiler-path --work target/compiler-path
```

## Specialization consumers

```sh
mise run test:specializations -- --compiler PATH --output artifacts/specializations --work build/specializations --application
```

Use a current self-hosted compiler and fresh output and work directories. The
fixture calls the same specialization twice in one source file and again
from another. It verifies that both consumers reference the same external
definition and that different nominal types, layouts, constant arguments and
ownership cases retain their instances and diagnostics. Cold and warm C exports
for x86-64 and Arm64 Linux use a shared cache. Clean exports use separate fresh
caches. The comparison checks target-dependent folding without cross-linking.

An unrelated private edit rechecks the package and regenerates C. Only the
edited source's native object needs recompilation. A generic edit changes
three specialization owners. The unaffected specializations and the ordinary
consumers continue to reuse their native objects. A layout edit to the same
nominal type changes the value returned by its specialization and rebuilds its
owner and its layout-consuming caller. The persistent semantic check shows
reuse of eligible definitions and records conservative environment invalidation
for the generic and layout edits. On macOS, where running-image identity is
unavailable, the check asserts the reported fallback and compares its diagnostics
with clean checking. Clean checks, generated C digests and fresh
executable results serve as the oracles. The runner retains separate check and
build latencies, native compile costs, cache hits, and diagnostics and traces.
`--application` adds a small
[container dispatch and serializer](../../benchmarks/docs/containers.md)
build and executes both generic and concrete paths against the same checksum.

## Fresh-process definition checks

Run both paths with the same self-hosted executable. The regression compares
the checked diagnostics and exit status against `zeo check --no-cache` in the
same workspace. The benchmark repeats the edit sequence with new cache and
source directories. Neither task needs a native C compiler.

```sh
mise run test:incremental-check -- --compiler PATH --output artifacts/check-test --work target/check-test
mise run bench:incremental-check -- --compiler PATH --output artifacts/check-bench --work target/check-bench
```

Both cover an application and a scaled compiler-derived fixture with a
copied lexer predicate, enum matches, generic calls, and a comptime call.
They capture cold and unchanged checks, body edits and errors, changed
signatures and enum declarations, generic and comptime edits, a transitive
comptime error, paired test errors, use after move, and recovery. They compare
complete check diagnostics including spans. A separate lint control compares
the warning with and without populated check cache state. They assert that
check performs no lowering, native code generation, or linking, and test
invalid, oversized, and incompatible cache entries.

The cache keeps 16 slots for production views and 16 for test views in
each explicit `--cache-dir`. Each entry can hold at most 32,768 body records.
Collisions cause a miss for the earlier view. The eligibility count is for
free functions. The eligible hit and check counts are for actual validation passes,
since a function can be validated in both the expansion and declaration
passes. The stateful count includes eligible-looking functions whose check
observed an ambient value, produced additional analysis state, or failed.

The Windows adapter verifies the opened file against the loaded image
mapping before hashing that handle. The Linux adapter streams the running
image through `/proc/self/exe`. It uses OpenSSL 3 when available and has a
bundled SHA-256 fallback. On macOS and other hosts where this identity check
is unavailable, or when it fails on a supported host, checks run cleanly
and `--explain` reports reuse as unavailable. The cache regression requires a
host with verified running-image identity. The
[`test:native-digest` probe](../../benchmarks/docs/build-trace.md#regression-controls)
checks that the digest corresponds to the running image after pathname
replacement. Linux also checks provider fallback, failure handling, and
same-size edits with a restored timestamp.

Use the saved medians for these fixtures. Full-compiler qualification needs
separate paired measurements over the compiler checkout. The fixture timings
include process startup and tracing overhead on both sides. Rejection samples
also record the time to the first complete diagnostic. The resolver timing
covers constructing the actual check view. The checker timing includes
constructing checker syntax and applying any eligible definition results.
The provisional
targets of 2 seconds and 200 milliseconds refer to fresh-process compiler
edit checks. Editor overlay latency and linked builds have their own timing
boundaries.

## Fresh-process resolver checks

Run with a self-hosted compiler and the packages pinned by the compiler lockfile.
Use new output and work directories. This suite requires running-image identity
support for its persistent cache controls. It uses the host's normal filesystem
cache and needs no C toolchain.

```sh
mise run test:resolver-check -- --compiler PATH --package-cache DIR --output artifacts/resolver-check --work target/resolver-check
mise run bench:resolver-check -- --compiler PATH --package-cache DIR --output artifacts/resolver-bench --work target/resolver-bench
```

The application and compiler-lexer fixtures cover cold and warm checks, a
private edit, shifted error spans, import appearance and removal, missing and
malformed unit test sidecars, changed and missing locks, missing generated
template inputs, and cache recovery from corrupt, oversized and conflicting
records. The compiler fixture changes a locked payload file while preserving
its size and modification time, and adds a previously absent payload file.
Additional controls change published sources and replace source directories
after the production report and before a test-only import consumes them. They
compare an ordinary directory replacement with linked module directories,
ancestors and source roots containing identical bytes. The paired edit cases compare
all diagnostic output, standard output and exit status with a fresh
`--no-cache` process. The runners assert that check skips native code
generation and linking.

The samples report process wall time and the exclusive resolver phases
described in [build tracing](../../benchmarks/docs/build-trace.md).
Package setup and payload verification run once for a selected target's
production and test-visible checks. Each view discovers editable sources,
reads selected sources, and performs binding. Published module membership
comes from the verified inventory. Each view opens selected published sources
without following links and checks the bytes from the opened file against that
inventory before parsing. The opt-in cache keeps up to
1,024 source test-presence facts in each of 16 slots per cache directory.
A fact applies only to the exact bytes read by the test discovery scan and
the running compiler. The reports include scan hit counts so the warm sample,
a private edit, and a lockfile-only edit expose the amount of scan reuse.
Compare resolver process times with the 2-second compiler edit goal and
200-millisecond stretch target, separately from LSP and linked builds.

## Build observations

The checker invocation count records calls to the build's frontend.
The self-hosted parser invocation count records frontend parse passes, and
the parsed-source count records the files presented to those passes.
Validated-source counts report matching file digests. Use the trace phases
for individual parse calls, including source resolution, and for checking,
specialization, lowering and emission. Semantic-unit differences compare
the current checked snapshot with the last successful output for the
checking configuration. Generic validation has a separate count, and a
generic body edit can change a specialization without changing the
non-generic semantic-unit comparison. Generated-unit cache writes
describe persistence of new C bytes. A novel source snapshot can still
require full checking and emission before identical C stops native
invalidation. An unchanged or reverted input can restore a complete retained
snapshot before those phases run.
