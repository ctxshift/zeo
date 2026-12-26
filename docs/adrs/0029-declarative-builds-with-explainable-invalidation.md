---
status: accepted
---

# Use TOML configuration and explainable build dependencies

## Context

Generated inputs must be reproducible and explainable across fresh compiler
processes.

## Decision

Declare packages, selected targets, profiles and build steps in TOML.
Record file, tool and environment dependencies for a cacheable step and
enforce or validate its input boundary. Require uncontrolled host tools to
opt out of step reuse. Propagate output changes to their consumers.

## Consequences

Build explanations should identify the input that triggered work. See the
[host step contract](../reference/host-build-steps.md) for current support.
