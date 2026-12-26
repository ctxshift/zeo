---
status: accepted
---

# Use value types and explicit representation boundaries

## Context

Users need predictable value and ownership behavior alongside explicit
external representations.

## Decision

Use records, tagged unions, enums, tuples, arrays, slices, optionals and
composition. Keep native layout compiler-controlled and make C layout,
alignment and packing explicit. Use validated UTF-8 views and explicit text
ownership. Closures borrow or move captures under ordinary lifetime rules.
Require definite initialization before a typed read or whole-value borrow.

## Consequences

External layouts need annotations. Closed matches must be exhaustive, and
consuming a variant or partially constructing a resource retains its
ownership obligations.
