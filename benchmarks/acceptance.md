# Frozen corpus evaluation

See the later [serializer iteration follow-up](serializer-iteration.md) for
five-sample runtime results and private-edit snapshots across all workloads.

## Latest result: working benchmarks, performance targets not met

The [complete follow-up report](reports/9186c0747f3caf34a5a708c9258a2c3ac9830af429f88809be6ba5da60ad4008.json)
records the first successful functional run of the entire frozen corpus:
**12 cold builds, 42 edit/diagnostic samples, and 80 runtime samples** all produce
the expected results. Measurement started at 14:18:05 UTC on September 16, 2026,
using compiler revision `7ee802c` (SHA-256
`81ab04068a97597ba239e0c799989cf470dc33a04f82cbdf4a03d4bc8dc9d796`).
The original workload, harness, parameters, checks, weights and targets are
unchanged; the copied manifest changes only the compiler hash.

Cold compiler wall time excludes native helper setup. Private-edit time includes
compilation, linking, publication and executable launch; each median and maximum
comes from three independently restored baseline-cache samples.

| Workload | Cold debug | Cold iteration | Cold shipping | Private edit median / maximum |
| --- | ---: | ---: | ---: | ---: |
| Parser | 6.539 s | 9.201 s | 12.391 s | 2.407 / 2.438 s |
| Containers/serializer | 45.867 s | 75.513 s | 93.943 s | 20.338 / 21.384 s |
| Scoped services | 11.427 s | 19.820 s | 21.413 s | 3.181 / 3.339 s |
| VM | 11.193 s | 23.303 s | 25.456 s | 5.747 / 6.329 s |

Every private-edit workload still misses the two-second goal. Runtime medians
use five samples per profile, with the same independent checksum oracles:

| Workload | Iteration median | Shipping median | Ratio | At most 1.05? |
| --- | ---: | ---: | ---: | --- |
| Parser | 0.745328 s | 0.746232 s | 0.9988 | Yes |
| Containers/serializer | 0.945534 s | 0.798103 s | 1.1847 | No |
| Scoped services | 0.284016 s | 0.330768 s | 0.8587 | Yes |
| VM | 0.198248 s | 0.182994 s | 1.0834 | No |

The equally weighted geometric mean is **1.0243**, but the per-workload failures
still make acceptance fail. Container generic, concrete, dynamic and manual dispatch
ratios are respectively 1.4748, 1.4107, 0.9086 and 1.4264; these remain separate
comparisons and do not change the serializer's weight. The command exits with
status one because performance targets fail, rather than because a benchmark
cannot build or execute. Short samples do not establish statistical confidence.

Response files fix native invocation limits, independent reflection roots receive
separate bounded budgets, and MSVC's existing `/MP` scheduler compiles independent
units concurrently. Unchanged observation records avoid writes, and rebuildable
cache files use buffered atomic publication. The
[backend research](../docs/research/c-backends-and-clang-interop.md) records the
existing compiler mechanisms behind these choices. Tests finished before this
measurement; the editor was open, with no competing compilation, test or benchmark
process, on the same Windows/MSVC workstation and Balanced power plan.

The next bottleneck is large warm-cache traversal: the container's unchanged build
reuses all 2,491 native objects yet takes roughly 20 seconds. Much of that time is
outside the currently named phases; filesystem/metadata work needs a focused
measurement before selecting a change. Serialization and VM runtime gaps also
remain unresolved. None of these results justifies relaxing the targets.

The append-only [history and trend tables](history.md) retain the original failed
run, completed observations from interrupted diagnostic runs, and this full run.
Earlier partial timings are labeled explicitly; failures are never counted as
successful-build improvements.

## Initial result: acceptance not established

The [Windows report](results/acceptance-windows.json) records the complete attempted
run. The manifest was frozen at 04:07:57 UTC on September 16, 2026; measurement
started at 04:11:00 UTC. One of twelve clean builds produced a verified executable.
Every optimized-iteration baseline failed, so full-scale warm-edit samples,
runtime ratios, dispatch comparisons and the aggregate ratio are **unavailable**.
The two-second and 5% goals remain unchanged; these results do not establish
feasibility.

Compiler wall seconds to completion or failure (native helper setup excluded):

| Workload | Debug | Iteration | Shipping | Outcome |
| --- | ---: | ---: | ---: | --- |
| Parser | 33.799 | 52.221 | 36.869 | Link launch fails in every profile |
| Containers/serializer | 1.013 | 1.010 | 0.970 | Reflection budget exhausted in every profile |
| Scoped services | 68.087 | 103.117 | 67.373 | Debug passes; optimized link launches fail |
| VM | 42.661 | 104.401 | 46.866 | Link launch fails in every profile |

The parser, services and VM compile their 257, 201 and 301 C units respectively.
Windows rejects eight final compiler-driver link invocations with OS error 206
(command length); the shorter service debug invocation succeeds. These failed
times exclude successful linking and must not be compared as finished-build
performance. The container program reaches a reflected field projector and
reports its execution limit. No case hit the runner's 120-second timeout.

The captured host has 31.8 GiB RAM, Samsung NVMe storage, the Balanced power plan,
and MSVC 19.44.35222. Tests finished before measurements; builds ran sequentially
with the editor open and no concurrent test or benchmark processes.

### Separate small-fixture evidence

Earlier five-sample runtime medians are useful diagnostics, with different scale
and parameters; they are **not substitutes** for missing frozen-corpus data:

| Workload | Iteration | Shipping | Evidence |
| --- | ---: | ---: | --- |
| Parser | 0.349907 s | 0.359405 s | [Report](results/parser-runtime-windows.json) |
| Container serializer | 0.475734 s | 0.304032 s | [Report](results/containers-serializer-windows.json) |
| Scoped services | 0.264265 s | 0.299000 s | [Report](results/services-runtime-windows.json) |
| VM | 0.118683 s | 0.117376 s | [Report](results/vm-runtime-windows.json) |

The small serializer exceeds the 5% goal by a substantial margin: iteration is
about 56% slower. At that revision, small private edits also took over five seconds,
with native toolchain identity validation consuming most of that time. The
[toolchain validation follow-up](toolchain-validation.md) reduces that overhead
while retaining full content checks. No aggregate is formed
from these preliminary fixtures. Dispatch baselines and disassembly are documented
in the [container comparison](containers.md).

### Follow-up identified by the initial run

The original evaluation identified four concrete problems:

1. Use native response files for large link argument lists, preserving ordering,
   quoting and cache correctness (implemented and verified in the full follow-up).
2. Make reflection accounting scale across finite independent schemas while
   retaining bounded evaluation and exhaustion diagnostics (implemented and verified).
3. Reduce validated toolchain identity latency without weakening integrity checks
   (completed for the scan implementation; see the follow-up measurements above).
4. Diagnose and reduce iteration serialization overhead while preserving semantics,
   runtime checks, workload weights and the 5% goal.

Validation before measurement: 177 Windows compiler tests, 175 Linux compiler tests,
11 Python harness tests, and Rust formatting/Clippy passed. All four small workloads
also passed Linux/GCC smoke runs with undefined-behavior sanitization, including
all five container variants. Standards and specification reviews have no remaining
findings. The acceptance command correctly exits unsuccessfully for this result.

## Method fixed before measurement

The corpus combines four separately buildable programs, totaling approximately
100,000 generated Zeo lines in 1,000 files. Every generated module executes.
Program schemas, parser inputs, request handlers and bytecode instructions perform
the behavior documented in [parser](parser.md), [containers](containers.md),
[services](services.md) and [VM](vm.md). This is a synthetic dependency/scale model;
it does not establish representativeness of a mature handwritten application.
Generated lines, template lines, file/module counts and every source hash are
recorded separately in [the frozen manifest](corpus.json).

| Workload | Generated Zeo files | Generated Zeo lines |
| --- | ---: | ---: |
| Parser | 257 | 4,165 |
| Containers/serializer | 241 | 13,817 |
| Scoped services | 201 | 9,015 |
| VM | 301 | 69,165 |
| Total | 1,000 | 96,162 |

VM programs and their checks contribute most source lines. Runtime weights are
equal across workloads and independent of those line counts.

| Workload | Modules | Size parameter | Timed rounds | Weight |
| --- | ---: | ---: | ---: | ---: |
| Parser | 254 | 16 numeric fields | 10,000 | 25% |
| Containers/serializer | 80 | 16 schema fields | 1,000 | 25% |
| Scoped services | 100 | 1,024 steps per CPU job | 20 | 25% |
| VM | 150 | 48 recurrence blocks | 1,000 | 25% |

Static/generic and dynamic/manual comparisons additionally run one million rounds
per dispatch variant. They are reported separately and carry no extra workload
weight. The serializer is the container workload for the runtime goal.

The reference is the agreed Windows workstation: i7-11700K, eight cores, sixteen
logical processors and approximately 32 GiB RAM. The report captures actual host,
disk, power plan, native compiler, flags, compiler hash and operator load notes.
Runtime checks remain **on** in debug, iteration and shipping.

Each workload gets one cold build per profile. Cold means empty Zeo caches, not
empty OS caches; native helper compilation is reported separately. A successful
iteration baseline supplies an immutable cache snapshot. Each of three edit
samples restores those bytes to the same cache path and restores source contents
outside the timer, then starts a fresh compiler. Cache copying may warm filesystem
pages; this is a warm persistent-cache measurement. No compiler process survives
between builds. A diagnostic case establishes its assertion-bearing baseline
before the measured edit.

The edit timer begins after writing the edit and ends at executable process
creation; linking and publication are included. The precomputed oracle is checked
after launch. Backend artifact hashes, counters and explanations distinguish
rechecking from regeneration. Helper native inputs currently disable final-image
reuse, so unchanged cases may relink despite reusing all objects.

Three private-edit samples per workload must **each** launch in under two seconds.
Five runtime samples per profile report median/minimum/maximum, alternating profile
order each sample. Every workload's iteration/shipping median ratio must be at most
1.05. The aggregate is the equally weighted geometric mean, but it cannot conceal a
per-workload failure. These sample statistics are observations, not confidence
intervals or population guarantees. Clean-build budgets remain unspecified.

Every compiler process has a 120-second resource limit and every executable has a
60-second limit. These limits bound measurement resources; they do not replace the
two-second goal or invent a clean-build performance budget. Build failures and
timeouts are retained. If a baseline fails, dependent warm/runtime data are marked
unavailable; small fixtures are never substituted. A missing workload makes the
aggregate unavailable. Partial results checkpoint to disk after each case.

## Reproduce

Start in an ordinary shell. The mise tasks build Zeo outside the measurement and
configure the installed native toolchain. For a new compiler revision with the
same frozen benchmark inputs, preserve the original manifest and change only the
compiler hash in a new copy (the paths below are for Windows):

```sh
mise run build:release
python -c "import sys; from pathlib import Path; sys.path.insert(0, 'benchmarks'); import corpus; corpus.materialize(Path('build/acceptance-repeat-corpus'))"
python -c "import json, hashlib; from pathlib import Path; m=json.loads(Path('benchmarks/corpus.json').read_text()); m['compiler_sha256']=hashlib.sha256(Path('target/release/zeo.exe').read_bytes()).hexdigest(); Path('build/acceptance-repeat-manifest.json').write_text(json.dumps(m, indent=2))"
mise run bench:acceptance -- --root build/acceptance-repeat-corpus --manifest build/acceptance-repeat-manifest.json --output build/acceptance-repeat --notes "Describe load/power"
```

Verification rejects changed compiler, scripts, native helpers, templates, source
or metadata. For a deliberate new revision, generate a **new** manifest and output
directory with `corpus.py` without `--verify`; preserve the earlier manifest with
its results. An acceptance-run exit status of one means failed or unavailable
acceptance, not a successful performance claim.

## Available invalidation evidence

The initial frozen run reports unavailable measurements when a baseline fails;
the full follow-up above supplies the dependent edit and runtime samples.
The earlier small fixtures remain separate infrastructure evidence:

| Category | Recorded evidence |
| --- | --- |
| Restart, unchanged, private body, public signature | [Build harness results](results/build-windows.json) |
| Parser implementation | [Parser build cases](results/parser-build-windows.json) |
| Generic body and reflected schema input | [Container build cases](results/containers-build-windows.json) |
| Async frame layout and changed transfer permission | [Service build cases](results/services-build-windows.json) |
| Rejected transfer after a successful assertion-bearing baseline | [Service diagnostics](results/services-build-windows.json) |
| Guest-state layout and allocating caller | [VM build cases](results/vm-build-windows.json) |

These reports retain rechecks, specialization/schema counts, native compilation,
reuse explanations, artifact changes and launch timings. Compiler regression tests
cover stale artifacts and toolchain/options separation. Diagnostic records measure total time
to rejection, not first-diagnostic latency. Nested generic/comptime diagnostic
latency and multiple-error latency remain additional measurement work.
