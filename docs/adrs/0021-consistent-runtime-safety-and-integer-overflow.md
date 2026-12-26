---
status: accepted
---

# Preserve runtime safety and integer behavior across build profiles

## Context

Changing optimization should preserve checked language behavior, including
arithmetic that C would otherwise leave undefined.

## Decision

Keep implicit runtime checks enabled by default in all profiles, subject to
[explicit unchecked builds](0035-explicit-unchecked-builds.md). Check
integer overflow, divisor and shift preconditions. Define explicit wrapping,
saturating, checked-result and conversion operations separately. Define
logical integer widths independently of physical packing. Use strict
floating-point semantics by default, including signed zeros, gradual
underflow and nearest-even rounding for contextually typed literals.

## Consequences

The backend must preserve defined behavior and may need helper operations.
Lossy conversion and approximate arithmetic are explicit choices. Support and
qualification for particular widths and operations depend on the target.
