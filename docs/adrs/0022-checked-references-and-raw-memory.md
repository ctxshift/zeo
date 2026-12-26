---
status: accepted
---

# Distinguish checked references from raw storage

## Context

Typed access needs initialization, lifetime and bounds facts that raw memory
addresses cannot encode.

## Decision

Use distinct checked references, bounded slices and raw pointers. Represent
absence with optional references. Unsafe authorization is required for raw
dereference, asserting unchecked initialization and representation
reinterpretation.

## Consequences

Safe wrappers must establish the missing preconditions. Unsafe authorizes
specific operations and leaves unrelated checks active.
