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
produced reports in the append-only [history index](../history.jsonl) and
refresh the [trend tables](../history.md), including failed runs. The specialty
selectors to `bench` retain their reports in the selected output directory.
Preserve the named baseline reports for those runs alongside the related change.

```sh
mise run bench:history -- record build/benchmark/report.json --label "Describe the change" --compiler-revision COMMIT
mise run bench:history -- render
```

Use `--partial` with `record` to retain an interrupted report. Ctrl+C preserves
available checkpoints and a forced kill may require manual recording. Automatic
recording captures the checkout revision separately from the measured binary's
hash. Supply a compiler revision when provenance is known.

Commit the history index, rendered tables and named baselines when recording
new measurements. The hash-named reports are ignored local files. Rendering
uses the index and the available reports. To reproduce an archived view, keep
the same report bytes at the paths recorded in the index. Without a local raw
report, the tables show its short hash and can use the unverified-priming
series. Use `mise run test:bench:identity` to check history and input identity
without building a compiler. Saved paths such as `<repo>`, `<home>`,
`<program-files>` and `<program-files-x86>` stand for local directories when
replaying a recorded command.

## Measurement archive

- [Generated trends](../history.md) and [initial native build fixture](../results/build-windows.md).
- [Frozen corpus](../acceptance.md), [serializer iteration](../serializer-iteration.md)
  and [VM iteration](../vm-iteration.md).
- [Cache observations](../cache-observations.md), [cache publication](../cache-publication.md),
  [toolchain validation](../toolchain-validation.md), [MSVC link reuse](../msvc-link-reuse.md)
  and [native link timing](../native-linking.md).
- [Compiler self-build baseline](../self-build-baseline.md),
  [matched build graphs](../build-equivalence.md) and [runtime helper migration](../runtime-migration.md).
- [Parser](../parser.md), [containers](../containers.md), [scoped services](../services.md),
  [bytecode VM](../vm.md), [C++ imports](../cpp-interop.md) and [game loop](../game-loop.md).
- [Language server](../lsp.md), [optimizer quality](../optimizer-quality.md),
  [Wasm policy](../policy-io.md), [WASI commands](../wasi-command.md),
  [custom WIT](../wasi-custom.md), [HTTP service](../wasi-http-service.md)
  and [WASI release budget results](../wasi-release-budget.md).
