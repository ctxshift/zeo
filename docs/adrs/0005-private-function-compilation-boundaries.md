---
status: accepted
---

# Keep ordinary private function bodies out of caller dependencies

## Context

An ordinary private body edit should preserve separately compiled callers that
see the same interface. Some callers observe more than the handwritten type.

## Decision

Use an ordinary function signature as an independent checking boundary. Record
explicit inlining, generic specialization, comptime evaluation and caller-owned
async frame requirements as distinct dependencies when observed.

## Consequences

A frame whose size, alignment and other observed layout facts stay stable
permits allocating callers to be reused. Changing those facts requires
reconsidering those callers. A separately allocated opaque task can expose a
stable alternative boundary. Verify with [incremental controls](../development/incremental-compilation.md).
