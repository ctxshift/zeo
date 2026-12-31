# Repository test suites and timing history

From the repository root, query the [test catalog](../../scripts/cli/test-catalog.ts)
for the standard suites, their compiler under test, coverage, prerequisites,
when to run them and starting budgets. Each entry shows the command to run.

```sh
mise run test:catalog
mise run test:catalog -- test:linux verify:lean
mise run test:catalog -- --json
```

## Self-hosted compiler checks

Supply an already built self-hosted compiler for this host. Use the executable
built from the revision under test. The task prints its build information and
invokes that path directly. The self-hosted driver probe rejects Rust-reference
binaries. The task needs Node, the supplied compiler and the host SDK for
native cases.

```sh
mise run test -- --compiler "/path/to/zeo-dev"
mise run test -- --list
mise run test -- --compiler "/path/to/zeo-dev" --case check --case diagnostics
```

On Windows, use the candidate's `.exe` path. The default runs these cases.

| Case | Expected result |
| --- | --- |
| `check` | A loose source with a generic call typechecks cleanly. |
| `diagnostics` | A wrong return type exits with status 1 and reports the expected JSON diagnostic at the expression. |
| `native` | The compiler builds the loose source and the resulting native program exits with status 42. |
| `native-static-export` | A generated static and a C export build together and the native program exits with status 42. |
| `package-tests` | The compiler discovers, builds and passes exactly the selected paired unit test in the test-layout fixture. |
| `loose-tests` | A loose source runs two test cases without an inherited harness index and reports an error from the selected failing case. |

Select exact case names with repeated `--case` flags. Unknown and duplicate
names fail, and `--list` is a compiler-free inspection. The native cases
use the checkout runtime sources, x64 MSVC on Windows and the host C toolchain
on Unix. They build only the test inputs. Each invocation uses a fresh scratch
workspace and retains the compiler identity and command output in
`artifacts/self-hosted-tests/`.

Use the catalog to add checks for the affected subsystem. The compiler-driver,
differential, bootstrap and distribution suites cover additional behavior and
release qualification.

Use [the incremental check regression](incremental-compilation.md#fresh-process-definition-checks)
for changes to cross-process semantic reuse, check invalidation, or cached
diagnostics. It takes the supplied self-hosted compiler and runs without a
native C toolchain.

Use the [resolver check regression](incremental-compilation.md#fresh-process-resolver-checks)
for package resolution, import discovery, or cached test-presence facts. The
compiler fixture uses the packages pinned by the compiler lockfile.

Use [the native jobs regression](../../benchmarks/docs/build-trace.md#native-compile-jobs)
for changes to native compiler scheduling, ordered diagnostics, or job limits.

## CLI and checked graph tests

Run from the repository root with an installed self-hosted compiler and its
matching language server. The Node runner invokes the supplied binaries
directly and needs no Cargo or Rust toolchain.

```sh
mise run test:cli -- --compiler /path/to/zeo --lsp /path/to/zeo-lsp
mise run test:cli -- --list
mise run test:cli -- --compiler /path/to/zeo --lsp /path/to/zeo-lsp --suite check_graph
mise run test:cli -- --compiler /path/to/zeo --lsp /path/to/zeo-lsp --case cli_help::reports_version_and_build_identity
```

Use the `.exe` paths on Windows. The full run needs the installed
`../share/zeo/source/runtime` and `../share/zeo/source/compiler/src/native`
directories relative to the compiler binary, a host C toolchain for the guide
example, and libclang for the graph's C header import. Set `LIBCLANG_PATH` to
the LLVM library directory if the compiler cannot find it. For verification
exports the runner defaults `ZEO_VERIFY_SEMANTICS` to the checkout's
`verification/lean` directory. The export probes do not need a Lean executable.

`--list` works without either binary. It lists the 54 original IDs in
`suite::case` form. The default runs 50 cases and counts the four Rust-only IDs
separately. Repeat `--suite` or `--case` to select their union. Unknown and empty
selections fail, as does explicitly selecting a Rust-only case. Each case uses
an isolated temporary directory. The runner reports both executable hashes,
results by ID, and pass counts. Each invocation is bounded to 30 seconds per
compiler or LSP command, 120 seconds per case, and five minutes for the cases
in the suite.

Keep the Cargo suites for independent reference coverage. The four Rust-only
IDs exercise the reference implementation's broken-pipe handling and its
handling of a diagnostic flag consumed as a package cache path. Cargo also
retains the cross-compiler guide JSON comparison,
the Rust editor library vocabulary check, and the diagnostic scan of Rust
sources. The Node cases check guide keywords and comptime signatures against
the Zeo lexer and LSP sources, use the published built-in vocabulary and
signature assets, and scan the Zeo compiler for emitted diagnostic codes.

## Language and runtime integration

List the available case IDs and run a group or an individual case against
an existing self-hosted compiler. Omitting the selectors runs the entire
inventory. The runner records the compiler identity and command logs under
`artifacts/integration/`.

```sh
mise run test:integration -- --list
mise run test:integration -- --compiler PATH --suite memory
mise run test:integration -- --compiler PATH --suite build_cache --suite metrics
mise run test:integration -- --compiler PATH --case suite::host_io::io_stdout_stderr_and_stdin
```

Native cases require the host C SDK. Run `zeo setup wasm` before testing
freestanding Wasm output. Network cases use loopback sockets. Run the
reflection stress case without competing compiler builds so the command
deadline measures the workload in isolation.

Use `build_steps` for package build commands and `semantic_cache` for
incremental checking and generated C reuse. Two semantic snapshot mutation
cases depend on the Rust reference's private cache format. The runner lists
them as `REFERENCE-ONLY` and fails an explicit request for either case.
Run those cases through `mise run test:rust` when qualifying the reference.

## Native interop tests

From the repository root, supply an already built self-hosted Zeo compiler.
The Node runner tests C boundaries, C++ imports and class bindings, adapter
reuse, exception translation, and native build artifacts against that
compiler. It invokes the supplied binary directly without Cargo or Rust.

```sh
mise run test:interop -- --list
mise run test:interop -- --list --all-platforms
mise run test:interop -- --compiler /path/to/zeo
mise run test:interop -- --compiler /path/to/zeo --case c_boundaries::imports_selected_c_header_declarations
```

Use the `.exe` path on Windows. The runner configures x64 MSVC and the Windows
SDK on Windows. Use the host C/C++ toolchain on Linux and Xcode Command Line
Tools or Xcode with the macOS SDK on macOS. For the default lane, the runner
uses `xcrun` to locate that SDK when `SDKROOT` is unset. Install libclang and set
`LIBCLANG_PATH` to its directory when needed. On Windows this is normally the
`bin` directory of a standard LLVM installation. Use a compiler with its
installed runtime sources available.

The native linker-matching case also requires Clang from the standard LLVM
installation on Windows and `/usr/bin/clang` and `/usr/bin/clang++` on Unix.

`--list` shows the host inventory, including optional cases marked `[zig]`.
`--all-platforms` lists the 113 distinct reference IDs. The reference host
inventories have 102 entries on Windows x64, 98 on Linux x64, and 108 on macOS
arm64, including 3, 3, and 5 Zig cases respectively. Repeat `--case` and
`--suite` to select their union in the current lane. Unknown, duplicate, and
empty selections fail. An explicit case must be available for the host and
the lane. Required imports fail when libclang is missing. Cases with runtime
prerequisites such as a case-insensitive filesystem report `SKIP` when the
prerequisite is unavailable. A skip does not count as a passing case.

Set `ZEO_TEST_ZIG` to the Zig executable and use a separate invocation for
the optional cases. The macOS arm64 cases also need the SDK and `xcrun`
access to `clang` and `vtool`.

```sh
mise run test:interop -- --compiler /path/to/zeo --zig
```

The runner reports the compiler hash and bounds each command to 60 seconds.
Cases have two minutes in the default lane and five minutes in the Zig lane.
Each invocation has 15 minutes for all selected cases. Retain stdout and
stderr to capture the per-case results and failure diagnostics.

The C typedef and C++ scalar alias cases assert the imported parameter and
result types through `zeo check` on the host. The Rust reference retains
direct inspection of the C completion detail and C++ declarations using an
explicit Linux Clang target. The CLI exposes neither of those inspector
interfaces and supports header imports only for the host native target.

## Native program behavior

Use an installed self-hosted compiler with the host C SDK and libclang.
The runner checks diagnostics, process results and output across build
profiles, including floating-point behavior.

```sh
mise run test:programs -- --list
mise run test:programs -- --compiler /path/to/zeo --suite integers
mise run test:programs -- --compiler /path/to/zeo
```

Use `--case` with an exact ID from `--list`. The runner reports platform
restrictions separately and fails if an explicitly requested case is
unavailable. Allow two minutes per case and twenty minutes overall. The 305-file workspace
case allows six minutes for two cold builds and two incremental edits, with
a three-minute limit on each cold build.
Inspect failed commands and fixture locations under `artifacts/programs/`.

## WASI async and WIT integration tests

Run the 33 cases with an installed self-hosted Zeo and the managed WASI
toolchain for the current host. Install the toolchain with `zeo setup wasm`
using the compiler under test. For cases that compose components, set
`ZEO_WAC` to the [patched WAC executable](../architecture/toolchain-internals.md#component-map-composition-tool).
The selected-compiler run uses Node and the prebuilt tools without Cargo or
rustc.

```sh
mise run test:wasi:wit -- --list
mise run test:wasi:wit -- --compiler /path/to/zeo
mise run test:wasi:wit -- --compiler /path/to/zeo --suite futures_streams
mise run test:wasi:wit -- --compiler /path/to/zeo --case async_exports::zeo_async_scalar_export_uses_host_callback
```

Use the `.exe` paths on Windows. Repeat `--suite` and `--case` to select their
union. Listing requires no compiler or WASI tools. Unknown selectors, duplicate
selectors, missing tools needed by a selected case, and timeouts fail the run.
The runner prints the compiler identity and retains command output in
`artifacts/wasi-wit/`. It allows ten minutes for the suite, two minutes per
case, and one minute per command. The async import cancellation checks must
finish within five seconds.

The Rust reference suite remains independently runnable with
`mise run test:rust -- --test wasi_wit_async`.

## Verification CLI without Lean

Use an existing self-hosted compiler with its installed runtime sources and the
host C toolchain for native builds.

```sh
mise run test:verify:cli -- --compiler /path/to/zeo
mise run test:verify:cli -- --list
mise run test:verify:cli -- --compiler /path/to/zeo --case bounds_checker_resources_and_fails_closed_on_process_errors
```

The default runs the 42 non-ignored IDs from the Rust verification CLI suite.
Repeat `--case` to select exact IDs from `--list`. On Windows, use the
compiler's `.exe` path. The task sets up x64 MSVC for selected native cases
and defaults `ZEO_VERIFY_SEMANTICS` to the checkout's `verification/lean`
directory. Checker process tests use the selected compiler to build a small
mock checker. Other cases test export, native execution and diagnostics.

Use a compiler without debug symbols for timing-sensitive runs. Each export
hashes the compiler executable. On Linux, a large debug section can exhaust
the suite deadline even when the checks pass individually. If you strip a
copy, keep it beside the original so both find the same runtime.

The runner prints the compiler hash and results by ID. It uses isolated
temporary workspaces and limits each command to 30 seconds, each case to two
minutes and the suite to eight minutes. `mise run test:verify` remains the
independent Cargo reference suite. See the live Lean commands below for
proof checking against the pinned Lean installation.

## Editor protocol checks

Supply existing, matching `zeo-lsp` and `zeo` executables for the host. The task
drives the server over stdio, runs CLI controls with the supplied compiler,
and prints both executable digests. It uses the pinned Node runtime.

```sh
mise run test:editor-protocol -- --list
mise run test:editor-protocol -- --lsp "/path/to/zeo-lsp" --compiler "/path/to/zeo"
mise run test:editor-protocol -- --lsp "/path/to/zeo-lsp" --compiler "/path/to/zeo" --case workspace_targets::unsaved_diagnostics_use_utf16_and_clear_after_fix
```

Use repeated `--case` flags to select exact names from `--list`. The full run
needs libclang and the host C/C++ headers. On Windows, use the `.exe` paths and
set `LIBCLANG_PATH` to the LLVM `bin` directory if needed. Prepare the foreign
headers for the [example corpus](../architecture/language-server.md#rust-reference-protocol-and-settings)
and the [LZ4 Inspector](../../examples/lz4-inspector/README.md#build-on-windows-x64)
before running the package sweep. Missing prerequisites appear in the run output
and prevent a passing result. Opened package sources have a 45-second initial
diagnostic budget and an 8-second budget after an edit.

The analysis cases cover diagnostics in imported named tests, paired test
files, and explicitly selected integration targets. The foreign-header case
also checks that definition requests can still resolve Zeo imports when C and
C++ headers are missing. The Rust reference's stdio server returns no nested
definition in that case. The Rust library test checks target membership directly.
Two checks exercise private Rust APIs only. The Rust analysis suite verifies
snapshot lookup after a directory alias disappears and cancellation through
a session flag. Neither operation is exposed as a stdio request.

## Rust reference and parity

`mise run test:rust` runs the complete Cargo and end-to-end reference suite.
Pass Cargo selectors after the mise separator and libtest flags after a second
separator. The same selectors work with `test:linux` for Linux or WSL2.

```sh
mise run test:rust -- --test cli_help lists_current_commands_in_order -- --exact
mise run test:linux -- --test lsp
mise run test:scripts
```

The scripts suite uses a Git checkout and installs the locked bootstrap
dependencies through `mise run deps:bootstrap` when needed. The live Lean
check's example suites use the checkout Rust binary by default. Pass
`--zeo PATH` to exercise a self-hosted compiler on those examples. The
reference CLI suite and reference model generators use Cargo. Use
`mise run verify:lean -- --zeo PATH --self-hosted-models` to run all five
suites without Cargo, including the live CLI and the
[self-hosted model exporters](../../verification/lean/README.md#check-generated-models).
Add `--only witnesses,laws` to limit the run to model checks.

Use the pinned Lean installation and an existing self-hosted compiler to run
the live CLI suite without Cargo. List cases, run all of them, or repeat
`--case NAME` to select a subset. Native cases also need the host C SDK.

```sh
mise run test:verify-lean -- --list
mise run test:verify-lean -- --zeo PATH
mise run test:verify-lean -- --zeo PATH --case checks_shared_library_targets_to_a_directory
mise run verify:lean -- --only cli --zeo PATH --case checks_shared_library_targets_to_a_directory
```

Omitting `--zeo` from `mise run test:verify-lean` runs the Rust reference.
Logs and verification reports are retained under `artifacts/lean-cli/`.

Run platform-dependent suites on each host covered by the change. The [native
CI workflow](../../.github/workflows/native-ci.yml) covers Windows and Linux on x64
and Arm64, and macOS on Arm64. On Windows, the Linux task runs in the installed
WSL2 distribution with its own Rust and C toolchain. See
[Contributing](contributing.md#compiler-development) for its cache location
and distribution configuration. Check the [bootstrap snapshot
workflow](../../.github/workflows/bootstrap-snapshot.yml), [release
workflow](../../.github/workflows/release.yml) and [self-hosting qualification](self-hosting.md)
for their platform-specific bundles and controls. Native CI runs the locked
Cargo reference suite. The existing release workflow builds and verifies Rust
archives, and self-hosted distribution workflows qualify candidate artifacts.

## Precommit

Run each scope that applies to the submitted changes.

```sh
mise run precommit -- self-hosted --compiler "/path/to/zeo-dev"
mise run precommit -- rust
mise run precommit -- editor
```

The self-hosted scope runs the same suite as `test` and accepts its selection
flags. Rust precommit runs `fmt:check` and `clippy`. Editor precommit runs
`editor:check` with the installed VS Code client dependencies. Run the full
self-hosted suite on the final candidate for ordinary compiler work.

## Recorded runs

The root test, live Lean, example verification and precommit tasks flagged
`recorded` in the catalog write one JSON record per invocation under
`artifacts/test-history/`. Precommit timings include the scope in the selection.
The Rust and editor precommit subtasks also record their own durations. Focused
Cargo lanes such as LSP and interop enter history under `test:rust` or
`test:linux` with their own selections. The history reader attributes older
Cargo records from `test` to `test:rust`. `test` now shows the self-hosted suite.

The runner streams the command's output and retains its exit status. It reports
an error when the harness reports that no cases ran, including all-skipped
selections. Listing, help and Cargo compile-only invocations are recorded as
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
profile, cache state, toolchain and concurrency. Self-hosted groups identify
the executable by SHA-256. Native Linux and WSL2 have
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
mise run test:history -- test:rust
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
