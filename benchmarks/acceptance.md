# Frozen corpus evaluation

## Result: acceptance not established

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

### Required follow-up

The original evaluation identified four concrete problems:

1. Use native response files for large link argument lists, preserving ordering,
   quoting and cache correctness, then rerun the unchanged frozen corpus.
2. Make reflection accounting scale across finite independent schemas while
   retaining bounded evaluation and exhaustion diagnostics.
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

Build the compiler with `cargo build --release --locked` and use an x64 Visual
Studio developer shell. For the recorded compiler and benchmark sources:

```sh
python -c "import sys; from pathlib import Path; sys.path.insert(0, 'benchmarks'); import corpus; corpus.materialize(Path('build/acceptance-corpus'))"
python benchmarks/corpus.py --verify --root build/acceptance-corpus --compiler target/release/zeo.exe --manifest benchmarks/corpus.json
python benchmarks/acceptance.py --root build/acceptance-corpus --compiler target/release/zeo.exe --manifest benchmarks/corpus.json --output build/acceptance-run --notes "Describe load/power"
```

Verification rejects changed compiler, scripts, native helpers, templates, source
or metadata. For a deliberate new revision, generate a **new** manifest and output
directory with `corpus.py` without `--verify`; preserve the earlier manifest with
its results. An acceptance-run exit status of one means failed or unavailable
acceptance, not a successful performance claim.

## Available invalidation evidence

The frozen run reports unavailable dependent measurements when a baseline fails.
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
cover stale artifacts and toolchain/options separation; this acceptance run does
not add full-scale timings for those cases. Diagnostic records measure total time
to rejection, not first-diagnostic latency. Nested generic/comptime diagnostic
latency and multiple-error latency remain additional measurement work.
