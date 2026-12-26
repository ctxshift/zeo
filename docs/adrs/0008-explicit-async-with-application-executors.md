---
status: accepted
---

# Expose suspension and let applications choose executors

## Context

Hosted and freestanding applications may need different schedulers or none.
Suspension affects control flow and lifetime, even in a single-threaded system.

## Decision

Make suspension explicit through async and await. Let applications choose their
executors. Keep parallel CPU work separate and awaitable. Support caller-owned
or explicitly allocated task storage without implicit heap allocation.

## Consequences

Callers account for frame storage and [cooperative completion](0016-cooperative-cancellation-and-completion.md).
See the [task API](../language/async.md) and [CPU executor](../reference/cpu-executor.md).
