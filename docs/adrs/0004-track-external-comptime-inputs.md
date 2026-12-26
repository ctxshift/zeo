---
status: accepted
---

# Track external inputs to compile-time execution

## Context

Compile-time evaluation can affect types, generated code and later artifacts.
External effects complicate replay and can conceal invalidation dependencies.

## Decision

Track declared external inputs to compile-time computation and make reuse
conditional on those inputs. Keep compile-time effects inside the
[target-aware evaluation boundary](0027-target-aware-controlled-comptime.md).

## Consequences

A result can be reused when the inputs it observes are unchanged. External
tools that need a broader environment use [declared build steps](0029-declarative-builds-with-explainable-invalidation.md).
