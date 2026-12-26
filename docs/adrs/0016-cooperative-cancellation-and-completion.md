---
status: accepted
---

# Request cancellation and wait for task completion

## Context

A task can retain borrowed memory while suspended, including during foreign
work. Reclaiming its storage before completion can invalidate live accesses.

## Decision

Request cancellation cooperatively and wait for task completion before
releasing its storage. Document cancellation-aware typed outcomes and allow
long-running work to check explicitly. Await scoped tasks through completion
on success and error. A shielded shutdown retains pending requests.

## Consequences

Foreign operations must finish or provide a cancellation contract. A task may
delay completion indefinitely. Keep asynchronous shutdown explicit before
synchronous release. See [async execution](../language/async.md).
