# Core values

These principles guide the design and implementation of the Zeo programming language, its compiler, and its tooling. They are ordered by tie-breaking precedence: when two goals conflict, earlier values take priority. Architecture Decision Records in [`docs/adrs/`](adrs/) reference these values when weighing trade-offs.

## 1. Soundness and safety by default

Verify memory, ownership, numeric, and concurrency invariants statically and consistently, and never let optimization silently disable safety. Checked references, non-nullability, bounded slices, checked arithmetic, strict floating-point semantics, definite initialization, and derived thread-transfer permissions are the default across every build profile.

Escape hatches (`unsafe`, explicit unchecked builds, and fast-math modes) must be explicit, narrow, and honest about the invariants they hand back to the programmer. They never silently weaken unrelated compile-time checks.

## 2. Explicitness over hidden behavior

The compiler checks obligations; the programmer writes execution, allocation, cleanup, control flow, and cost. Avoid implicit destructors, exception unwinding, hidden heap allocations, ambient suspension, hidden static startup or shutdown code, implicit local zeroing, and silent lossy conversions.

Make the explicit path concise and compiler-checked (such as `defer`, `errdefer`, `try`, and linear resource obligations) rather than hiding work behind syntax.

## 3. Fast, sound incremental compilation

Do not force a choice between fast rebuilds and fast binaries. Design language boundaries and persistent, dependency-tracked caches so both routine optimized iteration builds (targeting sub-2-second private-edit rebuilds within a provisional 5% runtime budget of maximum shipping builds) and full release (`shipping`) builds compile fast and reuse prior work intelligently.

Isolate ordinary private function bodies from caller dependencies, deduplicate generic specializations, track comptime and native-header closures soundly, and carry reuse through linking with incremental links and persistent ThinLTO caches. Speed never justifies reusing a stale safety verdict or an unvalidated artifact.

Apply the [incremental compilation decision](adrs/0044-incremental-compilation.md)
to the compiler itself and to user programs. Measure time to diagnostics,
time to a runnable artifact and the artifact's runtime separately.

## 4. Freestanding foundation, application-owned policy

Require no operating system, heap, garbage collector, or global scheduler in the core language so the same language scales from 32-bit microcontrollers and WebAssembly components to hosted native systems.

Put mechanisms in the language and leave allocation, scheduling, container growth, and runtime capability policies to libraries and applications. Report target capabilities honestly rather than fabricating unsupported features behind hidden locks or runtime fallbacks.

## 5. Local, readable semantics over cleverness

A reader and a compiler should be able to understand code from its signatures and local definitions without whole-program search or syntactic magic. Favor value types and composition over classes and inheritance, exhaustive pattern matching, signature-local lifetime contracts, constrained generics with definition-site lookup, package-owned non-overlapping implementations, bounded overload resolution, typed visibility-respecting compile-time execution over text macros, and one canonical formatting style.

## 6. Pragmatic, honest interoperability

Integrate cleanly with native and WebAssembly ecosystems through explicit C and WIT boundaries without distorting the core language. Use portable C output as a practical first backend decoupled from semantic analysis, keep C++ bindings optional behind cached C-compatible adapters that translate exceptions, and make foreign layouts explicit while keeping native layouts free.

Importing a foreign declaration never implies safety. Raw foreign calls stay `unsafe` until wrapped behind a reviewed contract.

Implement project-owned compiled code in Zeo. Keep handwritten C only where
compatibility, a required feature Zeo cannot express, or a demonstrated
performance requirement makes it necessary. Keep that boundary small and
move logic back to Zeo when the constraint disappears. This principle applies
to the implementation of the [C11 backend](adrs/0012-c-output-first.md) too.

## 7. Clear, explainable diagnostics and tooling

Explain compiler errors and build invalidations in user terms with accurate source provenance across lowering and generated code. Never guess programmer intent, fabricate blame, or suggest `unsafe`, resource leaks, or lossy conversions merely to silence a diagnostic.

Treat diagnostics, build-explanation output (`--explain`), formatting, linting, testing, and language-server support as first-class parts of every feature.

## 8. Evidence over dogma

Keep Zeo general-purpose rather than letting any single workload domain distort the language. Treat performance budgets, optimization trade-offs, and backend choices as testable hypotheses backed by real benchmarks, and verify critical compiler and cache protocols rigorously with conformance suites, stale-cache tests, and formal models where warranted.

## Resolving trade-offs

When evaluating a proposal or writing an ADR, check tensions against this order:

- **Soundness over speed (#1 over #3):** Never weaken safety checks or reuse an unverified cache entry to shave compile time. Fall back to fuller validation whenever a sound fast path cannot be proven.
- **Explicitness over pure isolation (#2 over #3):** Preserve explicit, heap-free representations (such as caller-owned async task frames) rather than hiding allocation behind an opaque pointer solely to hide layout dependencies.
- **Incremental reuse over unbounded magic (#3 over #5 and #6):** Exclude features that break modular checking or sound caching, such as unrestricted comptime side effects, implicit cross-unit inlining, arbitrary overload sets, or cross-module import cycles.
- **Freestanding core over ecosystem breadth (#4 over #6):** Keep heavy host-only tooling such as C++ importers optional and isolated so C-only, embedded, and WASI targets pay no complexity or runtime cost.
