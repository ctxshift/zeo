---
status: proposed
---

# Generate separately cached C++ bindings with explicit safety contracts

Provide convenient C++ calls through an optional host-side importer, using Clang where accurate C++ declaration and template analysis is needed, which publishes compact native interfaces and independently compiled C++ adapters. Retain the [C-compatible boundary](0003-c-boundary-for-cpp.md) and [C backend](0012-c-output-first.md), accepting adapter/tooling work to isolate ordinary native compilation from repeated C++ header parsing and platform-specific C++ ABI implementation. This is a rough proposal informed by the [interop research](../research/cpp-interop-design-comparison.md); it does not supersede the accepted scope or establish performance results.

## Consequences

- Cache imported interfaces, safety contracts, requested specializations, generated adapters and objects separately. Track transitive headers, lookup inputs, macros, target/ABI, standard library, tool versions and relevant flags. Revalidate changed foreign inputs, then propagate changes only when observed results differ; a changed safety contract must recheck callers even when machine code is unchanged.
- Raw foreign operations require unsafe authorization unless a reviewed interface establishes a safe contract. Contracts cover ownership, borrowing, retention, invalidation, callbacks, thread permissions and failure paths. Unsafe markings assign responsibility for foreign behavior without disabling unrelated native checks.
- Begin with selected functions, opaque foreign owners and explicit template specializations. Release operations used with `defer` invoke the matching C++ destructor and deallocator; nontrivial objects need stable storage or validated C++ move operations. Translate exceptions before crossing the C boundary.
- Keep C++ tooling optional for C-only and freestanding programs. Arbitrary native/C++ template mixing, inheritance and coroutine integration need separate scope decisions.

## Open details and validation

Binding syntax, contract annotations, supported by-value types, adapter grouping and toolchain compatibility remain to be designed. Prototype real and template-heavy APIs; measure cold builds, restarted warm builds, header changes, runtime costs and diagnostics. Require a private native-body edit using unchanged bindings to reuse foreign artifacts without invoking the importer or C++ compiler, while still validating dependencies and linking as needed; new specializations and changed headers may legitimately incur substantial C++ work.
