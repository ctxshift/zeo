---
status: accepted
---

# Terminate or halt on panic without promising cleanup

## Context

Fatal failure needs usable semantics in environments without an unwinder.

## Decision

Panic calls a non-returning handler and terminates or halts. Establish no
scope cleanup guarantee for that path. Use
[typed error values](0011-errors-as-values.md) for recoverable failure.

## Consequences

Platforms can choose an appropriate terminating handler. Programs requiring
ordered cleanup must take a recoverable path before the fatal boundary.
