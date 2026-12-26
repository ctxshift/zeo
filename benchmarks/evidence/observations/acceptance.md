# Frozen corpus evaluation

See the [current corpus method and reproduction steps](../../docs/acceptance.md).

## Windows and Linux results (2026-11-24)

Re-running the 1,000-file frozen corpus (`zeo-396`, compiler rev `2237dc3`) on
Windows (`cl`) and WSL2 Linux ext4 (`cc`) passes all correctness oracles across
all four workloads. On Linux, private-edit builds are now below the `2.0s`
launch target across the entire corpus (`0.6588s` to `1.4481s`), whereas Windows
remains `2.5747s` to `5.4934s` due to NTFS `object_integrity` (`0.6752s` to
`2.4949s`) and `load` (`0.6647s` to `1.4848s`) cost.

| Workload | Windows cold debug / it. / sh. | Windows unchanged | Windows private (max) | Windows rt it. / sh. (ratio) | Linux cold debug / it. / sh. | Linux unchanged | Linux private (max) | Linux rt it. / sh. (ratio) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `parser` | `12.3721s` / `71.8117s` / `70.5531s` | `1.7353s` | `2.5747s` (`2.6200s`) | `0.486677s` / `0.475030s` (`1.0245`) | `9.9653s` / `10.3540s` / `11.1731s` | `0.3709s` | `0.6588s` (`0.6616s`) | `0.251724s` / `0.197677s` (`1.2734`) |
| `containers` | `26.5577s` / `112.4136s` / `115.4784s` | `4.0354s` | `5.4934s` (`5.5319s`) | `0.019216s` / `0.020236s` (`0.9496`) | `26.3907s` / `19.0185s` / `17.4495s` | `0.7499s` | `1.4481s` (`1.5141s`) | `0.050217s` / `0.033902s` (`1.4812`) |
| `services` | `29.7726s` / `38.4933s` / `41.3949s` | `2.2460s` | `3.8076s` (`3.8216s`) | `0.242136s` / `0.243748s` (`0.9934`) | `10.2731s` / `11.6141s` / `14.4020s` | `0.4488s` | `1.1732s` (`1.1890s`) | `0.248562s` / `0.248584s` (`0.9999`) |
| `vm` | `16.9257s` / `37.8662s` / `37.9335s` | `2.6790s` | `3.8843s` (`3.8949s`) | `0.099623s` / `0.101414s` (`0.9823`) | `10.6622s` / `15.4132s` / `35.5554s` | `0.5063s` | `1.0746s` (`1.1024s`) | `0.121654s` / `0.109894s` (`1.1070`) |

- **Environment & identity metadata:**
  - Windows (`zeo-396-acceptance-windows` in [history.jsonl](../history.jsonl)): compiler rev `2237dc3`, `compiler_sha256` `849109eb3f340592012d9fb8a305893e02070c35acb605a29e6dc5f3bdd9d55a`, `cc: cl`, `started_utc: 2026-11-24T06:35:54Z`, weighted aggregate runtime ratio `0.9871`.
  - Linux WSL2 ext4 (`zeo-396-acceptance-linux` in [history.jsonl](../history.jsonl)): compiler rev `2237dc3`, `compiler_sha256` `042a10c85cda674868ab915c0c4a368ac080b5ef0127d565479c9a616e44fb1c`, `cc: cc`, `started_utc: 2026-11-24T07:13:06Z`, weighted aggregate runtime ratio `1.2021` (all four `private_edit_pass: true`).
- **Private-edit compiler counters & dominant phases (median sample):**
  - Windows `parser` (`parsed_ast_hits=256`, `parsed_source_files=2`, `semantic_units_reused=260`, `semantic_units_rechecked=2`, `c_units_reused=256`, `c_units_emitted=1`): `object_integrity` `0.7536s`, `load` `0.6653s`, `native_link` `0.311s`, `toolchain_identity` `0.2386s`, `native_compile` `0.1455s`, `fingerprint_hash` `0.1428s`, `native_dependency_discovery` `0.0818s`, `check` `0.0806s`, `cache_publish` `0.0592s`, `emit_c` `0.0233s`.
  - Windows `containers` (`parsed_ast_hits=240`, `parsed_source_files=1`, `semantic_units_reused=2490`, `semantic_units_rechecked=1`, `c_units_reused=480`, `c_units_emitted=1`): `object_integrity` `2.4949s`, `load` `0.7897s`, `check` `0.6467s`, `native_link` `0.4053s`, `toolchain_identity` `0.3299s`, `fingerprint_hash` `0.1652s`, `cache_publish` `0.1441s`, `expanded_check` `0.1032s`, `native_compile` `0.0987s`, `semantic_plan` `0.079s`, `generics` `0.0689s`, `emit_c` `0.0631s`, `reflection` `0.0463s`.
  - Windows `services` (`parsed_ast_hits=200`, `parsed_source_files=2`, `semantic_units_reused=904`, `semantic_units_rechecked=2`, `c_units_reused=200`, `c_units_emitted=1`): `toolchain_identity` `0.8497s`, `object_integrity` `0.6752s`, `load` `0.6647s`, `check` `0.4619s`, `native_link` `0.3136s`, `native_compile` `0.2152s`, `fingerprint_hash` `0.1526s`, `expanded_check` `0.1374s`, `native_dependency_discovery` `0.1251s`, `semantic_plan` `0.1128s`, `emit_c` `0.0871s`.
  - Windows `vm` (`parsed_ast_hits=300`, `parsed_source_files=1`, `semantic_units_reused=604`, `semantic_units_rechecked=1`, `c_units_reused=300`, `c_units_emitted=1`): `load` `1.4848s`, `object_integrity` `0.8289s`, `native_link` `0.3306s`, `check` `0.3217s`, `toolchain_identity` `0.2403s`, `native_compile` `0.2075s`, `fingerprint_hash` `0.1507s`, `emit_c` `0.0589s`.
  - Linux `parser`: `toolchain_identity` `0.261s`, `native_link` `0.09s`, `native_compile` `0.053s`, `fingerprint_hash` `0.0454s`, `final_image_publish` `0.044s`, `check` `0.0359s`, `load` `0.021s`, `object_integrity` `0.0145s`.
  - Linux `containers`: `check` `0.4434s`, `toolchain_identity` `0.4224s`, `native_link` `0.1766s`, `expanded_check` `0.1068s`, `semantic_plan` `0.0868s`, `load` `0.0819s`, `fingerprint_hash` `0.0548s`, `generics` `0.0488s`, `reflection` `0.0407s`, `emit_c` `0.0309s`, `object_integrity` `0.0298s`, `native_compile` `0.0295s`.
  - Linux `services`: `check` `0.3699s`, `toolchain_identity` `0.2277s`, `expanded_check` `0.1556s`, `native_compile` `0.1381s`, `semantic_plan` `0.1336s`, `native_link` `0.1052s`, `emit_c` `0.0897s`, `fingerprint_hash` `0.0474s`, `load` `0.0365s`, `object_integrity` `0.0172s`.
  - Linux `vm`: `toolchain_identity` `0.2867s`, `check` `0.2452s`, `native_link` `0.1211s`, `load` `0.0912s`, `native_compile` `0.0815s`, `fingerprint_hash` `0.0546s`, `emit_c` `0.0372s`, `object_integrity` `0.018s`.
- **Container dispatch & runtime notes:** The table reports `containers` serializer (`var4`) runtime; separate dispatch variants `0..3` measured ratios `1.5529`, `1.5504`, `1.1404`, `2.8719` on Windows and `2.8262`, `2.6162`, `1.6478`, `3.3626` on Linux. On Windows (`cl`), weighted runtime parity passes (`0.9871`), whereas on Linux (`cc`), `-O2` iteration builds run slower than `-O3` shipping builds on `parser`, `containers`, and `vm` (`1.2021` weighted aggregate).

## First complete Windows result (2026-09-16)

The [benchmark history](../history.md) entry for report `9186c0747f3c`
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
[backend research](../../../docs/research/c-backends-and-clang-interop.md) records the
existing compiler mechanisms behind these choices. Tests finished before this
measurement; the editor was open, with no competing compilation, test or benchmark
process, on the same Windows/MSVC workstation and Balanced power plan.

The next bottleneck is large warm-cache traversal: the container's unchanged build
reuses all 2,491 native objects yet takes roughly 20 seconds. Much of that time is
outside the currently named phases; filesystem/metadata work needs a focused
measurement before selecting a change. Serialization and VM runtime gaps also
remain unresolved. None of these results justifies relaxing the targets.

The append-only [history and trend tables](../history.md) retain the original failed
run, completed observations from interrupted diagnostic runs, and this full run.
Earlier partial timings are labeled explicitly; failures are never counted as
successful-build improvements.

## Initial result: acceptance not established

The [Windows report](../named-reports/acceptance-windows.json) records the complete attempted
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
| Parser | 0.349907 s | 0.359405 s | [Report](../named-reports/parser-runtime-windows.json) |
| Container serializer | 0.475734 s | 0.304032 s | [Report](../named-reports/containers-serializer-windows.json) |
| Scoped services | 0.264265 s | 0.299000 s | [Report](../named-reports/services-runtime-windows.json) |
| VM | 0.118683 s | 0.117376 s | [Report](../named-reports/vm-runtime-windows.json) |

The small serializer exceeds the 5% goal by a substantial margin: iteration is
about 56% slower. At that revision, small private edits also took over five seconds,
with native toolchain identity validation consuming most of that time. The
[toolchain validation follow-up](toolchain-validation.md) reduces that overhead
while retaining full content checks. No aggregate is formed
from these preliminary fixtures. Dispatch baselines and disassembly are documented
in the [container comparison](containers.md).

## Available invalidation evidence

The initial frozen run reports unavailable measurements when a baseline fails;
the full follow-up above supplies the dependent edit and runtime samples.
The earlier small fixtures remain separate infrastructure evidence:

| Category | Recorded evidence |
| --- | --- |
| Restart, unchanged, private body, public signature | [Build harness results](../named-reports/build-windows.json) |
| Parser implementation | [Parser build cases](../named-reports/parser-build-windows.json) |
| Generic body and reflected schema input | [Container build cases](../named-reports/containers-build-windows.json) |
| Async frame layout and changed transfer permission | [Service build cases](../named-reports/services-build-windows.json) |
| Rejected transfer after a successful assertion-bearing baseline | [Service diagnostics](../named-reports/services-build-windows.json) |
| Guest-state layout and allocating caller | [VM build cases](../named-reports/vm-build-windows.json) |

These reports retain rechecks, specialization/schema counts, native compilation,
reuse explanations, artifact changes and launch timings. Compiler regression tests
cover stale artifacts and toolchain/options separation. Diagnostic records measure total time
to rejection, not first-diagnostic latency. Nested generic/comptime diagnostic
latency and multiple-error latency remain additional measurement work.
