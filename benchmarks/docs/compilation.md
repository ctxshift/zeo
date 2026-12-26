# Native compilation benchmarks

## Edit to executable launch

Run from an ordinary terminal with the C toolchain installed:

```sh
mise run bench -- --output build/bench-build --notes "Describe background load and power conditions"
```

The task selects the Rust reference it builds before measurement. To measure an
existing executable, use
`mise run toolchain -- node benchmarks/src/build/run.ts --compiler PATH --output NEW_DIRECTORY --notes DESCRIPTION`.

The runner checkpoints a JSON report and exits nonzero for a compiler,
executable or launch failure. Invalid configuration aborts setup.
Use `--samples`, `--profiles`, `--cases`, and `--timeout` to select explicit run
conditions. The defaults are three samples per case, a 300-second process
deadline, and debug, iteration and shipping builds with runtime checks on.
`--prime-compiler PATH` selects the compiler for each warm sample's independent
cache priming run. The measured process uses the required `--compiler`.
Reports retain both executable paths and SHA-256 hashes.

The [default fixture](../fixtures/build/) has two handwritten modules.
Cold, unchanged, private-body and public-signature cases must return 42. Each warm
sample gets an independently primed persistent cache and a restarted compiler.
The priming run is reported separately. Cold samples use an empty Zeo cache
with the host's normal filesystem cache. The timer starts after the source edit is written and
stops after executable process creation, including required linking and output
publication. The executable must then return its expected result. Process launch
time ends at the operating system's process-creation event. See the
[initial fixture results](../evidence/observations/build-windows.md) for infrastructure
evidence and the [frozen corpus](acceptance.md) for full-scale acceptance.

Reports record host/disk/power information, native compiler version, compiler
hash, exact command/options, source hashes and scale, per-sample wall time,
phase times, artifact changes, and raw reuse explanations. Background load is a
required operator note. Runtime executable output is retained for verification.
The summary shows successful medians and maxima and counts failures and checked
diagnostics separately. Use [the timing guide](build-trace.md#phase-measurements)
to interpret the compiler counters.

## Generated workload runtimes

The [parser](parser.md), [containers](containers.md), [services](services.md)
and [VM](vm.md) guides give small generated fixtures with build and runtime
commands. Run them from the repository root with a prebuilt compiler.
Use the Windows `zeo.exe` suffix on Windows and substitute the actual compiler
path on other hosts. The commands wrap native work with `mise run toolchain --`.

The runtime harness precomputes an independent JavaScript checksum and builds
native helpers and the application before running samples. Before timing starts,
each executable reads the seed and round count from the environment and runs
any preflight checks. Only the container workload also reads a variant.

The timer covers the entire round loop, including construction of parser
inputs, service buffers and serializer records, and checks inside the service
workload. It uses QueryPerformanceCounter on Windows or CLOCK_MONOTONIC on Unix.
Startup, final checksum comparison and reporting fall outside the timer.
The executable reports elapsed time and the checksum and must exit 42.

The standalone runner executes one profile at a time. Use the
[frozen corpus procedure](acceptance.md) for alternating profile order and
full-scale acceptance. Run both profiles with checks on. The helpers use the
same optimization level, with LTO enabled in shipping.

## Warm native scaling

Build the release compiler and run the benchmark from the repository root on an
otherwise idle host.

```sh
mise run build:release
mise run toolchain -- node benchmarks/src/build/native_warm_curve.ts --compiler target/release/zeo --output build/native-warm-curve --notes "Describe background load and power conditions"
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
Every warm run must reuse the full native object set. The third warm run and
the warm median use the compiler's `total_seconds` record. External compiler
wall time is retained separately.

## Native test scaling

From the repository root, build the release compiler and run the benchmark on an
otherwise idle host.

```sh
mise run build:release
mise run toolchain -- node benchmarks/src/build/zeo_test_scaling.ts --compiler target/release/zeo --output build/test-scaling --notes "Describe background load and power conditions"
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
