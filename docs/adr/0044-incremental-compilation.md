---
status: accepted
---

# Bound incremental work by observed dependencies

## Context

[Core Value 3](../core-values.md#3-fast-sound-incremental-compilation) applies
to both the self-hosted compiler and user programs. An object cache can hit
on every unit while the driver still spends most of a build validating files
or launching tools. A fast check can also conceal an expensive link. Each
stage needs a reuse boundary and a way to observe the work it performs.

## Decision

Track the inputs each computation observes and the result its consumers use.
Keep reusable results across CLI invocations where validation costs less than
recomputation. When an input changes, recompute the affected result. Stop
propagating invalidation along an edge when the observed result is provably
unchanged. A stable public signature alone cannot prove that all uses are safe.

| Change | Work that must be reconsidered | Work eligible for reuse |
| --- | --- | --- |
| Ordinary private body | Its diagnostics, implementation and affected executable | Callers that observe only an unchanged interface |
| Exported type, layout or task frame | Consumers of the changed facts | Independent definitions and units |
| Generic, inlined or comptime body | Instances, callers or evaluations that consume the body | Unrelated instances and ordinary interface users |
| Native header, search order or toolchain | Affected preprocessing, objects and links, including newly selected paths | Independent Zeo analysis |
| Link-only option or missing output | Link selection or validated output restoration | Compatible objects |

Preserve [private function boundaries](0005-private-function-compilation-boundaries.md)
regardless of [physical unit layout](0013-multi-file-modules-with-separate-compilation.md).
Share compatible semantic results across checking and building. A check must
be able to produce diagnostics without generating or linking a native executable.
Keep work specific to shipping optimization out of ordinary edit checks.

## Correctness and cost

Include relevant compiler and format identities, target, ABI, safety and
floating-point modes, and observed external inputs in reuse decisions.
Validate the inputs that actually produced an artifact. If evidence is
missing, corrupt or ambiguous, recompute conservatively. Reject inconsistent
snapshots before publishing cache entries or replacing usable outputs.
Keep debug data paired with its executable. See
[build dependencies](0029-declarative-builds-with-explainable-invalidation.md)
and [incremental linking](0040-fast-incremental-linking-and-thinlto.md).

Fine-grained reuse costs memory, disk and validation time. Bound retained
state and measure eviction and validation costs. Prefer a coarser boundary
when it wins on representative workloads and preserves correctness. Explain
the extra invalidation and its measured cost in the owning decision.

## Verification

Use a small reproducer for the affected boundary. Compare an unchanged run,
a private edit and a change to an observed dependency against clean results
for the same inputs. Check diagnostics, exit status and observable behavior.
For publication changes, also interrupt a build and verify recovery. Record
which computations, external processes and link steps ran or were reused.

For qualification, cover the compiler and small and multi-module applications
on Windows, Linux including WSL2, and macOS. Separate cold, unchanged, edited
and reverted runs. Keep host, tools, flags and cache state comparable. Report
absolute times and variability for fresh-process checks and linked builds
separately. Measure the resulting compiler on user programs and compare
iteration runtime with shipping under the same safety settings. Apply the
targets in Core Value 3 using the [benchmark methodology](../../benchmarks/README.md).
Treat missing measurements as unknown. Keep machine results in benchmark
reports and rationale in the decision that owns the boundary.
