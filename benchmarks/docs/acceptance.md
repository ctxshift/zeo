# Frozen compiler performance corpus

## Workloads and budgets

The corpus models dependency scale with four synthetic programs. Every
generated module executes. See the [parser](parser.md), [containers](containers.md),
[services](services.md) and [VM](vm.md) for their workload definitions.
The [archived frozen manifest](../evidence/manifests/corpus.json) records the source hashes,
template lines and generated scale below. A new manifest records the scale
of its own source format and generator.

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

Use [comparable host conditions](methodology.md#prepare-a-comparable-run).
The original reference workstation has an i7-11700K, eight cores, sixteen
logical processors and approximately 32 GiB RAM. Runtime checks remain on
in debug, iteration and shipping. The fixed seed is 7.

Each workload gets one cold build per profile, with an empty Zeo cache and
normal OS caches. Native helper compilation is reported separately. A successful
iteration baseline supplies an immutable cache snapshot. Each of three edit
samples restores those bytes to the same cache path and restores source contents
outside the timer, then starts a fresh compiler. Cache copying may warm filesystem
pages. The measurement uses a warm persistent cache and an independent compiler
process per build. A diagnostic case establishes its assertion-bearing baseline
before the measured edit.

The warm edit timer begins after writing the edit and ends at executable process
creation, including linking and publication. Build wall time and edit-to-launch
are recorded independently. After launch, the program must exit 42 with the
independent JavaScript checksum. Expected rejection cases verify the diagnostic
and record time to process exit. Backend hashes, counters and explanations
distinguish rechecking from regeneration. A build can reuse all objects and
still link. Inspect its link counter and reuse explanation.

Three private-edit samples per workload must **each** launch in under two seconds.
Five runtime samples per profile report median/minimum/maximum, alternating profile
order each sample. Every workload's iteration/shipping median ratio must be at most
1.05. The equally weighted geometric mean is descriptive and every workload
must pass on its own. Clean-build budgets remain unspecified. Runtime excludes
process launch and the pre-run oracles. See the [shared runtime harness](compilation.md#generated-workload-runtimes).

Every compiler process has a 120-second resource limit and every executable has a
60-second limit. Build failures, timeouts and partial results are checkpointed.
A failed iteration baseline leaves warm samples unavailable. A failed runtime
profile build leaves that profile unavailable and prevents a passing ratio.
Use all four workloads for the aggregate. Small fixtures give separate
infrastructure evidence.

## Reproduce

Start in an ordinary shell with Node 25. The mise tasks build Zeo outside the
measurement and configure the installed native toolchain. Freeze a fresh corpus
and manifest with the current harness and compiler (the paths below are for
Windows):

```sh
mise run build:release
mise exec -- node benchmarks/src/build/corpus.ts --root build/acceptance-repeat-corpus --compiler target/release/zeo.exe --manifest build/acceptance-repeat-manifest.json
mise run bench:acceptance -- --root build/acceptance-repeat-corpus --manifest build/acceptance-repeat-manifest.json --output build/acceptance-repeat --notes "Describe load/power"
```

Verification rejects changes to the compiler, scripts, native helpers, templates,
source, or metadata. Use `corpus.ts --verify` to verify the inputs separately, and
keep earlier manifests with their results. An acceptance-run exit status of one
means a criterion failed or a measurement was unavailable.

New manifests record the versioned [benchmark input inventory](methodology.md#input-identity).
Unversioned manifests retain the older benchmark-root path and file selection
rules. Verify one with the compiler and harness that it records.

The checked-in `corpus.json` records the archived source syntax and Windows line
endings. Pass `--source-format archived` to `corpus.ts` or `generate.ts` to
materialize those source bytes. The historical manifest identifies the compiler
and Python harness used for its measurements.

For a focused baseline diagnosis, select a materialized workload from the
corpus as `--fixture` in the [edit-to-launch runner](compilation.md#edit-to-executable-launch).
For example, use `--profiles iteration --samples 1 --cases private` to
diagnose one private edit. Use the full restored-cache protocol above for
acceptance evidence.
See the [historical measurements](../evidence/observations/acceptance.md).
