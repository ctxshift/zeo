# Repository test suites and timing history

From the repository root, query the [test catalog](../../scripts/cli/test-catalog.ts)
for the standard suites, their compiler under test, coverage, prerequisites,
when to run them and starting budgets. Each entry links the suite to its
existing command or qualification workflow.

```sh
mise run test:catalog
mise run test:catalog -- test:linux verify:lean
mise run test:catalog -- --json
```

Cargo checks exercise the Rust reference. Use the catalog entries for the
self-hosted compiler-driver, differential, bootstrap and release checks when
qualifying self-hosted changes. The live Lean check's example suites use the
checkout Rust binary by default. Pass `--zeo PATH` to exercise the self-hosted
compiler on those examples. The CLI and model-generation tests in that check
still use Cargo.

```sh
mise run test -- --test cli_help lists_current_commands_in_order -- --exact
mise run test:linux -- --test lsp
mise run test:scripts
mise run precommit
```

The scripts suite uses a Git checkout and installs the locked bootstrap
dependencies through `mise run deps:bootstrap` when needed.

Run platform-dependent suites on each host covered by the change. The [native
CI workflow](../../.github/workflows/native-ci.yml) covers Windows and Linux on x64
and Arm64, and macOS on Arm64. On Windows, the Linux task runs in the installed
WSL2 distribution with its own Rust and C toolchain. See
[Contributing](contributing.md#compiler-development) for its cache location
and distribution configuration. Check the [bootstrap snapshot
workflow](../../.github/workflows/bootstrap-snapshot.yml), [release
workflow](../../.github/workflows/release.yml) and [self-hosting qualification](self-hosting.md)
for their platform-specific bundles and controls.

## Recorded runs

The root test, live Lean, example verification and precommit tasks flagged
`recorded` in the catalog write one JSON record per invocation under
`artifacts/test-history/`. The three precommit checks also record their own
durations. Focused Cargo lanes such as LSP and interop enter history under
`test` or `test:linux` with their own selections. CI and explicit commands in the
catalog can be run on their own for qualification.

The runner streams the command's output and retains its exit status. It reports
an error when the harness reports that no cases ran, including all-skipped
selections. Cargo listing, help and compile-only invocations are recorded as
inspections. Failed runs, empty runs and inspections remain visible in history.

The runner uses a monotonic clock. **Setup** includes environment discovery,
MSVC or WSL initialization, Lean discovery and any separate compiler build
performed by the wrapper. **Execution** includes the suite command's own
builds and tests. For example, Cargo compilation counts toward
`cargo test` execution, and editor bundling counts toward `npm test` execution.
Toolchain installation and dependency downloads done before invoking a task are
outside these measurements. Counts and slow-test names come from the suite's
output where available. Rust's long-running test notices give elapsed lower
bounds. A suite that supplies neither counts nor test timings can still
produce a successful wall-clock sample.

History groups use suite, exact argument selection, inherited `NODE_OPTIONS`,
platform, architecture,
profile, cache state, toolchain and concurrency. Native Linux and WSL2 have
distinct platform labels. CPU availability, Cargo jobs, test threads and mise
task concurrency form the concurrency dimensions. Absolute and relative
path-bearing arguments are fingerprinted. The runner uses versions and a
fingerprint of relevant tool settings in place of storing tool paths and does
not collect hostnames.

Set `ZEO_TEST_CACHE_STATE` to `warm` or `cold` when you know which condition
applies. The default is `unknown`. The runner does not prepare or clear caches.
When a toolchain override or concurrency setting cannot be inferred from
arguments or environment (for example, a Cargo configuration file), set
`ZEO_TEST_TOOLCHAIN` or `ZEO_TEST_CONCURRENCY` to a consistent label for the
configuration you are measuring.

## Timeouts and slowdowns

```sh
mise run test:history
mise run test:history -- test
mise run test:history -- --json test:scripts
mise run test:history -- --accept SAMPLE_ID
```

The report shows sample counts and the median and nearest-rank p95 for
successful setup, execution and total times. With fewer than five comparable
successful samples, use the catalog's starting budget. A Cargo selection that
starts with a catalog lane's arguments uses that lane's budget. The first five
successful samples establish the baseline. The recommended timeout is the
baseline total p95 plus the larger of five seconds or 50%, rounded up.
The timeout is a recommendation for the caller.

The runner flags subsequent successful runs whose execution or total time
exceeds the corresponding baseline p95 by more than 30%. Set
`ZEO_TEST_SLOWDOWN_PERCENT` to another positive percentage for a run or report.
The report uses the lower of its configured threshold and the threshold
recorded when each sample ran. Later fast runs preserve earlier slowdown
records. To accept a new baseline for
one group, choose a successful sample ID from the report. The command uses
that sample and its four preceding successful peers as the new baseline.
Samples after the chosen ID are evaluated against the accepted window.

History is local to the checkout and ignored by Git. Keep it under
`artifacts/` when cleaning disposable `build/` output. To compare hosts, run
the same selection and cache conditions on each and use the separately
labeled summaries.
