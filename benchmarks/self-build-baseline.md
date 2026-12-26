# Compiler self-build bottlenecks

The [sample data](self-build-baseline.json) covers Windows x64 and macOS
arm64. Linux and WSL2 still need isolated measurements. Use these numbers
to select a focused experiment on the same host. The machines differ in
CPU, operating system, SDK and compiler.

## Where to spend time

1. **Windows native compilation.** Reusing all but one object on a private
   edit saved 662 seconds compared with a fresh build (difference of medians).
   The median fresh native compilation counter was 657 seconds. A separate
   [build trace](README.md#self-hosted-native-build-trace) found one MSVC optimization
   hotspot. The unit for `checker/wasm_fma.zeo` took 315 of 823 C compilation
   seconds. One generated function, `wasm_fma_bits`, occupied 17,027 of
   20,972 lines. Time that unit in isolation when testing a split, with
   optimization, runtime checks and floating-point behavior unchanged.
2. **Windows unchanged builds.** The median was 380 seconds with no C
   compilation. A separate 379-second warm trace measured 243 seconds
   preprocessing and 83 validating the cache. [The Windows driver](../compiler/src/driver/native_toolchain.zeo)
   preprocesses before object lookup and again in `NativePass.Verify`.
   This accounted for 3,254 invocations for 1,627 object hits. The second
   pass rejects changed inputs before publication. Test dependency-based
   validation against header changes, newly shadowed includes, flags,
   toolchain changes and edits during compilation before removing any replay.
3. **Mac frontend reuse.** The entry-limit experiment below recovered
   88.7 seconds on an unchanged build. Check that a single compiler build's
   working set survives pruning before tuning individual checker routines.

Only the entry-limit experiment varies one setting. The Windows trace used
an instrumented compiler source tree and overlapping development work.
Its phase times identify costs, not projected savings. Never add inclusive
`--timings` phases to their nested counters.

## Cache entry experiment on Apple M2 Pro

Using the same seed, run one cold and one unchanged build per output
directory. In a POSIX shell from the repository root, run this for each
limit in order 16,384 then 32,768, reverse the order for pair two and
repeat the first order for pair three. Set `LIMIT` to `16384` or `32768`
and `OUT` to a new directory each time.

```sh
ZEO_CACHE_MAX_ENTRIES="$LIMIT" ZEO_CACHE_MAX_BYTES=536870912 \
mise run bench:build-trace -- --compiler build/zeo-dev --output "$OUT" \
  --samples 1 --timeout 1100 -- compiler/package.toml --target zeo-dev \
  --locked --package-cache compiler/.zeo-packages --profile iteration \
  --runtime-checks on --float-mode strict --linker system --timings
```

| Entry limit | Cold median | Warm median | Warm frontend hits | Warm evictions per run |
| ---: | ---: | ---: | ---: | ---: |
| 16,384 | 277.8 s | 96.8 s | 0/3 | 240 |
| 32,768 | 277.5 s | 8.1 s | 3/3 | 0 |

Both groups reused 1,688 native objects on every warm run. Each resulting
compiler reported the expected language identity and built
`examples/atomics.zeo` with exit code 42. The larger limit is a per-command
workaround for this workload. The byte cap still applies. The standard
self-build harness deliberately resets both limits, so use the trace task
for this experiment. It builds the unmodified compiler with the normal
toolchain cache, separate from the five-scenario series.

## Controlled series

Run [bench:self-build](README.md#compiler-self-build) three times per host
with independent output directories, one native worker, strict floating
point and checks enabled. No other builds ran on each machine during
measurement. The OS file cache was left intact. Setup and executable
checks ran outside the timer. Each of the 30 outputs passed build identity,
guide identity and compile-and-run checks. Both hosts rebuilt exactly one
native object per private edit and zero on unchanged builds.

Each cell gives the median and provisional investigation budget in seconds.
Compare three-run medians. Investigate above the larger of the maximum
observation and 105% of the median, rounded up to a second. These are
initial thresholds for similar machines, not process deadlines.

| Scenario | Windows x64 | macOS arm64 |
| --- | ---: | ---: |
| Fresh | 1,224 / 1,286 | 272 / 286 |
| Unchanged | 380 / 400 | 99 / 105 |
| Private edit | 563 / 591 | 99 / 104 |
| Public edit | 1,232 / 1,294 | 276 / 290 |
| Revert | 1,251 / 1,314 | 275 / 289 |

The JSON preserves individual wall times rounded to milliseconds,
sample standard deviations (divisor n − 1), cache counts and selected
compiler counters in run order. `check_ms` includes emission. The seed
builds used the same compiler sources as the recorded revision. Hashes
identify the binaries, native tools, environment, source and package
inventories. The latter two inventories share a combined SHA-256 over the
report's JSON inputs excluding the host-specific harness hashes.

## Optional Rust reference

The [Rust task](README.md#rust-compiler-build) measures a different job.
Cargo uses one worker, release optimization level 3 and no debug assertions
or overflow checks. It builds the Rust compiler library and executable,
without the LSP binary. The self-hosted compiler consumes installed package
sources and uses the checked iteration profile. Neither comparison measures
the time to compile an end-user program. The comparator checkout recorded
in the JSON has the same Cargo manifests, lockfile, Rust sources, build SDK
and atomics fixture as the top-level baseline revision. Checkout line
endings can change file hashes between Windows and macOS.

On macOS three empty-target builds had a median of 253.3 seconds. Removing
only the Zeo package and retaining dependencies reduced that to 149.3 seconds.
On Windows one completed pair measured 478.8 and 271.9 seconds. The Windows
series was interrupted during the next empty-target build. Its partial
pair is excluded and the single completed pair cannot establish variance.
All included Rust builds passed the compiler identity and atomics checks.
