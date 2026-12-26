---
status: accepted
---

# Preserve allocator identity in owning containers

## Context

Releasing memory through a different allocator can corrupt either allocator.
Universal allocation headers would impose overhead on every owner.

## Decision

Keep the capability needed for release with each owner unless it is available
statically. Require allocator state to outlive its owners. Return allocation
failure as a typed error unless the caller selects an explicit panic policy.

## Consequences

Owner metadata can grow with the allocator capability. Statically bound
allocators can avoid runtime metadata while preserving the same contract.
