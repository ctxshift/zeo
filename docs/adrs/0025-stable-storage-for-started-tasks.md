---
status: accepted
---

# Keep started async tasks at stable addresses

## Context

A suspended task can hold references into its own frame. A caller must be
able to supply storage for a heap-free task.

## Decision

Allow movement before execution starts and require a stable frame address
from start through completion. Any permitted thread transfer preserves
that address.

## Consequences

The caller must retain stable storage during suspension and cancellation.
See [started task storage](../language/async.md).
