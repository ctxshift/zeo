---
status: accepted
---

# Check shared reading and exclusive mutation

## Context

Aliased writes can invalidate references and race with reads. The checker must
also know when an allocation can be reclaimed.

## Decision

Permit shared read-only borrowing or exclusive mutable borrowing. Reject
release or reset that invalidates a live borrow. Expose interior mutation via
explicit checked synchronization abstractions with reviewed unsafe internals.

## Consequences

Alias restrictions require APIs to express who can mutate storage. See
[interior mutability](../language/interior-mutability.md) and
[scoped regions](0020-scoped-regions-for-safe-arenas.md).
