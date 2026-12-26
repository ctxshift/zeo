---
status: accepted
---

# Native cross-builds with Zig

## Context

The selected target must agree across frontend layout, package overlays,
generated C, assets, and the final image. The host toolchain already covers
ordinary native builds.

## Decision

Keep Zig optional and use its C driver and archiver for supported cross
tuples. Use the selected tuple for package inputs and check explicit object
and archive formats and the staged image before publishing. Preserve the
default target and SDK selection for a matching host tuple.

## Consequences

Keep generated C and staging distinct per target. A prefixed driver requires
its own evidence for persistent native artifact reuse. Machine and platform
checks protect artifact selection; header import and cross C++ need separate
frontend and toolchain support. See the [cross-build guide](../guides/native-cross.md).
