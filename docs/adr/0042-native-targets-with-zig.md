---
status: accepted
---

# Native cross-builds with Zig

## Context

The selected native tuple already drives compile-time predicates and the C
target guard. Native package overlays, assets and link commands historically
used the host tuple. A cross build needs generated C, package C, and prebuilt
link inputs to agree on a target before publishing the output.

## Decision

Support `x86_64-linux`, `aarch64-linux`, and `aarch64-macos` with `CC="zig cc"`.
Zeo supplies Zig's target argument to cross compilation and linking and uses
Zig's archiver for static libraries. A matching host tuple keeps the driver's
default target and SDK selection. Linux targets use GNU libc. Package C overlays
and native assets use the selected tuple. Zeo checks the format and machine
of explicit link inputs, archive members, and the staged output. Mach-O objects
must target macOS, and staged executables and shared libraries must match the
requested artifact kind before publication. Cross-target
header imports and package C++ sources require separate frontend and C++
toolchain support. Native execution is a host operation.

Resolve a literal `CC` path first, then parse a command with arguments into
an executable and an argument vector. For cache reuse, the existing compiler
and linker probes describe standalone host drivers. Zig and other drivers
with command prefixes therefore compile and link without persistent native
artifact reuse. Cross targets have distinct cache directories under the
user-selected cache root, including separate generated C paths. This lets
concurrent builds for different tuples keep their intermediate inputs separate.
