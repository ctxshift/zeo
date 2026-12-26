---
status: accepted
---

# Separate borrowed runtime views from allocation and static dispatch

## Context

Static generic dispatch, erased references and ownership require different
representations and costs.

## Decision

Make runtime interfaces explicit data and dispatch-table views. Keep borrowed
and owned storage distinct. Fix associated types at erasure. Keep open generic
methods and operations needing unknown concrete Self static. Access
associated constants through runtime methods where needed. Dynamic async
requires an explicit task-storage contract.

## Consequences

Static dispatch needs no runtime view allocation. Compare dynamic calls with
an equivalent manual data-pointer/function-table boundary. Indirect-call
elimination is optional. See [runtime interfaces](../language/runtime-interfaces.md).
