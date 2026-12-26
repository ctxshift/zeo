---
status: accepted
---

# Expose initial shared-library boundaries through C

## Context

Linked images have independent lifecycles, link environments and consumers.
A portable native Zeo ABI would add shared runtime and version obligations.

## Decision

Expose external shared-library entry points through the C ABI. Compile native
generic code per linked image and reuse verified artifacts where applicable.

## Consequences

Each image can have its own specialization and generic global state. See
[C interoperability](../reference/c-interop.md) for supported boundaries.
