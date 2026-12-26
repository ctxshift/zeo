---
status: accepted
---

# Keep static initialization separate from resource lifecycles

## Context

Hidden global construction and destruction create initialization-order and
ownership obligations outside ordinary application control flow.

## Decision

Use comptime static initializers and checked synchronization for safe shared
mutation. Mark direct mutable-static access unsafe. Initialize, pass and shut
down resource-owning application state explicitly at its application boundary.

## Consequences

Programs can embed static data and manage state with visible lifetime
boundaries. See [static storage](../language/static-storage.md).
