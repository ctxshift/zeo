---
status: accepted
---

# Require package ownership of an interface or its implementing type

## Context

Two dependencies could otherwise provide different implementations of the
same interface for the same type.

## Decision

Allow an implementation in the resolved package that owns either the
interface or the type. Reject overlapping implementations. Apply the rule
at package scope independently of module layout.

## Consequences

Adapters that own neither side can define a local wrapper. The rule keeps
implementation selection coherent across the dependency graph.
