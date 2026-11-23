---
status: accepted
---

# Generate separately cached C++ bindings with explicit safety contracts

Provide direct calls to selected C++ header APIs through an optional host-side Clang importer, which publishes compact Zeo interfaces and independently compiled C++ adapters. Developers select declarations in Zeo source without repeating C++ signatures or writing C wrappers; package manifests supply include paths, language standard and native link inputs. Retain the [C-compatible boundary](0003-c-boundary-for-cpp.md) and [C backend](0012-c-output-first.md). This extends the earlier manual-wrapper scope without making C++ tooling mandatory for C-only, freestanding, or WASI builds. The [interop research](../research/cpp-interop-design-comparison.md) establishes mechanisms, not measured performance.

## Consequences

- Cache imported interfaces, safety contracts, requested specializations, generated adapters and objects separately, while preserving native Zeo C object caching (and validated linking when link closure capture succeeds) across targets that enable `cpp import` or `[cpp].sources`; key `cpp_linker` only in the link recipe so C compilation caches remain shared. Track transitive headers, lookup inputs, macros, target/ABI, standard library, tool versions and relevant flags. Revalidate changed foreign inputs, then propagate changes only when observed results differ; a changed safety contract must recheck callers even when machine code is unchanged.
- Raw foreign operations require unsafe authorization unless a reviewed interface establishes a safe contract. Contracts cover ownership, borrowing, retention, invalidation, callbacks, thread permissions and failure paths. Unsafe markings assign responsibility for foreign behavior without disabling unrelated native checks.
- Begin with selected functions, opaque foreign owners and explicit template specializations. Release operations used with `defer` invoke the matching C++ destructor and deallocator; nontrivial objects need stable storage or validated C++ move operations. Translate exceptions before crossing the C boundary.
- Raw imported calls require `unsafe`; reviewed Zeo binding code may expose safe APIs. Potentially throwing calls return an allocation-free typed `Result`; validated `noexcept` calls may return directly. Header import alone cannot establish ownership or lifetime safety.
- Keep C++ tooling optional for C-only and freestanding programs. Arbitrary native/C++ template mixing, inheritance and coroutine integration need separate scope decisions.

## Open details and validation

The [implementation plan](../archive/cpp-interop-plan.md) records the first scope, source selection grammar, error policy, delivery slices and validation gates. Prototype real and template-heavy APIs; measure cold builds, restarted warm builds, header changes, runtime costs and diagnostics. Require a private native-body edit using unchanged bindings to reuse foreign artifacts without invoking the importer or C++ compiler, while still validating dependencies and linking as needed; new specializations and changed headers may legitimately incur substantial C++ work. Contract annotation syntax and any broader C++ feature remain separate implementation decisions.
