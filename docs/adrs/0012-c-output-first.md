---
status: accepted
---

# Establish the first implementation through separate C output

## Context

Existing hosted and embedded toolchains provide C compilation and platform ABI
support. Reusing them limits the compiler's initial backend surface.

## Decision

Keep semantic checking independent of separately emitted and compiled C.
Use a conservative C subset, preserve Zeo semantics in generated operations,
and check actual driver capabilities. Identify each reusable object by its
generated input, target, toolchain and options.

## Consequences

External C compilation and linking count toward latency. Evaluate direct
backends on their own target coverage, diagnostics, and measured costs. See
[toolchain internals](../architecture/toolchain-internals.md).
