---
status: accepted
---

# Keep lifetime contracts visible in signatures

## Context

Callers need to check returned references without inspecting a callee's body.

## Decision

Infer unambiguous lifetimes locally. Encode ambiguous and stored-reference
relationships in checked signatures and types. Check uses against those
contracts and erase lifetime parameters during native specialization.

## Consequences

Ambiguous boundaries require annotations. Lifetime-only distinctions need no
extra machine-code instances.
