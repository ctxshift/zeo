---
status: accepted
---

# Verify an explicit subset of checked Zeo in Lean

## Context

A source verification check must refer to the program Zeo actually checked.
Lean should remain optional for ordinary compilation. Treat a compiler
translation and a user-supplied proof as different trust boundaries.

## Decision

Export an explicit allowlist from the checked program, resolved project and
transitive checked dependencies. Reject unsupported reachable operations.
Preserve evaluation order, checked failures and explicit type semantics.
Generate theorem statements from separately reviewed laws, bind proof inputs
to current source and tool identities, and audit theorem types and axioms
with the pinned Lean kernel.

## Consequences

A proof establishes the selected theorem under the exported semantics and
reviewed assumptions. It leaves native code generation, external operations
and areas outside the verification subset to separate evidence. See the
[verification contract](../reference/source-verification.md) and
[source verification guide](../guides/source-verification.md).
