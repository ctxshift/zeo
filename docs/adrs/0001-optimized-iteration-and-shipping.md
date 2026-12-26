---
status: accepted
---

# Separate optimized iteration and shipping objectives

## Context

Routine edits and release builds have different latency and runtime goals.
Whole-program optimization adds dependencies that can make small edits costly.

## Decision

Use separate iteration and shipping profiles. Preserve optimization boundaries
that permit reuse during iteration and allow shipping builds to optimize across
them. Apply the provisional private-edit and runtime targets in
[Core Value 3](../core-values.md#3-fast-sound-incremental-compilation).

## Consequences

Keep safety settings comparable when measuring runtime. Report actual build
and runtime evidence using the [benchmark methodology](../../benchmarks/docs/methodology.md).
