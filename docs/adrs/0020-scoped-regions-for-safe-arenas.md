---
status: accepted
---

# Start safe arenas with scoped allocation regions

## Context

Arena allocation can simplify memory management but bulk reclamation can
invalidate borrows or abandon owned resources.

## Decision

Use scoped regions for disjoint allocations. Permit reset after borrows end.
Use handles for independently removable values and explicit owner handles for
resources that still require cleanup.

## Consequences

Reclaiming region storage does not perform resource shutdown. Collections of
owner handles keep the normal release obligations. See
[typed regions](../language/memory-and-regions.md).
