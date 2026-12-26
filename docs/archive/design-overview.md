# General-purpose systems language: accepted design

This consolidates accepted commitments through question 80. The 0.1 design package is ready for shared-understanding review; it is not an implemented or benchmarked language. See the [candidate specification](language-spec-draft.md) and its companion grammar, examples, build schema, and conformance cases. The working codename is temporary.

## Purpose

A statically and strongly typed language for general-purpose systems programming, with readable source, explicit allocation and cleanup, checked ownership, and predictable compilation reuse. Games, editors, embedded programs, and a possible Erlang VM port are representative workloads rather than special language domains.

The core needs no OS, heap, scheduler, or garbage collector. Applications can build managed guest heaps behind unsafe interfaces; a host-language collector is deferred. Initial embedded validation targets Arm Cortex-M and RISC-V32, with Xtensa retained in the target plan.

## Types and computation

The accepted source style uses fn, const/var, typed parameters, arrow returns, braces, Result/Option, try, defer/errdefer, explicit shared/mutable borrows, and explicit move for existing non-copy values. Unambiguous lifetimes are inferred; named relationships remain available.

- Value records, tagged unions, enums, tuples, arrays, slices, and optionals; no classes or inheritance.
- Named generic interfaces, explicit implementations, associated types/constants, default methods, and static dispatch by default. Dynamic dispatch is explicit.
- Borrowed runtime interfaces pair data and dispatch-table references without mandatory heap allocation. Associated types are fixed; open generic/comptime methods remain static-only, and dynamic async methods require explicit task storage.
- Static interfaces require no runtime interface dispatch or allocation. Dynamic interfaces target equivalent manual function-table costs. Compare equivalent safety and optimization boundaries; eliminating runtime-selected indirect calls is an optional optimization, not a guarantee.
- Interfaces may mix dynamic-compatible and explicitly static-only methods. Associated constants do not block forming a dynamic view but require explicit methods for runtime access. Unknown concrete-Self operations and open type/value generics remain static-only.
- An implementation's package must own its interface or type. Overlap is rejected; wrappers adapt foreign-interface/foreign-type pairs.
- Ordinary generic bodies are checked against interfaces independently of uses. Comptime-dependent generation is checked for each relevant concrete instantiation and cached.
- Compile-time reflection and type/function construction use the language's own execution model. Reflection respects visibility, and registries have explicit inputs.
- Comptime follows target widths/layout, with tracked inputs and execution limits. Native foreign tools run through separate declared build steps.
- Borrowed immutable UTF-8 text is distinct from bytes. Owned strings use explicit allocators. Closures have explicit borrow/move captures and no implicit heap allocation.

## Memory and resources

- Checked references are non-null and distinct from raw pointers; absence uses optionals and slices carry bounds.
- Shared read-only borrowing or exclusive mutable borrowing. Lifetimes are inferred locally and in unambiguous signatures, with explicit relationships where needed. Lifetime parameters do not specialize machine code.
- Designated owners require explicit release, transfer, or an explicit decision to leak on normal exit. Aggregates containing owners inherit obligations.
- No implicit destructors. Synchronous defer schedules explicit cleanup; errdefer handles error-exit cleanup. Unconditional deferred release prevents transferring its owner out of scope.
- Owners retain their allocator capability unless statically fixed; allocator lifetimes and visible metadata costs are part of the design. Allocation failure is typed, with explicit panic-on-failure alternatives.
- Safe arenas initially use scoped regions. Plain data can use region-bound references; resource-owning values use explicit region-owner handles or an owning collection. Reset cannot invalidate live borrows or stand in for releasing external resources.
- Raw operations and low-level representations require unsafe code, which authorizes specific operations without disabling unrelated checks.
- Local storage is not implicitly zeroed; typed reads require definite initialization. Partial resource construction retains explicit cleanup obligations.
- Static storage uses comptime initializers without hidden startup constructors or shutdown destructors. Shared mutation uses checked synchronization/interior mutability; raw mutable-static access is unsafe. Resource-owning application state is explicitly initialized, passed to users, and shut down by the entry point.

## Errors and runtime checks

Public functions declare typed errors, which may carry structured payloads. Callers handle, propagate, or explicitly discard errors; owning payloads retain cleanup obligations. Panic invokes a non-returning handler without unwinding or promising cleanup.

Deferred code handles errors locally. Recoverable cleanup failures belong in normal control flow, preserving combined failures or applying an explicit policy. A cleanup signature states whether it consumes ownership on failure or returns the owner for retry. Matches over closed variants are exhaustive unless an explicit fallback is provided.

Safety guarantees remain across build profiles. Checks can be optimized away when proven unnecessary. Ordinary integer overflow panics; wrapping, saturation, and checked-result arithmetic are explicit. Numeric conversions are explicit, narrowing may return a typed error, and asserted/truncating conversions are separately requested. Lossy conversions are explicitly requested.

Initial integer widths include 1 through 128 bits and target-sized indices, with logical width distinct from packing and helpers where native C types are insufficient. Division truncates toward zero; signed-minimum remainder by minus one is zero. Left shifts check representability, signed right shifts preserve sign, and invalid shift counts panic.

Initial f32/f64 arithmetic uses nearest/ties-even rounding, gradual underflow, signed zeros, infinities, and NaNs without implicit result-changing reassociation/contraction. Exact conversions reject unpreservable values and NaNs; explicitly rounded conversions permit specified loss. NaN payload propagation and cross-architecture transcendental bit identity are not promised. Some embedded targets require software helpers for strict behavior.

A contextually typed floating literal, such as `const ratio: f32 = 0.1;`, explicitly constructs the nearest/ties-even value. Out-of-range finite literal initialization is rejected. Already-typed lossy conversions still require explicit rounding operations.

## Compiler diagnostics

Compiler errors must explain what went wrong in plain language, highlight the relevant source ranges, and offer repair guidance when supported by evidence. Related locations should explain relationships such as an expected type's origin, an earlier move, a conflicting borrow, or a generic constraint. Rust-quality diagnostics are a core user requirement added after Q80.

The [diagnostics contract](language-spec-draft.md#compiler-diagnostics) proposes structured terminal/tool output, source provenance through generated code, conservative fix suggestions, and checks for diagnostic quality and compile-time cost. Each language feature must include diagnostic fixtures as it is implemented.

## Async and threads

Explicit async/await works with application-selected executors. Parallel CPU work is a separate awaitable facility. Task storage is caller/scope-owned or explicitly allocated; started tasks stay at stable addresses until completion.

Cancellation is cooperative and acknowledged at documented operations or explicit checks. Awaiting foreign work does not make it safe to abandon. Completion precedes reclamation of task storage and borrowed memory. Async shutdown is explicit; ordinary defer does not suspend. Necessary shutdown may explicitly shield ambient cancellation without erasing pending requests or promising a deadline.

The compiler derives transfer/shared-access permissions from members and ownership; executors check them. Local-only tasks remain valid. Low-level synchronization abstractions can supply unsafe contracts.

Public async functions may declare cross-thread portability guarantees, rejecting body changes that violate them. Inferred permissions remain dependencies when no promise is declared. An explicitly awaited standard-library scoped-task helper completes its tasks before returning, including after early errors; unrelated scope exits do not implicitly suspend.

## Modules, C interoperability, and compilation

A directory forms a multi-file module; subdirectories form separate modules. Declarations default to module visibility, with explicit public and file-private access. Exporting a type need not expose its fields. Files within a module may refer mutually; import cycles across modules/packages are initially rejected. A versioned package contains one or more modules.

C is the foreign boundary; C++ uses wrappers that translate exceptions and establish ownership/safety contracts. Native layouts are compiler-controlled, with explicit C-compatible, alignment, and packed-storage facilities where required. No cross-version native ABI stability is promised initially.

The first implementation emits a conservative C11/C17-based subset. GCC/Clang and vendor compilers establish optimized and embedded support; TinyCC is optional on validated targets. C23 is not required. Semantic analysis remains independent of the backend.

Initially emit separate C/object units per source file and additional artifacts for equivalent generic specializations coordinated across the build. Persist checked compiler data, generated C, and objects; reuse depends on actual semantic inputs, toolchains, targets, and options. Imported ordinary bodies are not caller dependencies unless explicitly inlined or otherwise observed by comptime/specialization.

Caller-observed layouts and async frame requirements are dependencies, including relevant lifetime/thread-safety contracts. Rechecking a safety contract and rebuilding machine code are distinct activities. Generic cache identity must preserve selected implementations and defining lookup/privacy context.

Build configuration uses a declarative TOML manifest for packages, dependencies, targets, and profiles, with optional language-written steps declaring tools, inputs, and outputs. A build-explanation mode identifies why checking, C generation, object compilation, or linking ran.

Cacheable build steps require controlled execution and tracked file/tool/environment inputs. Uncontrolled host steps explicitly opt out of step caching; identical resulting files may still preserve downstream reuse. Target support reports distinguish code generation, executable validation, and device validation for each ABI/toolchain combination, with capabilities reported individually.

Initially distribute source packages and pin dependencies in a lockfile. Resolved versions have distinct identities; ordinary source edits change fingerprints without changing logical identities. Produce executables and static/shared libraries, with C-compatible external shared-library interfaces initially. Generic artifact reuse does not promise one physical specialization or shared generic global state across every linked image.

## Performance targets and remaining work

The provisional optimized-iteration target is under two seconds from a private implementation edit to launch, including a restarted compiler with warm persistent caches and linking, with a provisional 5% runtime-performance budget against maximum shipping optimization. The initial reference is a Windows reference workstation (i7-11700K, 8 cores/16 threads, about 32 GiB RAM), with a fixed corpus around 100,000 source lines across 1,000 files. Clean builds, public-layout/interface edits, generics, and async-contract edits need separate measurements. Corpus content, clean-build budgets, disk/toolchain details, and expansion counts remain open, and no target has been demonstrated. See [Core Value 3](../core-values.md#3-fast-sound-incremental-compilation).

The 0.1 review package proposes concrete syntax, ownership/task/arena APIs, build configuration, and conformance cases. It still needs shared-understanding review and later implementation validation. The core consistency cases include early-error task completion, resource-owning arena values, derived async safety changes, specialization identity, and numeric edges under optimization. No compiler implementation is authorized by the interview alone.
