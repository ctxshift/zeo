---
status: accepted
---

# Start with source packages and stable logical identities

## Context

Ordinary edits should keep stable logical declaration identities without
allowing reuse after an observed source or dependency change.

## Decision

Distribute source packages with lockfiles that pin resolution and integrity.
Use stable logical package and type identities separate from content
fingerprints. Distinct resolved versions can carry distinct type identities.

## Consequences

Check cache reuse against observed fingerprints. Consumers compile generics
from source without needing a compiler-independent precompiled format.
