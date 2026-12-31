# Compiler build benchmarks

## Compiler self-build

The [Windows driver comparison](../evidence/observations/windows-driver-selection.md)
compares automatic MSVC selection with explicit clang-cl for self-builds,
application edits and execution of the resulting compilers.

See the [optimized Windows edit cycle](../evidence/observations/windows-optimized-self-build.md)
for the measured Windows costs. The [earlier self-build measurements](../evidence/observations/self-build-baseline.md)
cover other source and host configurations.

Run from the repository root with a prebuilt self-hosted `zeo-dev` seed and a
hydrated package cache containing the exact Core and Std releases in
[`compiler/package.lock`](../../compiler/package.lock). Use a seed that supports
the current compiler package. Supply its SHA-256 and the full source commit
recorded by the seed build. The harness verifies
the digest and checks the seed's build identity and offline fetch support.
Use the revision from the seed's build receipt. That commit must be available
in the local Git repository so the harness can determine the seed's runtime
layout before timing a build.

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

The standard sequence takes its compiler and runtime sources from Git `HEAD`
with LF archive conversion and starts with a new output directory. A subprocess
stages only the registry package versions named by the lockfile and rejects
links within those trees. The seed verifies the staged contents offline.
Seed construction, source and package staging, offline validation, edit writes, and the executable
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
optimized iteration profile, strict float mode, the system linker, and runtime
checks enabled. The harness clears inherited native job and nested compilation
settings so the seed uses its own default worker policy. Cold refers to Zeo caches.
The operating system's file cache is left to the host.
Each sample measures seed process launch through completion, including output
publication. The harness requires successful exit, verifies the executable's
digest and reported path and markers, and compares the independent
`guide --format json` language-surface field to the expected value. The
rebuilt compiler also compiles a loose Zeo program which must return 42.
Those checks use separate output and cache paths.

Timed builds use `--timings --explain`. Reports keep the compiler's phase
times, cache and work counters, observed link outcome, object miss reasons and
checked-manifest reuse. The per-sample stderr logs preserve the complete
explanation, including diagnostics and fallback details. Use the same diagnostic
flags for timing comparisons.

The default build deadline is 1,800 seconds per sample. Use
`--timeout SECONDS` to set a limit from 1 to 86,400 seconds. The harness gives
archive, offline validation, and oracle processes shorter deadlines. Package
staging is cancellable and has a 120-second deadline.
A subprocess or executable-oracle failure stops the sequence, retains the
diagnostic logs and writes a failed `report.json`. A traced edit cycle with
a failed work control retains later valid measurements and still reports a
failed qualification. The report
stores source and package hashes, the seed identity, tool versions, worker
policy, options, sample cache states and output identity checks. Its command
uses paths relative to scratch. Raw subprocess logs can include local paths.
Scratch is removed on completion. Use `--keep-scratch` to retain it for
investigation. Use one invocation per independent five-sample series and
compare corresponding scenarios on the same host.

### Trace the clean, unchanged and private edit cycle

Add `--trace-edit-cycle` to the command above to measure the first three
scenarios from an unmodified archive of the commit supplied as `--seed-revision`.
Use a seed built from that commit with the same optimized, checked iteration
profile. Keep the seed preparation receipt with the measurements. The harness
checks the seed's reported build identity against the archive. The private edit
changes one constant in the scratch tree and must compile exactly one native
object, preserve the native unit count, and link. The unchanged build must
reuse native objects, the link and the exact image.

Each scenario first times a standalone `zeo check --explain` with a dedicated
definition cache and records separate production and test views. Each view
counts eligible definitions once and counts hits and checks at each visit.
Expansion and declaration checking can visit the same definition. The
independent build uses `--timings --explain` and a detailed build trace. Build
wall time includes its own frontend work. The harness retains the separate check
and build wall times and the build trace, with progress and resource sampling
disabled in the compiler. The trace gives the driver phase wall times, native
tool accounting, and peak compiles in flight. The compile and link phase
calls must agree with the work counters, phase timings and link outcome.
An in-flight compile can already
be awaiting collection. Child CPU and overlapping compile intervals measure
work and have different boundaries from [driver wall time](build-trace.md#phase-measurements).
Traced build timings include instrumentation overhead. Compare them with
equivalently instrumented runs.

Run `mise run test:bench:self-build` for the fast sequence, unchanged-hit,
stale-output, timeout, check-cache, trace and failed-oracle controls. The controls
simulate build results. Run the benchmark with a real seed for host
qualification.

### Vary the frontend cache entry limit

Use the trace task for this experiment on the unchanged compiler package.
The standard self-build harness resets the cache limits. In a POSIX shell
from the repository root, set `LIMIT` to `16384` or `32768` and `OUT` to a
new directory for each invocation. Run the limits in that order for pairs
one and three and reverse the order for pair two.

```sh
ZEO_CACHE_MAX_ENTRIES="$LIMIT" ZEO_CACHE_MAX_BYTES=536870912 \
mise run bench:build-trace -- --compiler build/zeo-dev --output "$OUT" \
  --samples 1 --timeout 1100 -- compiler/package.toml --target zeo-dev \
  --locked --package-cache compiler/.zeo-packages --profile iteration \
  --runtime-checks on --float-mode strict --linker system --timings
```

Each invocation measures a cold and unchanged build. Check each resulting
compiler's build and language identities and use it to build and run
`examples/atomics.zeo` with exit code 42. Compare warm frontend hits and
eviction counts with the [historical cache experiment](../evidence/observations/self-build-baseline.md#cache-entry-experiment-on-apple-m2-pro).

## Direct-Wasm FMA emitter

Use two clean source checkouts at the revisions under comparison and one
compatible [self-hosted seed](../../docs/development/self-hosting.md). To repeat
the [recorded source comparison](../evidence/observations/self-build-baseline.md#isolating-the-direct-wasm-fma-emitter),
use `76d4e565b18f7ca54da1c00758a6e7db0c19b631` as the baseline. For the
candidate, use the commit that introduced this benchmark. Find it with
`git log --diff-filter=A --format=%H -- benchmarks/src/self-host/fma_units.ts`.
Verify that `git rev-parse HEAD:compiler` in the candidate checkout returns
`8e7a8d3c78e742dc86a5f4022b88b1a99650d69b`.
Supply a package store hydrated with the releases in the checkouts' compiler
locks. Each capture runs a checked debug compiler build with strict floating
point and a fresh native cache. It saves the generated FMA C unit and makes
hard links to the object and explicit library inputs while the native stage
is live. Use a volume that supports hard links, such as NTFS. Run from the
checkout containing the benchmark harness. Set `$seed`, `$packages`,
`$before`, and `$after` to the seed executable, package store, and two source
checkouts, respectively. All output names below must be new.

```powershell
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts capture --seed $seed --package-cache $packages --source $before --output build/fma-before
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts capture --seed $seed --package-cache $packages --source $after --output build/fma-after
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts measure --tool msvc --baseline build/fma-before/fma.c --samples 1 --output build/fma-msvc-before
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts measure --tool msvc --candidate build/fma-after/fma.c --output build/fma-msvc-after
```

The measured MSVC baseline used one pair of `/Od` and `/O2` invocations. The
candidate used three samples at each optimization level, with the phases
grouped and in seven units. For Linux or WSL2, copy the generated C inputs to
an ext4 checkout of the benchmark and run both variants together. Keep the
runtime headers from the same source revision for the comparison. Record the
native compiler versions with the results.

```sh
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts measure --tool gcc --baseline build/fma-before/fma.c --candidate build/fma-after/fma.c --output build/fma-gcc
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts measure --tool clang --baseline build/fma-before/fma.c --candidate build/fma-after/fma.c --output build/fma-clang
```

The runner removes the Windows OS guard for both POSIX inputs. It records
per-invocation elapsed time and the sum for a layout. The seven-unit sum
includes seven sequential compiler launches. Use it to compare aggregate
compilation work in this setup. Parallel-build latency is a separate
measurement.

To compare the native scheduler on the same split C input, pass the captured
candidate translation unit to the native jobs benchmark. Use a supplied
self-hosted compiler, a new output directory on the host filesystem and,
for paired comparison, the verified compiler from the parent revision.
This invocation needs only the captured C file and a native toolchain.

On Apple Silicon, use a C translation unit from a native macOS arm64 compiler
build. Locate the generated definition in that build's cache and pass its
file as `--input`. The splitter keeps the macOS and arm64 target guards.

```sh
rg -l 'zeo_fn_\w+_wasm_fma_bits\([^\r\n]*\) \{' CACHE/generated -g '*.c'
```

Use the single match and retain its digest with the benchmark results.

```sh
mise run bench:native-jobs -- --compiler PATH --baseline-compiler PARENT \
  --input build/fma-after/fma.c --output artifacts/native-fma-paired --samples 3
```

Each sample rotates serial, default and two-job builds alongside the optional
parent. The builds compile a Zeo unit and the seven C units into a fresh
archive with cache reuse disabled. The runner checks the member and symbol
for each FMA unit, verifies that an archive with a removed member fails
that check, and links and runs a C caller against each complete archive.
It records input and compiler digests, elapsed time and the
[native job resource measurements](build-trace.md#native-compile-jobs).
Use `--timing-only` with a separate output directory for a comparison
with tracing disabled.

On Windows, recompile just the FMA object at `/Od` and `/O2` with `/Z7`, then
relink each version against the same captured objects and libraries. Use the
source checkout used for the capture so both replacements see the same headers.

```powershell
mise run toolchain -- node benchmarks/src/self-host/fma_units.ts relink --capture build/fma-after --source $after --output build/fma-relink
mise exec -- node benchmarks/src/self-host/fma_workload.ts --baseline build/fma-relink/zeo-Od.exe --candidate build/fma-relink/zeo-O2.exe --output build/fma-workload
```

The workload runner generates 64 exported FMA functions with alternating
f32 and f64 parameter types. It times a checked Wasm32 build in each order
across nine pairs after warmup, compares module bytes, and calls each export.
For the downstream VM controls, use the [VM commands](vm.md) with two modules
of size 32. Run the build harness with both captured compilers, the iteration
profile, and `cold` and `unchanged` cases. Alternate compiler order across
five measured pairs after warmup. Run the runtime harness with 350,000 rounds
and use its iteration and shipping outputs for the paired checksum control.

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
and their validation. Raw logs may include local paths. Run
`mise run test:scripts` for the simulated build controls.
