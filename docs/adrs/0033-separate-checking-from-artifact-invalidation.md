---
status: accepted
---

# Propagate changed query results instead of every recheck

## Context

A necessary safety recheck can yield the same result and need no further
code generation or linking.

## Decision

Separate checked contracts and bodies, comptime results, specialization,
generated C, objects and links. Propagate changes to observed outputs.
Bind persisted checked representations to compiler identity. Key native
artifacts by verified content, native settings and versioned backend formats.

## Consequences

A codegen-neutral revision can still reuse matching native artifacts where
they have verified keys. Record the implemented reuse boundary and its cost
through [incremental verification](../development/incremental-compilation.md).
