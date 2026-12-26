---
status: accepted
---

# Generate separately cached C++ bindings with explicit safety contracts

## Context

C++ headers supply declarations but cannot express Zeo lifetimes and ownership
contracts. Foreign parsing and compilation can also dominate an otherwise
local edit.

## Decision

Use an optional Clang-based importer with independently generated Zeo
interfaces and C-compatible adapters. Track headers and lookup inputs,
macros, compiler and ABI, the standard library, relevant flags,
specializations, and explicit safety contracts. Keep imported interfaces,
safety contracts and adapter objects as separate reuse boundaries. Recheck
affected callers whenever an observed foreign safety contract changes,
even when the generated machine code is identical. Treat a change limited
to C++ linker selection as a link dependency.

Preserve the [C-compatible boundary](0003-c-boundary-for-cpp.md). Keep the
importer optional for C-only and freestanding programs.

## Consequences

Raw operations require unsafe authorization. A reviewed wrapper can provide
safe ownership, borrowing, retention, invalidation, callback, thread
permission and failure rules. Opaque owners retain stable native storage or
use validated C++ move operations. Explicit release invokes the matching
destructor and deallocator. Throwing calls translate exceptions to a typed
result before crossing the C boundary. An ordinary Zeo body edit with
unchanged foreign inputs should reuse the validated foreign artifacts. See [supported C++ interop](../reference/cpp-interop.md) for the
enabled forms and toolchain requirements.
