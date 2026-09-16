# Reproducible measurements

Run from an ordinary terminal with the C toolchain installed:

```sh
mise run bench -- --output build/bench-build --notes "Describe background load and power conditions"
```

The task builds the release Zeo compiler and configures installed x64 MSVC tools
on Windows before starting the benchmark runner. Neither setup nor the Rust
compiler build is included in benchmark timings. It selects the compiler path
for the host automatically and forwards arguments to `benchmarks/run.py`.
For the other measurement scripts documented below, prefix their Python command
with `mise run toolchain --`; this configures the same native environment without
rebuilding Zeo. Use `mise run build:release` when a fresh compiler is needed.

Python 3.10 or newer is needed only by the measurement tools. The runner uses
the standard library. Output directories must be new; existing results are never
overwritten. A compiler or executable failure produces a nonzero exit status and
a JSON report, including process-launch errors. Invalid configuration aborts
setup. Unavailable host metadata is recorded explicitly rather than inferred.
Use `--samples`, `--profiles`, `--cases`, and `--timeout` to select explicit run
conditions. Default build profiles are debug, iteration, and shipping, with
three samples per case. Runtime safety checks stay on for all profiles.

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

`--timings` emits one `zeo.timings.v1` JSON record on stderr, including failures.
It does not change generated artifacts. Phase seconds are inclusive: generic,
reflection, and comptime work occur inside `check`; do not add them to `check`.
Other phases cover loading, C generation, toolchain identity, native compilation,
and linking. Unattributed setup, cache serialization, filesystem publication and
process overhead remain part of total wall time. Absent counters mean no events
were observed in that process; cache hits do not pretend to rerun comptime work.
`fingerprint_collect` and `fingerprint_hash` are included in `toolchain_identity`;
they separate tree enumeration from concurrent file hashing and ordered digest
assembly. `fingerprint_paths` counts entries across both validation passes.
`cache_publish` measures temporary-file writes and atomic replacement of
rebuildable cache entries; the checking portion is included in `check`.
Native compilation time is wall time for the MSVC batch, not summed worker time.

Artifact changes describe content hashes, while compiler counters/explanations
describe work performed. Identical output bytes do not prove that compilation
was skipped. Compiler identity changes invalidate prior cached verdicts. Native
reuse currently requires the validated MSVC toolchain; GCC/unknown toolchains
conservatively rebuild native objects. Report that limitation rather than
interpreting a correct executable as evidence of reuse.

The small fixture is infrastructure validation. It does not establish the
aggregate corpus performance targets in [the benchmark plan](../docs/benchmark-plan.md).

## Workloads and acceptance

- [Bounded parser](parser.md): validated text and typed parsing failures.
- [Containers, serialization and dispatch](containers.md): generic storage,
  schema generation, static calls and manual/dynamic dispatch comparisons.
- [Scoped services](services.md): cancellation, borrowed I/O, explicit task
  storage, shutdown and parallel CPU workers.
- [Bytecode VM](vm.md): bounded dispatch and explicit guest storage.
- [Frozen corpus evaluation](acceptance.md): source hashes, fixed weights,
  statistical treatment, acceptance criteria and reproducible results.
