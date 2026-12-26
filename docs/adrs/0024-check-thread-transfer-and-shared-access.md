---
status: accepted
---

# Derive and enforce thread-safety permissions

## Context

Ownership transfer and concurrent shared access impose different
requirements. Containers and captured state inherit requirements from their
members.

## Decision

Derive transfer and concurrent shared-access permissions from ownership and
member permissions. Enforce them at thread-transfer and shared-access
boundaries. Treat low-level synchronization as an unsafe contract.

## Consequences

See [thread permissions](../language/thread-permissions.md) for the distinct
`Send` and `Sync` rules and implemented operations.
