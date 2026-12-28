# Benchmark methodology

## Prepare a comparable run

- Use the pinned Node 25 tools from the repository root and an ordinary shell
  with the host SDK installed. The root benchmark tasks that depend on
  `build:release` build the Rust reference before measurement. On Windows,
  native tasks configure the installed x64 MSVC tools. For a direct native
  runner with an existing compiler, prefix the command with
  `mise run toolchain --` and pass its executable path explicitly.
- Choose a fresh output directory. Record the host, filesystem, native tools,
  power settings, background load and exact executable identity. Keep Windows,
  Linux and WSL2 filesystems, and macOS results in separate series. An empty
  Zeo cache leaves the operating system's filesystem cache in its normal state.
- Match the workload source, fixture and harness inputs, installed tools and
  native environment, profile, checks, variant, timing mode, scenario, and
  metric. Compare compiler wall time, edit to process launch, and time through
  program exit as separate metrics. The suite guides state what setup,
  priming, publication and oracle work each timer includes.
- Check the workload's output or expected diagnostic and retain failures.
  Compare work counters and reuse explanations alongside artifact hashes.
  Byte-identical artifacts establish output equality. To establish reuse,
  look for the corresponding skipped work. For incremental validation and
  clean-result controls, use the [incremental compilation guide](../../docs/development/incremental-compilation.md).
- Report sample counts, medians and the suite's minima or maxima. Account for
  failed and missing samples and inspect operator notes before interpreting a
  change. Short runs characterize the observed samples and host conditions.

## Input identity

Schema 2 records raw file hashes keyed by sorted, slash-separated repository
paths. The inventory covers nested benchmark scripts, helpers, native sources,
templates and fixture inputs under `benchmarks/` and `scripts/benchmarks/`.
Moving an input changes its identity even when the bytes stay the same.
Keep guides under `benchmarks/docs/` and retained logs under `artifacts/`.
Documentation, report and evidence directories are excluded. Legacy input
identities retain separate comparison series.

Small-fixture history also records fixture-relative hashes, timeout, variant
and compiler timing settings. Warm runs primed by the measured executable
and runs primed by a byte-distinct executable form separate series. When a
priming report is missing or fails its content-hash check, its samples and
failures render under an unverified-priming identity.

## Validate the harness

Suite runners and shared code are in `benchmarks/src/`. Workload inputs,
generators, native helpers and oracle patches are in `benchmarks/fixtures/`.

Run `mise run test:bench:layout` after moving benchmark files or adding inputs.
It checks file placement, compares the Git file inventory with the harness
fingerprints and checks paths in tasks, scripts, documentation and generated
site files. It also checks evidence links against the repository and history
index. A clean checkout can run the check without raw archives. Use a local
history render to verify the bytes and metadata of available archives.

`mise run test:bench` exercises fixture generation, routing, validation and
reporting without building or invoking Zeo. It reproduces the archived corpus
sources and auxiliary inputs against the frozen hashes.

With a prebuilt Rust reference compiler, run
`mise run test:bench:workloads -- --compiler PATH` to check current sources and
the rejected edit fixtures. The [matched build smoke check](build-equivalence.md#run)
also needs Rust, Go and the native SDK. The
[build trace check](build-trace.md) uses a supplied self-hosted Zeo executable.

## Record and render history

`mise run bench` for native compilation and `mise run bench:acceptance` record
produced reports in the append-only [history index](../evidence/history.jsonl) and
refresh the [trend tables](../evidence/history.md), including failed runs.
The specialty selectors to `bench` retain their reports in the selected output
directory. Preserve selected baselines in [named reports](../evidence/named-reports/)
alongside the related change.

```sh
mise run bench:history -- record build/benchmark/report.json --label "Describe the change" --compiler-revision COMMIT
mise run bench:history -- render
```

Use `--partial` with `record` to retain an interrupted report. Ctrl+C preserves
available checkpoints and a forced kill may require manual recording. Automatic
recording captures the checkout revision separately from the measured binary's
hash. Supply a compiler revision when provenance is known.

Commit the history index, rendered tables and named baselines when recording
new measurements. Each indexed `reports/<hash>.json` path is relative to the
index. The raw archives in `benchmarks/evidence/reports/` are ignored.

The default history also reads an archive from the old `benchmarks/reports/`
directory when the file is absent from the new directory. You can leave those
files in place or copy them to `benchmarks/evidence/reports/` without changing
their names or bytes. Copying makes the checked-in report links usable locally.
This fallback applies to the repository's default history. With `--history PATH`,
keep the index and its sibling `reports/` directory together when replaying
elsewhere.

Rendering verifies the raw bytes against the indexed hash before linking a
report. A missing archive displays the short hash. An unreadable report,
hash mismatch or invalid JSON displays an invalid archive marker. Both cases
retain the indexed samples and use an unverified priming series. Recording an
already indexed report again restores a missing archive from matching bytes
and leaves the index intact. A corrupt archive must be set aside before
restoring it.

Use `mise run test:bench:identity` to check history and input identity without
building a compiler. Saved paths such as `<repo>`, `<home>`, `<program-files>`
and `<program-files-x86>` stand for local directories when replaying a recorded
command.

## Measurement archive

The evidence directory holds [frozen manifests](../evidence/manifests/),
[dated observations](../evidence/observations/),
[generated trends](../evidence/history.md) and
[tracked reports](../evidence/named-reports/).

- [Initial native build fixture](../evidence/observations/build-windows.md).
- [Frozen corpus](../evidence/observations/acceptance.md), [serializer iteration](../evidence/observations/serializer-iteration.md)
  and [VM iteration](../evidence/observations/vm-iteration.md).
- [Cache observations](../evidence/observations/cache-observations.md), [cache publication](../evidence/observations/cache-publication.md),
  [toolchain validation](../evidence/observations/toolchain-validation.md), [MSVC link reuse](../evidence/observations/msvc-link-reuse.md)
  and [native link timing](../evidence/observations/native-linking.md).
- [Compiler self-build baseline](../evidence/observations/self-build-baseline.md),
  [optimized Windows self-build](../evidence/observations/windows-optimized-self-build.md),
  [matched build graphs](../evidence/observations/build-equivalence.md) and [runtime helper migration](../evidence/observations/runtime-migration.md).
- [Parser](../evidence/observations/parser.md), [containers](../evidence/observations/containers.md), [scoped services](../evidence/observations/services.md),
  [bytecode VM](../evidence/observations/vm.md), [C++ imports](../evidence/observations/cpp-interop.md) and [game loop](../evidence/observations/game-loop.md).
- [Language server](../evidence/observations/lsp.md), [optimizer quality](../evidence/observations/optimizer-quality.md),
  [Wasm policy](../evidence/observations/policy-io.md), [WASI commands](../evidence/observations/wasi-command.md),
  [custom WIT](../evidence/observations/wasi-custom.md), [HTTP service](../evidence/observations/wasi-http-service.md)
  and [WASI release budget results](../evidence/observations/wasi-release-budget.md).
