---
status: accepted
---

# Require explicit resource cleanup

## Context

Checked ownership imposes resource obligations at normal exits. A caller also
needs to see when and how cleanup happens.

## Decision

Require explicit release, transfer or explicit leak for designated owners.
Aggregates inherit the obligation of their fields. Synchronous `defer` can
release an owner at scope exit; that pending release prevents moving the owner
away. Use `errdefer` to release on failure and transfer on success.

## Consequences

Missing obligations fail checking. An explicit leak preserves the validity
requirements of storage still in use. Task completion and ordinary resource
release are distinct obligations.
