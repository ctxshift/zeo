---
status: accepted
---

# Scoped native-sources caching and streaming link inputs

## Context

An ordinary Zeo edit can leave a package's native C inputs unchanged.
Copying every explicit object and archive into staging makes even link-input
validation expensive.

## Decision

Key host-native C units by their content, package path membership, relevant
compiler settings and verified include closure. Stream validation of
explicit objects and archives. Pass stable inputs directly to the linker
when the implementation can prevent concurrent writes or revalidate before
publication.

## Consequences

A Zeo body edit can preserve native-source objects. Changed C or headers,
a shadowed header, or a changed archive requires the affected object or linked
image to be reconsidered. Handle uncertain snapshots conservatively.
