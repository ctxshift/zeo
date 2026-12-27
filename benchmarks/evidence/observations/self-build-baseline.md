# Compiler self-build bottlenecks

The [sample data](../named-reports/self-build-baseline.json) covers Windows x64 and macOS
arm64. Linux and WSL2 still need isolated measurements. Use these numbers
to select a focused experiment on the same host. The machines differ in
CPU, operating system, SDK and compiler.

## Where to spend time

1. **Windows native compilation.** Reusing all but one object on a private
   edit saved 662 seconds compared with a fresh build (difference of medians).
   The median fresh native compilation counter was 657 seconds. A separate
   [build trace](../../docs/build-trace.md) found one MSVC optimization
   hotspot. The unit for `checker/wasm_fma.zeo` took 315 of 823 C compilation
   seconds. One generated function, `wasm_fma_bits`, occupied 17,027 of
   20,972 lines. Time that unit in isolation when testing a split, with
   optimization, runtime checks and floating-point behavior unchanged.
2. **Windows unchanged builds.** The median was 380 seconds with no C
   compilation. A separate 379-second warm trace measured 243 seconds
   preprocessing and 83 validating the cache. [The Windows driver](../../../compiler/src/driver/native_toolchain.zeo)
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

### Isolating the direct-Wasm FMA emitter

See [the FMA benchmark procedure](../../docs/compiler-builds.md#direct-wasm-fma-emitter)
for fresh input capture, unit construction, relinking, and workload commands.

The retained Windows trace ranked `checker/wasm_fma.zeo` first by native
compile time. A scan of the cached C put it eighth by generated function
length. The larger `native_link` and `emit_checked_c` functions had 52,676
and 36,222 lines including debug directives, respectively. The three
largest units by bytes were `native_toolchain`, `intrinsics`, and `c_emit`.
Each of the 1,607 retained units included the bootstrap runtime and atomics.
The longest individual C lines were generated guide and LSP byte string
initializers. The large FMA function instead repeated result propagation
after individual writes to the byte stream.

The refactored emitter splits the operation into phases and shares adjacent
fixed opcode writes and repeated binary instruction sequences. The phases
share one C preamble and one object. An edit to another ordinary private
function can reuse that object. The emitter still assigns Wasm locals in
order and appends to one result block.

The focused comparison compiled the checked C with strict floating-point
flags. The split control put each phase into its own translation unit and
repeated the same generated preamble in each one. The grouped control kept
the same function definitions together. The WSL2 runs used ext4 scratch
with GCC and Clang and removed the Windows target guard from both generated
inputs. These are object compilation measurements, separate from frontend
work, linker work, and full host qualification.
The seven-unit rows sum sequential compiler invocations, including startup
for each one. Parallel build latency requires a separate measurement.

In the matched Windows-generated inputs, the largest FMA function shrank
from 17,028 to 3,274 C lines including debug directives. The entire FMA unit
shrank from 763,458 to 730,296 bytes. The grouped result includes one
55,589-byte generated preamble. Compiling the same phases separately repeats
that preamble seven times.

| Native compiler | Baseline `O2` | Grouped `O2` | Seven units `O2` | Baseline low optimization | Grouped low optimization | Seven units low optimization |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| MSVC 14.52, `/Od` | 337.901 s | 1.491 s | 3.964 s | 0.395 s | 0.208 s | 0.897 s |
| GCC 11.4, `-O0` | 0.862 s | 0.632 s | 0.785 s | 0.485 s | 0.332 s | 0.640 s |
| Clang 14.0, `-O0` | 0.680 s | 0.608 s | 1.387 s | 0.272 s | 0.258 s | 1.084 s |

Each cell is the median of three samples, except the single MSVC baseline
pair. MSVC reported 337.736 seconds in the optimizer for the baseline
`/O2` run. GCC's `-O1` median was 0.522 seconds before the change and 0.405
seconds with the grouped candidate. Clang's corresponding medians were
0.740 and 0.636 seconds. The shipped build profiles keep their existing
optimization and check settings.

A Windows relink control varied only the optimization of the new FMA C
object and held the other checked debug objects fixed. With `/Z7` in both
variants, it took 0.193 seconds to compile the object at `/Od` and 1.569
seconds at `/O2`. The resulting compilers took medians of 268.94 and 268.99
ms to build a checked module with 64 FMA exports, over nine alternating
samples after a warmup pair. The emitted modules were byte identical and
all exports returned the expected result.

The full Windows checked debug build from the retained self-hosted ancestor
completed in 795 seconds with the seeded cache. The trace recorded 33 native
object hits and 1,670 misses, with 139 seconds compiling C and 274 seconds
preprocessing it. The isolated object data provides the matched comparison.
In a paired runtime control on the bounded VM fixture with two modules of
size 32 and 350,000 rounds, the rebuilt compiler's iteration and shipping
outputs ran in 0.344 and 0.362 seconds, respectively.
Both profiles passed the checksum oracle. The baseline and candidate shipping
executables had the same PE `.text` digest.

Over five alternating VM build pairs after warmup, the baseline and candidate
medians were 3.307 and 3.269 seconds cold, and 1.037 and 1.038 seconds warm.
Every warm run reused all native objects and the link. The direct-Wasm FMA
control also reused checking on an unchanged build and after reverting a
private body edit. The edited module matched its clean build byte for byte.

## Cache entry experiment on Apple M2 Pro

The [cache limit experiment](../../docs/compiler-builds.md#vary-the-frontend-cache-entry-limit)
measured one cold and one unchanged build per limit, in three pairs.

| Entry limit | Cold median | Warm median | Warm frontend hits | Warm evictions per run |
| ---: | ---: | ---: | ---: | ---: |
| 16,384 | 277.8 s | 96.8 s | 0/3 | 240 |
| 32,768 | 277.5 s | 8.1 s | 3/3 | 0 |

Both groups reused 1,688 native objects on every warm run. Each resulting
compiler reported the expected language identity and built
`examples/atomics.zeo` with exit code 42. The larger limit is now the
self-hosted default. The experiment applies the same byte cap to both limits.

## Controlled series

Run [bench:self-build](../../docs/compiler-builds.md#compiler-self-build) three times per host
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

The [Rust task](../../docs/compiler-builds.md#rust-compiler-build) measures a different job.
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
