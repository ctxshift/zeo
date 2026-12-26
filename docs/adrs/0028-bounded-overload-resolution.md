---
status: accepted
---

# Keep overload resolution explicit and bounded

## Context

Search across large overload sets and implicit conversions makes lookup,
diagnostics and incremental checking difficult to bound.

## Decision

Use a single free-function signature per name in scope. Permit same-named
methods on distinct types and use explicit interface constraints and
qualification to disambiguate.

## Consequences

Users choose distinct names or qualify access when interface methods collide.
Resolution can stay local to the named contracts.
