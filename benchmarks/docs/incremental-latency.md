# Ordinary program edit latency

Run from the repository root on Windows, Linux, or macOS with an existing
self-hosted Zeo compiler that supports manifest check cache statistics and
native build tracing. Install the host C toolchain and SDK. The root task
configures x64 MSVC on Windows and uses `CC` or `cc` on Linux and macOS.
It uses mise's pinned Node and the checkout's runtime sources.

```sh
mise run bench:incremental-latency -- --compiler PATH --compiler-revision REV --work target/edit-latency --output artifacts/edit-latency --notes "Describe the filesystem, power mode and host load"
```

Choose fresh paths for scratch and evidence. The default is five independent
edit cycles and five paired parser runtime samples. Use `--samples 1
--runtime-samples 1` for a smoke run. Each process has a 120-second deadline.
Use `--timeout SECONDS` to adjust the deadline. The runner prints each command
label and progress every 15 seconds for commands still in flight. It retains
stdout and stderr logs and checkpoints `report.json`. A failed command,
invalid diagnostic, incomplete trace or mismatching program result makes the
report incomplete and leaves the recorded data available for diagnosis.

## Workloads and cache states

The small workload wraps the atomics example in a one-file manifest. The app
uses the acceptance corpus's decimal parser, input generator, invalid-input
checks, native timer and checksum oracle. Its eight input modules depend on
the shared parser, and each owns a scalar helper. Both programs expose a
public adjustment that calls a private calibration function.

| State | Source and cache inputs |
| --- | --- |
| Cold | Original source and empty Zeo caches. The operating system's caches remain in their current state. |
| Unchanged | Original source and the caches from the cold run. |
| Private edit | Change the private calibration body. The public signature and caller bytes stay the same. |
| Public edit | Keep the private edit, widen the public adjustment parameter from `u8` to `u16` and change its result. The call sites pass a literal usable by both signatures. |
| Revert | Restore the original source bytes using the caches from the preceding runs. |

An ordinary private body edit should invalidate the changed definition and,
when its emitted C changes, the corresponding object and dependent link.
The manifest build can also recheck a larger frontend snapshot. A public
signature edit can invalidate the declaration environment and the native
units whose C observes that signature. Inspect the actual counters, including
ineligible definitions that still run live. Revert may restore a saved build
snapshot even when the manifest check rechecks definitions.

Each measurement uses a fresh process. Plain timings and instrumented runs
each have their own check, build and toolchain cache paths, with a stable
output path for the build in each cycle. The runner alternates workload and
instrumentation order across samples. Check includes both manifest views.
Build includes linking and publication with the `iteration` profile, runtime
checks on, strict floating point, and the system linker. Check and build
diagnostics must match clean `--no-cache` controls for the same source bytes.
Each image must produce the independently expected exit or checksum, which
the clean image must also produce. An additional cached and clean rejection
checks the diagnostic for a boolean returned by an `i32` function and captures
time to that diagnostic. Fixture setup, resource inspection by the harness,
clean controls and program executions sit outside the latency samples.

## Interpret the report

- Check `definition_cache` before comparing unchanged checks. On macOS the
  compiler cannot identify its running image for definition reuse. The
  report labels this `unavailable-full-recheck` when both manifest views
  run full checks throughout the series. An unchanged input then measures
  full checking. Native object and link reuse are measured independently.
- Compare the absolute process wall times in `summary` separately for check
  and build. The summary reports per-host medians, minimum, maximum and
  median absolute deviation. One sample cannot characterize run-to-run noise.
- Use the `--version` process timing as a separate startup baseline. The
  traced cycles report phase wall times and wall time outside the trace,
  which includes process startup and work before and after tracing. Compare
  `toolchain`, `cache_validate` and the work counters across both workloads
  and cache states to distinguish fixed costs from work that grows with the
  input. The two workloads are reference points for that comparison. The
  startup baseline is a different command and is not subtracted from build
  wall time. Tracing, explain output and resource sampling add overhead.
- In `rows`, inspect per-view definition hits and checks, native timing
  counts, and trace counts for frontend snapshots, generated units, objects,
  links, validation calls and native tool work. Compare these alongside
  the raw logs. On Windows, generated C preprocessing and proof hits are
  counted separately from the total preprocessor calls, which also include
  replay of native sources such as the parser's timer. The generated count
  includes failed subprocesses that trigger fallback. Cache and output sizes
  are retained logical file bytes.
  Traces report compiler peak resident memory and sampled scratch and worker
  resources where the driver can measure them. Unavailable fields stay
  unmeasured. The sampled worker peak is separate from compiler peak memory.
- The parser runtime comparison uses the reverted iteration image and a
  clean `shipping` image with matching safety, floating-point and linker
  settings. The timer inside each program spans 50,000 parser rounds,
  excluding process launch, input validation probes and checksum output.
  Compare the median iteration-to-shipping ratio and the sample spread. The
  small program's exit code is a behavior control.

Treat a 100 ms unchanged small check and a 500 ms private-edit small build
as hypotheses. Also record the private-edit build against the provisional
2-second iteration budget and the parser runtime ratio against 1.05 in
[Core Value 3](../../docs/core-values.md#3-fast-sound-incremental-compilation).
These latency and runtime observations are measurement targets. Correctness
and sample validity determine whether the run succeeds.

Retain the compiler digest, revision, source hashes, native tool probe and
host notes with the report. Keep Windows, Linux, WSL2 and macOS results in
separate series. Use the [measurement methodology](methodology.md) for
comparable runs and `mise run test:bench` for benchmark harness tests.
