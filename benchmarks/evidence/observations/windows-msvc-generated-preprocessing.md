# MSVC preprocessing of retained compiler C

The [optimized Windows self-build](windows-optimized-self-build.md) retained
1,708 generated C units and reused all generated and native objects and the
link during its unchanged build. Its aggregate preprocessing phase took
154.28 seconds across 106 child invocations. The trace did not identify each
invocation as generated or native, or as initial or replay.

Separate replays staged the 1,708 verified C blobs from the earlier
qualification snapshot, then invoked x64 MSVC 19.52.37029 with C17, UTF-8,
iteration optimization, debug information and strict floating point. They
used an unchanged temporary directory and the same ordered runtime and
ambient include roots. Each generated sweep used 36 invocations of `/P /EP`,
with at most 48 inputs per invocation. A native-only replay used the 17
compiler, Core and Std sources with one `/P /EP` invocation per source.

| Inputs | Sweep | Processes | Tool wall | Transcript bytes |
| --- | --- | ---: | ---: | ---: |
| Generated C | Initial | 36 | 76.17 s | 1,584,171,151 |
| Generated C | Replay | 36 | 74.37 s | 1,584,171,151 |
| Native C | Initial | 17 | 3.87 s | 47,547,140 |
| Native C | Replay | 17 | 3.73 s | 47,547,140 |

Tool wall includes launch and writes. It excludes copying the source blobs,
reading the transcripts after the process exits, and validation inside Zeo.
The figures come from separate tool runs and cannot partition the exact
154.28 seconds of the historical diagnostic. Both retained-input replays
place most of the work in generated C and show comparable initial and replay
costs for each input class.

A 20-launch control used a translation unit with no includes and produced
32 bytes per invocation. Process wall time had a median of 33.11 ms and a
range of 30.51–44.34 ms. The control includes minimal preprocessing and output
I/O alongside launch. The reduction in child CPU during the paired builds
also captures work inside MSVC.

The [generated C edit cycle](../../docs/build-trace.md#msvc-generated-c-edit-cycle)
provides a smaller control. On the optimized baseline, the unchanged build
reused all 105 objects and the exact linked image. Six C preprocessor
invocations used 6.09 of its 8.02 seconds. A private function edit rebuilt
one object, relinked and matched a separate clean executable. The standalone
check took 0.08 seconds for each scenario.

## Initial matched compiler self-build

The baseline and guarded-preprocessing candidate each built the same compiler
source at `108ba25ec9213e77bade02963c4c64104bca6274`. Both used checked iteration,
strict floating point, the system linker, the locked package store, and the
same native tools and temporary paths. The host ran Windows x64 build 26300
with NTFS, the Balanced plan, and an Intel Core i7-11700K with 16 logical CPUs.
The timer covered traced `zeo build --timings --explain` process wall time.

| Compiler | SHA-256 |
| --- | --- |
| Baseline | `0992cbd1bb276afac1b45400a78dd773a4591379d7ad4e2487cd3bec2b939b6a` |
| Candidate | `520dfce2e4b8ef355b1a3383cbb13441a96745962c23650ca2637b927cf3c649` |

Each compiler kept a private cache with a 2 GiB byte cap and a 65,536-entry
cap. A prior setup run at the default limit evicted 1,508 entries and rebuilt
five objects, so it was excluded. The larger cap kept the inherited records
and the current build resident. The candidate's 401.01-second setup rebuilt
its compiler-specific frontend state and populated its link record without
compiling any C objects. Setup and the per-compiler executable copy were
outside the timed samples. Each timed build reused 1,743 objects and the
link, preserved its prior image digest, and saw zero evictions or semantic
checking work.

| Run order | Build wall (s) | MSVC preprocesses | Preprocess wall (s) | Child preprocess CPU (s) | Validation wall (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline 1 | 209.33 | 106 | 160.69 | 155.66 | 24.37 |
| Candidate 1 | 163.81 | 71 | 92.44 | 84.11 | 64.89 |
| Baseline 2 | 201.17 | 106 | 159.44 | 154.89 | 23.31 |
| Candidate 2 | 159.96 | 71 | 93.59 | 84.81 | 60.03 |

The median fell from 205.25 to 161.89 seconds (21.13%). The slower candidate
sample finished 37.36 seconds ahead of the faster baseline sample. The
candidate performed 35 fewer generated batch replays. Validation cost
increased as the driver authenticated the streamed transcripts and checked
the guarded inputs.

A separate replay of the qualified snapshot processed the same 1,726
generated units in 36 batches per sweep. Each sweep produced 1,600,883,862
bytes with identical hashes. The first batch produced 54,819,981 bytes.
The 35 omitted replay batches account for 1,546,063,881 bytes of raw
transcript payload in that control. The timed runs counted tools and phase
time. The byte count excludes the authenticated stream delimiters and
diagnostic logs.

The 105-unit control also ran once per compiler in the same tool environment.

| Fixture state | Baseline build (s) | Candidate build (s) | Baseline check (s) | Candidate check (s) | MSVC preprocesses |
| --- | ---: | ---: | ---: | ---: | --- |
| Clean | 14.24 | 14.02 | 0.084 | 0.082 | 6 → 6 |
| Warm | 9.62 | 6.59 | 0.076 | 0.078 | 6 → 4 |
| Private body edit | 10.23 | 9.08 | 0.075 | 0.078 | 6 → 6 |

The private edit rebuilt one object and relinked with each compiler.
Changed and shadowed headers matched clean results after one guarded attempt
and live fallback. Missing and concurrently edited headers preserved the
prior executable. Matched full compiler clean and edit latencies and Linux
and macOS build timings remain unmeasured.

## Matched self-build after the guard repair

The [matched warm runner](../../docs/build-trace.md#paired-unchanged-self-builds)
built the compiler source at `7c82b57b5eb1f48b95cdf3a29e69de7bac9b0ceb`
using the same toolchain, profile, cache limits, and temporary paths as the
initial qualification. It recorded these SHA-256 digests.

| Compiler | Executable used to build | Image reused in each warm sample |
| --- | --- | --- |
| Baseline | `0992cbd1bb276afac1b45400a78dd773a4591379d7ad4e2487cd3bec2b939b6a` | `1845e3f2ea2bae25861f639c3686ccc2a2d7eefd71a0cf11b6236b0341a76a38` |
| Repaired candidate | `1845e3f2ea2bae25861f639c3686ccc2a2d7eefd71a0cf11b6236b0341a76a38` | `aea5f578bc07635834bea2279daa97d867d825c4e7ff151f900f4d0cf4a24805` |

Each timed build reused all 1,743 objects and the link, preserved its image
digest, and had a checked frontend hit and zero cache evictions. The candidate
setup took 399.26 seconds to populate its frontend and link records. It reused
all objects and is outside the timed samples.

| Run order | Build wall (s) | MSVC preprocesses | Preprocess wall (s) | Child preprocess CPU (s) | Cache validation wall (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline 1 | 259.00 | 106 | 161.65 | 156.89 | 67.23 |
| Repaired candidate 1 | 163.96 | 71 | 92.46 | 84.06 | 63.87 |
| Baseline 2 | 206.81 | 106 | 159.52 | 155.33 | 23.63 |
| Repaired candidate 2 | 161.86 | 71 | 93.35 | 85.05 | 60.69 |

The median fell from 232.91 to 162.91 seconds (30.05%). The first baseline
spent 67.23 seconds in cache validation versus 23.31–24.37 seconds in the
initial qualification. Its preprocessing wall time was close to the initial
baseline's 159.44–160.69 seconds. The cause of the validation variation remains
undetermined, and the median reflects that variation with two samples per
compiler. The fastest baseline (206.81 seconds) still took 42.85 seconds
longer than the slowest repaired candidate (163.96 seconds), a 20.72% reduction
relative to that baseline. The candidate avoided 35 generated batch replays
in each warm sample.

A 50-object fixture with relative headers used four preprocessor calls when
cold and three when warm, with full object and link reuse. An early or
duplicated include marker caused live replay, yielding five calls and
preserving the image. A shadow introduced during the later batch caused
the driver to reject the build and preserve the prior image. The recovered
and clean builds both exited 43. The native input guard controls also reject
an unresolved shadow symlink in an include root or a quoted-include parent
and detect creation of a regular shadow file. The old guard allowed an
unresolved shadow to become usable and change a later MSVC transcript.

### Telemetry application controls

The generated C edit cycle used a 105-object telemetry program that calibrates,
filters, and aggregates synthetic readings. Each row measures a standalone
check and a separate build. The alternate compiler was the initial candidate
listed above.

| Fixture state | Check (s) | Build (s) | Preprocesses | Object hits | Link hits |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cold | 0.228 | 41.717 | 6 | 0 | 0 |
| Warm | 0.162 | 7.138 | 4 | 105 | 1 |
| Private body edit | 0.165 | 9.590 | 6 | 104 | 0 |
| Private edit, clean oracle | 0.175 | 48.951 | 210 | 0 | 0 |
| Changed floating-point flag | 0.162 | 44.205 | 6 | 0 | 0 |
| Changed flag, warm | 0.166 | 8.930 | 4 | 105 | 1 |
| Changed flag, clean oracle | 0.175 | 50.038 | 210 | 0 | 0 |
| Changed compiler | 0.190 | 9.378 | 6 | 105 | 1 |
| Changed compiler, clean oracle | 0.184 | 49.649 | 210 | 0 | 0 |
| Header edit | 0.159 | 40.208 | 7 | 0 | 0 |
| Header edit, clean oracle | 0.163 | 43.662 | 210 | 0 | 0 |
| Header shadow | 0.171 | 37.821 | 7 | 0 | 0 |
| Header shadow, clean oracle | 0.173 | 44.418 | 210 | 0 | 0 |

The warm run preserved its exact image. The private edit rebuilt one object,
relinked its dependent image, and matched the clean result. The compiler
change missed its compiler-specific frontend record and reused compatible
objects and the link. Flag, header, and shadow controls matched their
corresponding clean executable results.

| Missing header build | Check (s) | Build (s) | Build exit |
| --- | ---: | ---: | ---: |
| Cached | 0.163 | 3.658 | 1 |
| Clean oracle | 0.183 | 0.306 | 1 |

Both missing-header runs produced the same normalized MSVC C1083 and Zeo
E9000 diagnostics and preserved the previously linked executable. Matched
full compiler clean and edit latencies and Linux and macOS build timings
remain unmeasured.

### Serial application timing control

The telemetry controls above ran alongside other work. For a separate timing
comparison, the baseline and final compiler ran the 105-unit telemetry cycle
serially in fresh directories with `--telemetry` alone. The final compiler
SHA-256 was `4d2df5743c763cde8a0e9df00af7942d2cb9c937b5615db8e35584c8300c6e1c`.
The paired compiler self-builds used the repaired image listed above, before
the final change to reject unknown observation statuses.

| Application state | Baseline check (s) | Final check (s) | Baseline build (s) | Final build (s) |
| --- | ---: | ---: | ---: | ---: |
| Cold, one sample | 0.170 | 0.164 | 37.611 | 35.836 |
| Warm, one sample | 0.164 | 0.158 | 11.802 | 7.602 |
| Private edit, median of five | 0.164 | 0.167 | 10.245 | 11.220 |

Both warm builds reused all 105 objects and the link. Preprocessing calls
fell from six to four. Each private edit changed the first station's calibration
offset, rebuilt one object and relinked. The first edit matched a clean build.
Four more pairs alternated compiler order and checked the expected exit codes
44 through 47. Baseline edits took 9.447–11.033 seconds and final edits took
9.620–13.355 seconds. The final median was 0.975 seconds slower. Linking and
cleanup accounted for 3.02 seconds of the first pair's 3.11-second gap.
The link spike did not recur and cleanup varied on both compilers. Subtracting
link and cleanup wall time from each sample gives medians of 9.207 seconds
for the baseline and 9.146 seconds for the final compiler. These
samples do not establish a private-edit speedup or isolate a cause for the
median difference.
