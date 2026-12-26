---
status: accepted
---

# Return recoverable errors as typed values

## Context

Expected failure needs visible control flow that also works in a
[freestanding core](0009-freestanding-core.md).

## Decision

Return typed error values with explicit handling and concise propagation.
Use synchronous `defer` and `errdefer` for cleanup. Ordinary ownership
obligations apply to structured error payloads. Cleanup handles any fallible
operation locally and declares whether failure consumes or returns ownership.

## Consequences

A cleanup failure and the original operation's failure need an explicit
combination or priority policy. Fatal failures follow
[the panic boundary](0015-panic-without-unwinding.md), and acknowledged
[cancellation](0016-cooperative-cancellation-and-completion.md) is a typed error.
