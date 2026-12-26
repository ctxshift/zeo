---
status: accepted
---

# Keep the core independent of an OS and heap

## Context

The same language must support hosted programs and constrained systems where
an OS, heap or scheduler is unavailable.

## Decision

Keep the language core independent of these services and expose each service
as an explicit library or host capability. Use [separate C output](0012-c-output-first.md)
to reach external native toolchains.

## Consequences

Platform support must be qualified per target. Freestanding code supplies its
own startup and any required services.
