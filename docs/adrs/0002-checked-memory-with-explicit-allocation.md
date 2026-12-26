---
status: accepted
---

# Combine checked memory access with explicit allocation

## Context

Low-level code needs control of where storage comes from. Ordinary callers need
memory-access guarantees across separately checked functions.

## Decision

Check ownership and borrowing and expose allocation decisions explicitly.
Use signatures and local checking at function boundaries. Require unsafe
authorization for operations whose memory preconditions the checker cannot
establish.

## Consequences

Storage abstractions carry lifetime and release obligations. Unsafe
implementations can expose safe interfaces when their contracts justify the
guarantees. See [memory and regions](../language/memory-and-regions.md).
