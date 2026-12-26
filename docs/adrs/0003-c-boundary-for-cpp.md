---
status: accepted
---

# Integrate C++ through a C-compatible boundary

## Context

Native libraries use C++ objects, templates, exceptions and toolchain-specific
ABIs. Those facilities differ from Zeo's language and runtime contracts.

## Decision

Cross the language boundary through C-compatible wrappers. Translate C++
exceptions at that boundary. Require reviewed foreign contracts for Zeo APIs
that expose checked ownership and borrowing.

## Consequences

Wrappers and generated adapters must establish the foreign preconditions.
[Optional C++ imports](0036-cached-cpp-bindings-with-explicit-contracts.md)
automate selected adapters inside this boundary.
