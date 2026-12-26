---
status: accepted
---

# Execute comptime with target semantics and controlled inputs

## Context

A cross build can have target sizes and layout different from its host.
Uncontrolled tool execution would add hidden build inputs.

## Decision

Evaluate comptime under the selected target's semantics with tracked inputs
and bounded execution. Put native host tools in declared
[build steps](../reference/host-build-steps.md).

## Consequences

Host and target values can legitimately differ. A changed observed comptime
input invalidates dependent evaluation and generated code.
