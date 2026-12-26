# Candidate language specification 0.1

## Status and reading guide

This is a candidate specification based on accepted decisions Q1–Q80, ready for shared-understanding review. It is not an implemented language or a soundness/performance claim. [The interview](language-design.md) records decisions; [the overview](design-overview.md) is the shorter introduction.

Sections marked **Accepted contract** consolidate agreed requirements. **Derived requirement** identifies a consequence necessary to preserve those contracts. **Proposed completion** identifies a detail requiring review. Code and TOML illustrate proposed spellings; they are not compiler-tested grammar or an implemented schema.

Q78 authorizes the following review package. Accepted policies take precedence over any inconsistent example; a proposed spelling is not a new accepted semantic rule.

| Companion | Review focus |
| --- | --- |
| [Source grammar](source-grammar-v0.1-draft.md) | Declarations, types, expressions, patterns, lifetime notation, and comptime forms |
| [Worked contracts and examples](worked-examples.md) | Ownership, arenas, generic/dynamic interfaces, tasks, and foreign boundaries |
| [Build and target contract](build-and-targets.md) | TOML schema, package identity, controlled tools, cache evidence, and target tiers |
| [Conformance cases](conformance-cases.md) | Expected acceptance, rejection, runtime behavior, and invalidation |

## 1. Language boundary

**Accepted contract.** A statically and strongly typed general-purpose systems language with explicit allocation and cleanup, checked borrowing, compile-time execution, and reusable compilation. The core requires no OS, heap, scheduler, or garbage collector. There are no classes or inheritance. A VM can implement guest-managed memory behind unsafe interfaces without requiring host-language collection.

Initial embedded validation covers Arm Cortex-M and RISC-V32; Xtensa remains in the target plan. C output is the first backend, using a conservative C11/C17-based subset and validated GCC/Clang/vendor toolchains. TinyCC is optional. Backend capabilities must be checked; selecting C output alone does not establish support for a device.

## 2. Values and representations

**Accepted contract.** Records, tagged unions, enums, tuples, arrays, slices, and optionals are value types. Copying is permitted only when the fields and ownership rules permit it. Non-copy values transfer ownership explicitly. Closed-variant matching is exhaustive unless a fallback is explicitly written.

Checked references are non-null. Optional references represent absence. Raw pointers and uninitialized storage are distinct from safe typed references; raw dereference and unchecked initialization assertions require unsafe code. Unsafe authorizes specified operations without globally disabling checks.

Native type layout is compiler-controlled and may change across compiler versions. Foreign C layout, alignment, and packed-storage facilities are explicit and target-dependent. Logical integer width does not imply byte packing. An unaligned packed field cannot be exposed as an ordinary aligned reference without satisfying the reference's contract.

Text views are borrowed immutable validated UTF-8. Bytes represent arbitrary binary data. Owned strings use explicit allocators; C-string conversion is explicit. Closures explicitly borrow or move captures, use ordinary value storage, and acquire heap storage only through explicit allocation.

**Accepted contract (Q74).** Use `struct`, payload-bearing `enum`, `interface`, and `impl` spellings, with `pub` for exported declarations and `private` for file-private declarations. Ordinary declarations retain module visibility. The companion grammar proposes their concrete productions and explicit packed-access APIs.

## 3. Numerical behavior

**Accepted contract.** Integers support widths from 1 through 128 plus target-sized indices. Generated operations/helpers support widths absent from native C. Wider arbitrary precision is initially a library facility.

Ordinary integer arithmetic panics on overflow when runtime checks are enabled, the default in every build profile. Explicit unchecked builds omit implicit guards and require the programmer to satisfy operation preconditions; violations have undefined behavior, not guaranteed wrapping. Wrapping, saturating, and checked-result operations are explicit and retain their contracts in both modes. Numeric conversions are explicit, with contextual literal inference. Narrowing integer conversions return a typed error for out-of-range input; separately asserted conversions can panic and truncating conversions deliberately discard bits. Lossy conversions must be explicitly requested.

Initial floating types are f32 and f64. Ordinary arithmetic has specified rounding and NaN/infinity behavior, without implicit result-changing reassociation or contraction. Approximate operations are explicit. Transcendental libraries do not initially promise cross-target bit identity.

**Accepted numeric contract N1 (Q72), qualified by ADR-0035 for explicitly unchecked builds.** Integer division truncates toward zero; nonzero remainder has the dividend's sign. Division/remainder by zero, signed minimum divided by minus one, and overflowing signed negation panic. Signed minimum remainder minus one is zero. Left shift is multiplication by a power of two with representability checking for signed and unsigned types; representable negative results are valid. Signed right shift is arithmetic and unsigned right shift is logical. Negative counts and counts at least the logical width panic, including for explicit wrapping shifts. Wrapping shifts discard high bits. These semantics must not inherit C undefined behavior.

**Accepted numeric contract N2 (Q73).** Default floating arithmetic rounds to nearest, ties to even, with gradual underflow, signed zeros, infinities for floating overflow and defined division-by-zero cases, and NaNs for invalid operations. Fused multiply-add is explicit. NaN payload propagation is not guaranteed; ordinary safe arithmetic does not expose ambient rounding modes or exception flags. Exact conversions fail when a value cannot be preserved, including NaNs; preserve zero sign where applicable. Explicitly rounded floating conversions may lose precision, overflow to infinity, or underflow to zero. Float-to-integer conversion rejects nonfinite values and out-of-range rounded results. Software helpers may be needed to preserve these rules on embedded targets. Approximate and flush-to-zero operations require explicit selection.

**Accepted literal contract (Q80).** A contextually typed floating literal constructs that floating value by rounding its exact spelling once with nearest/ties-even. Thus `const ratio: f32 = 0.1;` is valid. A finite literal outside the destination's finite range is a compile-time error. Lossy conversions of already-typed values still require explicit rounding operations. An explicit exact conversion checks the original exact literal value before contextual rounding; it fails if that value cannot be represented exactly.

## 4. Ownership, borrowing, and initialization

**Accepted contract.** Shared read-only borrows or exclusive mutable borrows permit valid access. Signature-local contracts describe returned/stored relationships; local and unambiguous relationships can be inferred. Lifetime parameters do not create machine-code specializations.

Designated owners require release, transfer, or an explicit leak on normal exit. Aggregates containing owners inherit obligations. Allocator-backed owners retain the allocator capability needed for release unless statically fixed, and borrowed allocator state must outlive dependent owners. Metadata cost is visible; no universal hidden per-allocation header is required.

Local memory is not implicitly zeroed. Typed reads require definite initialization, and a safe whole-value reference requires a valid initialized value. Explicit constructors can zero/default values. Partial resource construction retains the obligations of already-created resources.

**Accepted global-storage contract (Q79).** Static storage has comptime-only initializers and no hidden startup constructors or shutdown destructors. Plain static data and synchronization primitives without release obligations are supported. Safe shared mutation requires checked synchronization/interior-mutability interfaces; raw mutable-static access requires unsafe code without weakening aliasing or concurrency obligations. Resource-owning application state is explicitly initialized, passed to its users, and shut down by the entry point. Global resource ownership requires a separate lifecycle contract and is not an implicit initial-language facility.

Cleanup remains programmer-written. `defer` and `errdefer` do not suspend. An unconditional deferred release reserves its owner against transfer out of the scope. An error-only release supports successful ownership transfer. The owner remains usable and borrowable before cleanup.

**Derived requirement.** Every path reaching a scheduled cleanup must still hold its required owner. An interior move followed by a possible error cannot leave an `errdefer` targeting a moved value. Leaking a handle never extends stack lifetimes or allows invalidation of outstanding borrows.

Illustrative accepted source style with proposed type/API spellings:

```text
fn make_buffer(allocator: &Allocator) -> Result<Buffer, LoadError> {
    var buffer = try allocate(allocator, 1024);
    errdefer release(move buffer);
    try populate(&mut buffer);
    return Result.Ok(move buffer);
}
```

The allocator relationship is inferable in this example; the companion examples spell it out. An ambiguous returned borrow needs a named relationship. Accepted lifetime notation includes `fn first<'a, T>(items: &'a [T]) -> Option<&'a T>`; lifetime parameters never multiply machine-code specializations.

## 5. Errors and cleanup failures

**Accepted contract.** Public signatures declare error types or sets; local inference is allowed. Errors may contain structured data and owners. Handle, propagate, or explicitly discard them while respecting their payload obligations. `try` propagates a typed error through the active cleanup scopes; panic invokes a non-returning handler without cleanup unwinding.

Deferred code handles errors locally and cannot propagate out of its enclosing function. Put recoverable shutdown failures in ordinary control flow. Preserve operation and cleanup failures together or choose an explicit priority policy; helpers cannot silently drop owning results.

Cleanup contracts distinguish consumption on failure from ownership returned for retry:

```text
// API sketches: the type contract determines which failure behavior applies.
fn close(file: File) -> Result<void, CloseError>;
fn try_close(file: File) -> Result<void, RetryCloseError<File>>;
```

An existing `file` is passed with `move`. In the second form the error carries ownership if retry is possible. Neither signature implicitly guarantees that external cleanup always succeeds.

## 6. Regions and arenas

**Accepted contract.** Scoped regions permit multiple live disjoint allocations. Bulk reset requires relevant borrows and ownership obligations to be resolved. Plain data can return region-bound references. Arena-backed owners produce explicit region-owner handles, optionally stored in an owning collection. Releasing handles performs resource cleanup; reset reclaims bytes.

**Derived requirement.** An arena of open files needs ownership bookkeeping independent of its allocation cursor. Resetting memory does not consume the file obligations. A safe API cannot return only an ordinary borrowed view while silently losing the obligation of an owner moved into storage.

**Proposed completion.** A `RegionOwner<'r, T>` handle couples a resource obligation with a region lifetime. An owning collection can consume a dynamic number of such handles through an explicit cleanup operation. The companion examples demonstrate reserved slots, ownership transfer, and session cleanup; unrestricted inter-region lifetime graphs remain deferred.

## 7. Generics, reflection, and interfaces

**Accepted contract.** Ordinary generics are checked against declared interfaces, independent of concrete uses. Interfaces support associated types/constants and default methods. An implementation's package must own its interface or type; overlap is rejected. Native higher-kinded parameters are deferred. Free-function names have one signature per scope; interface-directed operators and explicitly qualified ambiguous methods are supported.

Comptime-dependent generators may inspect concrete types and produce types/functions. Check the generated result for each relevant instantiation and cache it. Reflection follows visibility. Whole-program discovery uses explicit lists or declared build inputs. Comptime uses target widths/layout, tracked inputs, and execution limits; native foreign tools use separate declared build steps.

Generic lookup and privacy stay at the definition site. Specialization placement or caller import order cannot change behavior. Compilation reuse must account for selected implementation identities, associated items, defaults, and actual dependencies.

Illustrative dispatch signatures:

```text
fn scan<R: Reader>(reader: &mut R) -> Result<usize, R.Error>;
fn scan_dynamic(reader: &mut dyn Reader<Error = IoError>)
    -> Result<usize, IoError>;
```

The first is statically specialized. The second has an explicit runtime-selected interface. Borrowed dynamic views contain data/dispatch-table references and do not require heap allocation; owning erased storage is separately requested. Bind associated types in a dynamic view. Open type-generic/comptime methods remain static-only. Dynamic async requires an explicit task-storage contract.

**Accepted cost contract D1 (Q70).** Static dispatch requires no interface lookup, vtable, or allocation solely for interface use; its generated code is compared with equivalent concrete code under the same safety/optimization boundaries. Dynamic views target the cost of straightforward manually written data-pointer/function-table code, not an unconditional direct-call cost. Devirtualization is optional. Cross-boundary inlining/specialization may improve runtime code but introduces body dependencies and potential rebuilds.

**Accepted dynamic contract D2 (Q71).** Permit dynamic views of interfaces with explicitly marked static-only members. Dynamic methods need fixed runtime signatures after associated-type binding; other uses of an unknown concrete Self, open type/value generics, and unknown async frame layouts are static-only. Associated constants remain usable in static code and specialized method bodies but are unavailable through the erased view; they do not alone prevent forming a view. Runtime access uses an explicit method. Lifetime parameters alone do not imply runtime specialization.

## 8. Tasks and concurrency

**Accepted contract.** Explicit async/await works with application-selected executors; parallel CPU work is a separate awaitable facility. Task storage is caller/scope-owned or explicitly allocated. Tasks can move before starting, then keep stable addresses until completion. Permissions derived from ownership/members control thread transfer and concurrent access. Public async functions can promise portability and reject violating implementation edits.

Cancellation requests cooperative completion, acknowledged as a typed error at documented operations or explicit checks. Foreign work must finish or expose a cancellation contract. Completion precedes reclamation of used storage. Explicit asynchronous shutdown can shield ambient cancellation while preserving pending requests; no completion deadline follows from shielding.

A standard-library scoped-task operation is explicitly awaited. It runs a supplied body, completes or cancels-and-completes children, then returns. Early errors inside the body do not let children outlive borrowed stack data. Unrelated scope exits never acquire implicit suspension.

**Derived requirement.** Track completion obligations separately from ordinary resource-release obligations. A raw explicit leak cannot make a running task's stack frame or borrowed data safe to reclaim. API contracts must also account for owning success results produced after cancellation is requested.

**Proposed completion.** The scoped-task operation captures the body's result, performs required child completion under an explicit shutdown policy, then returns a typed combined outcome. Recursive tasks need explicit indirection/storage rather than an infinitely sized frame. The companion examples propose a capacity permit and explicitly awaited child helper that preserves both outcomes.

## 9. Modules, packages, and binaries

**Accepted contract.** One directory defines a multi-file module, and subdirectories define separate modules. Declarations are module-visible by default, with explicit public/file-private access and field visibility. Files may refer mutually inside a module; cross-module and cross-package import cycles are initially rejected.

A versioned package contains modules. Source distributions include TOML manifests and a lockfile. Distinct resolved versions have distinct type identities. Ordinary source edits preserve logical identities while changing content fingerprints. A compiler-independent precompiled generic-package format is deferred.

Emit executables and static/shared libraries. External shared-library interfaces initially use C-compatible contracts. C++ wrappers translate exceptions and establish ownership/safety contracts before safe wrappers expose them. No native cross-compiler-version ABI stability is promised. Generic artifact reuse is separate from the physical/global-state identity of copies in distinct linked images.

## 10. Compilation reuse

**Accepted contract.** Emit independent C/object units per source file plus separately reusable generic specializations coordinated within the build graph. Persist checked compiler data, generated C, and objects across compiler restarts. Ordinary private bodies do not invalidate other caller units unless a caller actually depends on their implementation, including explicit inlining/comptime use.

**Derived requirement.** One changed C unit is compiled as a unit, including unchanged functions inside it. The policy does not promise function-granular C backend reuse. Caller-observed layouts, frame requirements, lifetimes, and thread permissions remain semantic dependencies. A changed safety contract may require rechecking even when generated C remains identical.

**Accepted implementation contract C1 (Q75).** Maintain separate dependency queries for declarations/contracts, checked bodies, comptime results, concrete specializations, generated C units, compiled objects, and linked images. Fingerprint outputs so rechecking does not automatically cascade into regeneration when the observed result is unchanged. Internal database format and scheduling are implementation choices.

| Artifact | Required dependency classes |
| --- | --- |
| Checked body | Own semantics, referenced signatures/types, constraints, lifetimes, selected implementations |
| Comptime result | Definition, values/types, target semantics, observed reflection, declared external inputs |
| Specialization | Canonical definition/type/value/implementation identities and observed bodies/contracts |
| Generated C | Lowered unit, required declarations/layouts, codegen target/options, relevant source mapping |
| Object | Generated C, actual headers, native C compiler/toolchain identity and options, target/SDK inputs |
| Linked image | Objects, libraries, linker identity/options, scripts and relevant target inputs |

Generate stable declarations and symbols; omit irrelevant timestamps/randomness. Debug-location changes may cause debug work without semantic changes. Include real transitive foreign header/tool dependencies; never use source-file timestamps alone as proof that meaning is unchanged.

Lifetimes do not multiply machine-code specializations, but call-site lifetime checks remain context-dependent. Dynamic implementation selection cannot be omitted from specialization equivalence. Stable logical symbol identity and changed body fingerprints serve different purposes.

## 11. Build interface

**Accepted contract.** TOML configures packages, dependencies, targets, and profiles. Optional language-written steps declare tool identity, inputs, and outputs. Explain rechecking, C generation, object compilation, and linking through the changed dependency that caused each action.

**Proposed schema sketch, not an implemented configuration file:**

```toml
[package]
name = "example"
version = "0.1.0"
source-root = "src"

[dependencies]
support = { path = "../support" }

[targets.app]
kind = "executable"
root-module = "app"

[profiles.debug]
optimization = "none"

[profiles.iteration]
optimization = "speed"
cross-unit-inlining = "explicit"

[profiles.shipping]
optimization = "maximum"
```

All profiles retain safety guarantees by default. `runtime-checks = false` explicitly selects unchecked execution independently of optimization, including for debug; `--runtime-checks on|off` overrides the root profile for all source dependencies and emitted C. Implicit dynamic guards may be omitted, while compile-time checks, explicit numeric contracts, error returns, and cleanup remain. See [ADR-0035](../adrs/0035-explicit-unchecked-builds.md). Build-time host execution and target-semantic comptime are separate activities. Source membership, generated outputs, conditional compilation, and tool environments must be reflected in the dependency graph. The companion build contract proposes filenames, commands, schema, and lockfile entries.

**Accepted execution contract (Q76).** Cacheable steps declare file/tool/environment inputs and outputs and run with enforced or validated isolation. Track discovered inputs such as headers. Fetch dependencies separately against the lockfile. Uncontrolled host steps explicitly opt out of step caching and rerun; identical outputs can preserve downstream reuse. Input declarations alone are not proof of isolation.

**Accepted target contract (Q77).** Report support per target/ABI/toolchain combination, distinguishing code generation, executable/link validation, and device execution. Hardware floating point, atomic widths, TLS, interrupts, and SDK facilities are individual capabilities. Unsupported facilities produce diagnostics; no mandatory heap/OS or silent global-lock fallback for atomics. Explicit libraries may provide documented alternatives.

## Compiler diagnostics

**Accepted requirement (2026-09-15).** Provide Rust-quality compiler error messages: explain what went wrong, identify precisely where, and suggest how to fix it when possible. Diagnostic quality is part of each language feature's acceptance, including ownership, lifetimes, generics, comptime, async, module boundaries, and foreign calls. A compiler cannot always infer the intended program; accurate explanations take precedence over speculative repairs.

**Derived requirement.** Preserve original source provenance through parsing, checking, lowering and generated code. Related locations must remain available where they explain the failure: the expected type or constraint, the declaration, the earlier move, the conflicting borrow and its later use, or the call that triggered comptime evaluation. A user language error must be explained in user source terms; an internal compiler failure or foreign toolchain failure must be identified honestly rather than misreported as a user type error.

**Proposed delivery contract.**

- Use structured diagnostics shared by terminal and machine-readable output: diagnostic code, severity, concise summary, primary source range, labeled related ranges, explanatory notes, and optional suggestions. Keep wording understandable without requiring knowledge of compiler internals. Exact codes and output schema remain design details.
- Show actual and expected types or violated obligations where relevant. For generic/comptime failures, show a bounded chain from the user's invocation to the failing definition or generated operation, with additional detail available on request.
- Distinguish concrete edit suggestions from tentative advice. Only mark an edit automatically applicable when the compiler has sufficient evidence it is valid; syntactic validity alone does not establish intended behavior. Do not suggest adding unsafe, leaking resources, suppressing checks, or lossy conversions merely to silence an error. Never apply changes as a side effect of ordinary compilation.
- Recover at bounded, meaningful boundaries to report independent errors in deterministic order. Suppress follow-on messages caused only by already-invalid expressions or declarations. Do not guess a missing type and present dependent conclusions as established facts.
- Map generated C failures back to source when provenance permits; retain tool identity, original backend details, and generated locations for investigation. Do not fabricate source blame when mapping is unavailable.
- Validate diagnostic codes, ranges, related labels and suggestion applicability with fixtures, alongside reviewed terminal examples. Cover UTF-8, tabs, CRLF, multiline spans and end-of-file errors. Recompile after applying automatically applicable suggestions to fixtures; this validates those repairs, not a universal inference of intent.
- Retain compact source/reason information during successful compilation; construct expensive explanations and render snippets on demand. Cache reuse must never show stale snippets, positions or semantic explanations after edits. Measure successful-build overhead and time to the first useful diagnostic on failing builds without weakening safety checks to improve timing.

The bootstrap implements the initial syntax/name/type diagnostic slice. Each language feature must add relevant diagnostic fixtures; the initial slice does not claim ownership, generic or async diagnostics before those features exist. The conformance blueprint defines cross-feature cases.

## 12. Acceptance and outstanding work

Use [Core Value 3](../core-values.md#3-fast-sound-incremental-compilation): i7-11700K/approximately 32 GiB Windows reference, corpus around 100,000 source lines/1,000 files, under-two-second ordinary private-edit iteration including restarted compiler and linking/launch, and a provisional 5% runtime budget against shipping optimization. These targets have not been demonstrated.

Required conformance examples include move-after-defer rejection; valid errdefer transfer; partial owner construction; borrowed return lifetimes; region handles and reset; early-error task completion; cancellation with owning success; async permission edits with unchanged frame size; same specialization across modules; changed associated implementation; target-dependent comptime; arithmetic boundaries under optimization; and C ABI layout/callback tests.

**Review gate (Q78).** Review the companion grammar, proposed library contracts, TOML schema, and conformance examples as a coherent 0.1 design. Exact benchmark fixtures, toolchain/device evidence, compiler soundness, generated code quality, and performance remain future validation work. Accepted requirements must not be weakened to make an example compile; examples that expose conflicts return to the interview. Confirm shared understanding before implementing a compiler.

The draft review's global-storage and floating-literal questions are settled by Q79/Q80. No numbered policy recommendation remains unanswered. The package now awaits shared-understanding confirmation, with library/platform follow-ups and empirical validation still explicitly identified; it is not a complete implemented standard library or verified compiler.

Document validation on this revision: all three fenced TOML examples parsed; local Markdown links, balanced code fences, unique section headings, and stale Q79/Q80 status markers checked; 85 distinct conformance case IDs recorded. The proposed grammar and language examples have not been executed or type-checked by a compiler; document checks cannot establish runtime correctness.
