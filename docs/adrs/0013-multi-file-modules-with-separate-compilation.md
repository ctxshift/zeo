---
status: accepted
---

# Separate module visibility from physical compilation units

## Context

Programmers need multi-file modules for source organization. Tying compilation
units to visibility would couple reuse to file placement.

## Decision

Use directories for module boundaries and permit files in one module to refer
to one another. Support module, public and file-private visibility. Keep the
physical C/object and specialization boundaries independent of visibility.
Require an acyclic module and package import graph.

## Consequences

Moving definitions may affect lookup or logical identity. Track observed
dependencies within multi-file modules to preserve correct reuse.
