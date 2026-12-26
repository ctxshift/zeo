---
status: accepted
---

# Check ordinary generics against declared constraints

## Context

Rechecking every generic body solely at use sites obscures its requirements
and couples callers to internal details.

## Decision

Check ordinary generic definitions against declared named constraints. Resolve
their explicit implementations statically by default. Allow associated types,
constants and default methods under [package coherence](0017-package-owned-interface-implementations.md).
Evaluate and check generated code against distinct concrete inputs when it
depends on comptime values or reflection.

## Consequences

Ordinary generic checking can be reused separately from generated machine code.
Concrete evaluation can introduce additional checking and specialization work.
Use [runtime views](0032-explicit-runtime-interface-views.md) when dynamic
dispatch is required.
