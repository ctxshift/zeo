---
status: accepted
---

# Coordinate and persist reusable generic specializations

## Context

Specializations shared across modules can repeat analysis, code generation
and native compilation.

## Decision

Coordinate equivalent specializations inside a build graph. Use canonical
definition, type, value and selected implementation identities together with
observed dependencies. Preserve defining lookup and privacy, and reuse
verified checked data, emitted C or objects across invocations where supported.

## Consequences

Instances that observe different inputs require separate results. Artifact
reuse still depends on compiler contracts, target, options and linked-image
boundaries. Verify individual reuse claims with
[focused controls](../development/incremental-compilation.md).
