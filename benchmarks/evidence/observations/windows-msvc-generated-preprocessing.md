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

## Hashing authenticated generated spans

The post-replay baseline was the final compiler identified above. A probe
reframed 48 retained compiler transcripts into 54,418,351 bytes, then ran
the checked iteration span search and digest on those bytes. Four serial
samples used the same in-memory payload. The file operations used the same
payload in a disposable NTFS directory. The open probe included close, the
producer probe included sequential reads, and the copy probe used
`CopyFileW`. These probes isolate operations. Their times do not add up to
a traced build phase.

The [runnable operation probe](../../docs/build-trace.md#isolated-msvc-cache-operations)
reproduced the first batch from the retained live-output replay of 1,708
generated units. It sorted the 48 filenames and produced a framed file
with the historical SHA-256
`0222e79b6dd4affd4ac6dc899f2e337831e633771b2825f5f7acc0251fd2bb34`.
The producer read count in the table follows its 64 KiB chunk size and
EOF read.

| Probe | Operations per sample | Payload bytes per sample | Range (s) |
| --- | ---: | ---: | ---: |
| Open and close | 100 | 0 | 0.00256–0.00284 |
| Read from an open file | 1 | 54,418,351 | 0.00864–0.01590 |
| Read and hash the producer file | 832 reads including EOF | 54,418,351 | 0.17650–0.18470 |
| Search for span boundaries | 48 | 54,418,351 | 0.06163–0.06580 |
| Hash framed spans in checked Zeo | 48 | 54,417,151 | 1.16741–1.20709 |
| Hash the same spans with the production CNG adapter | 48 | 54,417,151 | 0.02780–0.03105 |
| Copy a file | 1 | 54,418,351 | 0.01382–0.01671 |
| Rename into an empty destination | 1 | 0 | 0.00062–0.00083 |
| Replace a preexisting output file | 1 | 0 | 0.00384–0.00436 |
| Delete the final file | 1 | 54,418,351 | 0.00384–0.00423 |

Span hashing was the largest avoidable cost in the probe. The driver now
uses its existing byte digest adapter for each authenticated span. On
Windows it uses CNG for byte slices from 32 KiB through the API's 32-bit
length limit. The software implementation handles smaller slices and
provider failures. The timed adapter matched an independent SHA-256 oracle
for each of the 48 spans. The change preserves the SHA-256 cache key, producer
and include-log authentication, per-object staged-copy validation, and the
ordering of atomic publication. It adds no invalidation for an ordinary
private Zeo edit. A changed emitted unit still invalidates its object and
dependent link.

The Windows x64 telemetry control used 105 generated objects, checked
iteration, strict floating point, the system linker, and separate caches.
Each compiler ran one serial cycle on the same NTFS host. The timing rows
below show baseline → candidate. Phase times are exclusive driver wall
times. Compile waits can overlap child work, so summed child CPU time
measures different work from the critical path.

| State | Check (s) | Build (s) | Preprocess (s) | Validate (s) | C compile wait (s) | Link (s) | Cache publish (s) | Output publish (s) | Cleanup (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Cold | 0.188 → 0.200 | 41.561 → 39.388 | 7.289 → 6.288 | 0.564 → 0.594 | 29.669 → 27.888 | 0.469 → 0.271 | 0.954 → 1.029 | 0.009 → 0.010 | 0.070 → 0.073 |
| Warm | 0.159 → 0.166 | 7.231 → 6.440 | 4.927 → 4.584 | 2.002 → 1.552 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0.047 → 0.043 |
| Private edit | 0.157 → 0.166 | 10.930 → 10.025 | 5.922 → 6.090 | 0.937 → 1.126 | 0.095 → 0.096 | 1.458 → 0.247 | 0.551 → 0.568 | 0.010 → 0.009 | 1.060 → 0.872 |

Both compilers recorded six, four, and six preprocessor invocations and
peaks of four, zero, and one in-flight compile jobs for cold, warm, and
private edit respectively. Each warm build verified and staged 105 object
files totaling about 2.69 MB and read 13,650 bytes of object sidecars. Both
reused their exact previously linked image. The private edit verified 104
cached objects totaling about 2.66 MB, read 13,520 bytes of sidecars,
compiled one object and relinked. The edited and independently rebuilt
executables returned 43. Cold and edited builds each published one
791,552-byte image. Warm builds had no image publication.

An independent MSVC replay measured 30,134,482 raw transcript bytes per
three-batch sweep for each snapshot, before and after the edit. Each
snapshot's two sweeps agreed byte for byte. Those measurements exclude
framing and include logs. They characterize the payload size separately
from driver validation, staging copies and cleanup.

Warm validation fell by 0.450 seconds. The cold samples spent most of the
critical path waiting for MSVC compiles. The private edit's wall difference
was smaller than its link-time difference, and the edit missed the checked
manifest needed for guarded batch capture. The single cold and private-edit
samples do not establish speedups for those states.

### Matched warm compiler self-build

One matched pair built the same compiler source using the 2 GiB and
65,536-entry cache limits. The two compilers used the same MSVC tools,
locked package store, temporary directory, destination, and build flags.
The candidate compiler SHA-256 was
`970b99684aa7639eb5f60724d5b9665e636982808cf01efe1126abe96bfa05d6`.
The historical receipt recorded HEAD
`7717956cacb9354100ec3a94251d551115686a61`. Both builds used that
revision plus the compiler changes in
`fcbecfce673edf3ddab8ae3d6364b2524d0a5260`. To reproduce those source
inputs, use the compiler and runtime tree at the latter commit. The binary
Git diff between these revisions, restricted to `compiler` and
`src/codegen/runtime` and emitted as LF, has SHA-256
`cf2ff1349ba9a7c599429654a033eab161d5d5ff92b634038eb614074d0e03f5`.
It matched the retained compiler patch after newline normalization.
The historical receipts did not record the power scheme or background
load at each sample. Those conditions are unknown.

The bootstrap populated a private native cache. The temporary paths and
launcher environment in the MSVC context differ from the retained cache's
context, so its copied objects missed during that setup.
The candidate's 419.79-second setup populated its compiler-specific
frontend and link records by reusing all 1,743 native objects. Setup is
outside the table.

| Compiler | Build wall (s) | Preprocess wall (s) | Preprocess child CPU (s) | Validation wall (s) | Validation driver CPU (s) | Cleanup wall (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline | 185.053 | 94.768 | 86.328 | 82.343 | 51.516 | 0.585 |
| Candidate | 137.260 | 94.704 | 85.281 | 35.288 | 20.266 | 0.712 |

Both timed builds reused their checked manifest, all 1,743 objects, and
the link. They ran 71 preprocessors with no C compiles, cache evictions or
output replacements. Each retained its prior image and verified
66,355,802 bytes of generated object content and 224,380 bytes of object
sidecars. Build wall fell by 47.794 seconds (25.8%) in this pair. Validation
used 31.250 fewer seconds of driver CPU with comparable preprocessing
wall. The current baseline's validation exceeded the 60.69–63.87 seconds
in the earlier comparison. The matched pair measures this cache and
workspace, and one pair does not characterize run-to-run variance.

The focused receipts, operation probes and paired self-build receipt
are retained with their raw trace logs. The Windows timings cover one
host. WSL2 verified the portable byte digest against an independent
SHA-256 implementation. Full Linux and macOS compiler timings were
outside this comparison.

The shared-cache recovery control simulated interrupted publication by
moving the object sidecar away after a complete build. It verified that
the remaining object missed and the next build restored a valid entry.
That control does not exercise a process kill during publication.

## Reusing verified generated dependencies

One [paired unchanged self-build](../../docs/build-trace.md#paired-unchanged-self-builds)
with `--samples 1 --proof-reuse` measured the same 238 compiler source files
on Windows x64 build 26300, an i7-11700K with 16 logical CPUs, Balanced power
and NTFS. Desktop services remained active. No other build or benchmark ran
during the pair. Both runs used iteration mode, runtime checks, strict
floating point, the system linker and separate caches capped at 2 GiB and
65,536 entries each. Source, compiler and tool digests and the power plan
were checked across the run.

| Warm measurement | Live preprocessing | Verified reuse |
| --- | ---: | ---: |
| Build wall, seconds | 142.160 | 38.330 |
| MSVC preprocessing calls | 72 | 34 |
| Preprocessing wall, seconds | 95.196 | 8.526 |
| Cache validation wall, seconds | 36.314 | 21.295 |
| Cache validation driver CPU, seconds | 21.594 | 7.328 |

Both builds reused the checked manifest, 1,735 generated objects, 17 native
objects and the link. Each verified 66,659,421 generated object bytes and
225,550 sidecar bytes, preserved its own executable and evicted no entries.
Verified reuse saved 103.83 seconds (73%) in this pair. One pair cannot
establish run-to-run variance or predict a clean build.

The candidate's separate setup took 369.258 seconds. Switching compiler
invalidated the frontend and link while retaining all objects. Setup
recorded 38 generated preprocessing calls and 1,664,317,778 transcript bytes.
The warm candidate reused all 1,735 generated units with zero generated
calls and bytes. Its remaining 34 calls covered native sources. The baseline
reported aggregate preprocessing only.

The baseline and candidate SHA-256 prefixes were `970b99684aa7` and
`0de7095d6f7f`. The source input digest began `af6dbd9d8058` and the
MSVC compiler and linker digests began `87b094e4fb3c` and `6089fbb8ca5d`.

### Application control

The 105-unit telemetry application used `--telemetry --headers` in both
cycles and `--proof-reuse` on the candidate. Standalone check times are
separate from build wall time. Each cell is one observation in seconds.

| Scenario | Baseline check | Candidate check | Baseline build | Candidate build |
| --- | ---: | ---: | ---: | ---: |
| Cold | 0.163 | 0.181 | 43.479 | 42.465 |
| Unchanged | 0.170 | 0.159 | 6.702 | 2.795 |
| Private edit | 0.160 | 0.157 | 9.982 | 7.452 |

The candidate first primed its dependency record in 6.560 seconds with
four preprocessing calls. The unchanged build skipped all four and reused
the exact image. Corrupting the record restored four live calls. The next
build took 1.139 seconds with none. The private edit revalidated one batch
of 48 units and reused the other 57 records. It compiled one object,
reused 104 and relinked, returning 43 like the no-cache control. The edit
required three preprocessing calls compared with six in the baseline.

## Validating generated objects before staging

The Windows x64 comparison used the same host, Balanced power plan, cache
limits and checked iteration settings as the preceding pair. Both compilers
supported generated dependency reuse. The baseline compiler digest began
`0de7095d6f7f`, the candidate `71d69c66f270` and the matched source input
digest `fd80f25a60b3`. Separate setup runs populated the dependency records
and compiler-specific frontend caches before the timed builds.

| Unchanged compiler build | Stage on lookup | Stage only for a link |
| --- | ---: | ---: |
| Build wall, seconds | 34.961 | 27.690 |
| Cache validation wall, seconds | 18.517 | 12.651 |
| Cache validation driver CPU, seconds | 6.938 | 4.703 |
| Object integrity, seconds | 7.557 | 0.348 |
| Preprocessing wall, seconds | 8.810 | 8.836 |

Both timed builds reused the checked manifest, all 1,744 generated objects,
17 native objects and the link. Generated preprocessing calls and transcript
bytes were zero. Each build checked 66,789,605 generated object bytes and
226,720 sidecar bytes. Both still ran 34 native preprocessing calls.
Validation wall fell 31.7% and build wall fell 20.8% in this single pair.
Object integrity overlaps validation. The phase savings cannot be added.

The reader scans for line breaks before validating individual fields.
On a 3,527-line sample, validating every remaining suffix had passed
422,588,119 bytes through text validation for a 234,449-byte payload.
A separate warm probe over 1,735 generated inputs reduced path pinning
from 0.48–0.49 seconds to 0.08–0.09 seconds with an exact-path index.
These probes isolate work and do not assign the entire wall-time change
to one optimization.

### Relink and edit controls

Forcing a relink by copying each warmed cache without its link entries took
84.721 seconds for the baseline and 85.206 for the candidate. Both reused
all 1,761 objects, ran no generated preprocessing, linked once and produced
a working compiler. The copied caches make this a separate workload. The
candidate hashes staged copies against the selected digests before linking.
Integrity time includes this second pass. File and byte counters count the
original cache entries only, so they understate total reads on relinks.

The 105-unit telemetry control used the same header fixture as the earlier
application cycle. These runs occurred at different times on the same host.

| Scenario | Earlier check | Candidate check | Earlier build | Candidate build |
| --- | ---: | ---: | ---: | ---: |
| Cold | 0.181 | 0.163 | 42.465 | 57.491 |
| Unchanged | 0.159 | 0.203 | 2.795 | 0.777 |
| Private edit | 0.157 | 0.161 | 7.452 | 8.593 |

Times are seconds. The cold C compile phase alone varied from 31.44 to
45.09 seconds. A separate same-session cold pair took 39.51 and 38.54
seconds. After priming, four successive changes to the first station's
private calibration offset alternated compiler order on each edit. Each
compiler had its own cache. All eight builds reused 104 objects and 57
dependency records, compiled one object and linked once. Exit codes were
43 through 46. The first edit also matched the no-cache application result.

Mean edit wall time rose from 7.53 to 7.97 seconds. Cleanup accounted for
0.39 seconds of the 0.44-second difference, varying from 0.05 to 1.62
seconds across the eight builds. Mean cache validation was 0.98 versus
1.00 seconds. The observed speedup applies to unchanged builds. Edits
that require linking still pay the staging cost.
