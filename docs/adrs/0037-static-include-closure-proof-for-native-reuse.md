---
status: accepted
---

# Static include-closure proof for native object reuse

## Context

An unchanged header digest alone cannot detect a new file that would shadow
the previously selected include. A preprocessor replay for every unit can
dominate a warm build.

## Decision

For MSVC, account for every dependency the compiler opened through a static
proof of include resolution, including the ordered candidate paths that must
remain absent. Capture one consistent snapshot of the dependencies shared
by a batch. If a directive, macro expansion, token paste, or another
preprocessor feature makes static resolution ambiguous, require a validated
preprocessor transcript for reuse.

## Consequences

Changing a selected header, adding a shadow, or changing compiler context must
invalidate a reuse decision. Dynamic preprocessing pays the cost of replay.
The [incremental verification guide](../development/incremental-compilation.md)
covers warm reuse and invalidation controls.
