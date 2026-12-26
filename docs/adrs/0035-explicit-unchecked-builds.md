---
status: accepted
---

# Select runtime safety independently of optimization

## Context

Optimization and responsibility for dynamic safety preconditions are
independent choices.

## Decision

Enable runtime checks by default in every profile. Require explicit
build-wide opt-out through the selected profile or its command-line override.
Retain static checks, explicit panics, error returns, cleanup, allocation
failure, and declared checked-result, wrapping and saturating behavior.

## Consequences

A violated unchecked precondition is undefined behavior. Encode the selection
in generated C and native artifact inputs. A source build setting leaves
prebuilt foreign libraries governed by their own contracts.
