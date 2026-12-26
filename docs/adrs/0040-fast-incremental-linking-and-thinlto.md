---
status: accepted
---

# Fast incremental linking and ThinLTO for native builds

## Context

Link time can dominate a small edit. Linker choice and optimization affect
different dependencies, and saved linker state is unsafe if used outside
its compatible toolchain and output slot.

## Decision

Separate link-only options from object compilation keys. Include LTO in keys
for objects it changes. Select eligible incremental system-link state or
ThinLTO caches by toolchain compatibility. Keep slot paths stable for
unchanged inputs and keep debug data paired with the image. Validate or
discard failed slot state before reuse and publish usable outputs atomically.
Use portable machine-code archives where the supported toolchain permits it.

## Consequences

Modes depend on the C/C++ driver and linker. Full and incremental linking use
different reuse proofs, and toolchain changes can force a fresh link. See
[CLI profiles](../guides/cli-and-packages.md) for the supported options and
the [link timing experiment](../../benchmarks/evidence/observations/native-linking.md) for
Rust-reference measurements.
