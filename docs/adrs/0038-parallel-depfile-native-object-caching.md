---
status: accepted
---

# Parallel native compilation and validated depfile object caching

## Context

Independent dirty units can run concurrently. Persistent reuse needs a sound
record of what each compiler and preprocessor actually read.

## Decision

Use bounded parallel compilation with deterministic output and link
ordering. For recognized GCC, Clang and clang-cl drivers, compare discovery
and production depfiles and track selected headers, ordered search roots,
negative lookups, tool identities, environment and flags. Require a
preprocessor transcript where static resolution cannot account for dynamic
includes or framework precedence. Build without persistent object reuse
when the driver or its dependency closure cannot be validated.

## Consequences

Object reuse can avoid recompilation across processes. Linking is a separate
reuse decision with its own dependencies. The
[toolchain internals](../architecture/toolchain-internals.md) distinguish
driver coverage.
