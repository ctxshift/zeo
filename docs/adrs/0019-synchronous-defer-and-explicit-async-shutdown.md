---
status: accepted
---

# Keep deferred cleanup synchronous initially

## Context

Implicitly suspending during scope exit would complicate resource and control
flow reasoning.

## Decision

Keep `defer` and `errdefer` synchronous. Await asynchronous shutdown in
normal control flow before final release. Use the
[cooperative cancellation policy](0016-cooperative-cancellation-and-completion.md)
when shutdown needs shielding.

## Consequences

An application handles shutdown errors and deadlines explicitly. Cleanup paths
remain visible in the ordinary control flow.
