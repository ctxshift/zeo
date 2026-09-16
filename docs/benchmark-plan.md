# Compiler and runtime benchmark plan

## Status

Accepted initial reference and evaluation scope from Q61. The Rust bootstrap compiler and [restart-based measurement tools](../benchmarks/README.md) now have a frozen 96,162-line, 1,000-file generated corpus. The [acceptance evaluation](../benchmarks/acceptance.md) exposes Windows linker command-length and reflection-budget limits that prevent complete aggregate measurements. The two-second and 5% targets remain unchanged and unproven. Clean-build budgets remain open.

## Reference environment

- Intel Core i7-11700K, 8 physical cores and 16 logical processors.
- Approximately 32 GiB RAM (31.8 GiB reported).
- Windows 11 Pro, reported version 10.0.26200.
- Record disk, compiler/linker versions, power settings, tool flags, and background-load conditions when measuring.

These hardware facts came from read-only Windows queries. clang, gcc, and tcc were not found on PATH during inspection; this does not establish their availability elsewhere. No toolchain installation was performed.

## Corpus

Fix a corpus around 100,000 source lines across 1,000 files spanning parsing, generic containers and serialization, asynchronous services, and VM-style interpretation. Include actual meaningful behavior and dependencies; line count alone is not a complexity metric. Record source/generated lines separately alongside module counts, specialization counts, comptime workloads, and output sizes.

## Accepted targets

- Ordinary private implementation edit: under two seconds to executable launch, including a freshly started compiler using warm persistent caches and required linking.
- Optimized iteration executable: provisional runtime-performance cost at most 5% against maximum shipping optimization on the selected runtime fixtures, using the same language semantics and safety guarantees.

These are provisional acceptance targets, not proven feasibility. Define aggregation and statistical treatment when freezing the fixtures; report per-workload results so one average cannot conceal a large regression.

## Separately reported cases

| Case | Required evidence |
| --- | --- |
| No source changes | Artifact reuse and total elapsed time |
| Private ordinary body edit | Changed artifacts, frontend rechecks, backend work, linking and launch |
| Compiler process restart | Persistent reuse without relying on a live compiler |
| Public signature or layout edit | Correct invalidation fan-out and diagnostics |
| Generic body or constraint edit | Specialization rechecks, regenerated units, and reuse of unaffected specializations |
| Comptime input change | Observed dependencies and regeneration of affected results |
| Async frame-layout change | Invalidation of allocating callers |
| Async lifetime/thread-permission change | Relevant safety rechecking even if machine-code layout is unchanged |
| Clean debug build | Frontend, comptime, C backend, and link timings |
| Diagnostic production | Successful-build cost of retaining diagnostic provenance; failing-build time to first useful diagnostic and total diagnostic time, including nested generic/comptime and multiple-error fixtures |
| Clean optimized build | Same phase timings and executable runtime results |
| Shipping build | Optimization/link time and reference runtime results |
| Toolchain/target/options change | Correct cache separation |
| Static interface dispatch | Compare equivalent concrete and generic code with the same safety checks and optimization boundaries; inspect calls, allocations, code size, and runtime |
| Dynamic interface dispatch | Compare a borrowed dynamic view with equivalent manual data-pointer/function-table code, including runtime-selected implementations that cannot be devirtualized |

Add deliberate stale-cache tests: changing a semantic dependency must never silently reuse an invalid safety verdict or executable artifact. Changing an unrelated implementation should demonstrate reuse, not merely produce the right output after a full rebuild.

The dispatch comparisons implement Q70's accepted cost baseline. Measure allocation separately from dispatch, and distinguish direct-call optimization opportunities from truly runtime-selected calls. [Small-fixture dispatch measurements](../benchmarks/containers.md) include concrete/generic and dynamic/manual baselines with consumer disassembly; the frozen full-scale comparison remains unavailable until its build failures are resolved.
