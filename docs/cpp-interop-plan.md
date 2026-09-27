# Direct C++ interoperability plan

Status: implementation plan. This develops the [C++ interop research](research/cpp-interop-design-comparison.md) and [C++ binding ADR](adr/0036-cached-cpp-bindings-with-explicit-contracts.md). It extends the accepted [C boundary](adr/0003-c-boundary-for-cpp.md) with optional automatic tooling.

## Developer experience

A package records C++ build settings in its manifest; Zeo source selects headers and fully qualified declarations near their uses. Zeo discovers signatures, overloads, methods, constructors, and explicitly requested template specializations from those headers. The package author does **not** repeat C++ signatures in Zeo or write an `extern "C"` wrapper. The import names a generated Zeo module; calls use normal Zeo method syntax. The exact manifest and import spellings below are illustrative:

```toml
[cpp]
include-dirs = ["src/native"]
language-standard = "c++17"
sources = ["src/native/math.cpp"]
```

`include-dirs` are ordered, package-relative paths. Quoted headers are searched beside the Zeo source first, then in those directories. The language standard defaults to C++17; the host importer accepts C++17, C++20, and C++23. A C++ import in a WASI component is rejected.
`sources` lists package-owned `.cpp`, `.cc`, or `.cxx` implementation files under the source root. It may be omitted when the imported implementation comes from a header or a linked native library.

```text
cpp import math from "math.hpp" {
    demo::Accumulator;
    demo::make_accumulator;
    std::vector<int32_t> as IntVector;
}

fn example() -> Result<i32, math.Error> {
    let accumulator = unsafe { try math.Accumulator.new(4) };
    defer math.Accumulator.release(move accumulator);
    return unsafe { try accumulator.add(3) };
}
```

The import grammar is `cpp import ALIAS from "HEADER" { CXX-NAME [as ZEO-NAME]; ... }`. A C++ name identifies a declaration or concrete specialization, never a duplicated signature. Paths resolve through the selected package's declared include directories. Imports generate package-local modules, so other packages consume them only through the binding package's public Zeo API. An import alias must not shadow an existing module. The example conveys the intended call shape and explicit release; the checker's existing method and `try` syntax remain authoritative. The generated raw API is unsafe. A binding package can publish a safe Zeo API after its author reviews and encodes ownership, lifetime, invalidation, thread, and failure contracts. Importing a header alone never certifies safety.

## First supported slice

- Host targets on Windows x64 and Linux x64. C++ tooling is activated only when an import is used. Ordinary C-only and freestanding/WASI projects keep their existing path.
- Select named free functions and opaque classes. Import public constructors, destructors, nonvirtual instance methods, and static methods selected from those classes. Resolve overloads with Clang at import time; report ambiguity at the selection site. Expose distinct names or aliases only when Zeo cannot represent the overload set cleanly.
- Instantiate only explicitly requested template specializations. No arbitrary C++ expressions or open C++ templates inside ordinary Zeo code.
- Pass C-compatible scalars and validated trivial value types directly. Keep nontrivial objects opaque at stable addresses. Use a generated owning handle and an explicit release operation that invokes the matching C++ destructor/deallocator. Do not assume bytewise relocation equals C++ move construction.
- Translate every C++ exception inside the generated adapter into an explicit result/error value. Calls that may throw return `Result<T, CppError>` automatically; validated `noexcept` operations return `T`. An escaping exception is never allowed to unwind through Zeo frames. Define how allocation failure and unknown exceptions are represented before implementation.
- The first `CppError` is an allocation-free tagged value: `AllocationFailure`, `StandardException`, or `UnknownException`. It does not retain a C++ exception object or implicitly allocate a message. A future bounded message-copy API can add diagnostics without altering the safe ownership rule.
- Initially leave inheritance, virtual dispatch, callbacks, C++ coroutines, arbitrary by-value class layout, implicit conversions, and inferred thread safety out of scope. A later slice needs an explicit contract and fixture for each.

## Build boundary

1. An optional host-side importer uses Clang's C++ frontend with the declared headers, ordered include paths, macros, language standard, target, and selected symbols. It publishes a compact checked Zeo interface with source provenance. Zeo's ordinary checker reads this interface; it does not parse C++ headers for every caller edit.
2. A generator emits C-compatible entry points in separate C++ adapter units. The C++ compiler handles overload resolution, template instantiation, layout, calling convention, construction/destruction, and exception handling inside those units. Generated Zeo declarations call these entry points through the existing C backend.
3. Adapter units are grouped by imported module or specialization. Native Zeo C units do not include implementation-heavy C++ headers. C++ libraries are linked with a compatible C++ driver/runtime; static libraries carry objects for the final consumer link.
4. Diagnostics point first to the Zeo import or call, then to the selected C++ declaration and relevant Clang error. Generated file paths are secondary evidence, not the sole location shown to users.

## Safety boundary

Raw imported calls require `unsafe`, even when the ABI matches. The importer can derive type shape and potential exception behavior from C++ declarations, but cannot infer pointer retention, alias invalidation, ownership transfer, callback lifetime, thread permissions, or all failure semantics. A reviewed binding layer must state those facts explicitly and use Zeo's existing ownership and borrowing checks for safe callers. A `const` method alone is not a shared-borrow or thread-safety guarantee. Unreviewed operations stay unsafe.

## Cache contract

Persist the imported declaration interface, contracts, specialization requests, generated adapter source, and native objects as separate artifacts. Fingerprint transitive headers, lookup results, ordered includes, macros, compiler/Clang versions, target ABI, standard library, flags, and safety-contract inputs. When foreign inputs change, rerun import; recheck Zeo callers only if the published interface or contract changes. A private Zeo body edit using unchanged bindings must invoke neither importer nor C++ compiler. Header edits and new specializations may require both.

## Delivery and verification

On Linux x64 or WSL, install the nightly Rust `rust-src` component once with
`rustup +nightly component add rust-src`, then run
`bash scripts/test-tsan-cpp-import.sh` from this repository. It instruments the
Rust importer concurrency fixture with ThreadSanitizer and uses a separate
temporary Cargo target directory. Set `LIBCLANG_PATH` when libclang is not in
`/usr/lib/llvm-14/lib`. TSan detects races in exercised, instrumented code; it
does not prove all races are absent or instrument the installed libclang binary.
Run ordinary concurrency tests on Windows, where TSan is unavailable.

1. Fix the source selection grammar and manifest build settings. Keep imported modules package-local, raw calls unsafe, and potentially throwing calls fallible. Validate toolchain compatibility before attempting C++ compilation.
2. Build one end-to-end vertical slice: selected header declaration to Clang-checked interface, independently compiled adapter, and direct Zeo call. Cover construction/release, an overload, an explicit specialization, and a thrown exception. Verify both hosts.
3. Add reviewed safe bindings and negative checks for invalid borrow/use after release, unsafe call outside `unsafe`, incompatible thread permission, and retention conflicting with a declared lifetime contract. Tests cannot prove that a foreign library's claims are true; binding authors remain responsible for that review.
4. Add persistent foreign artifact caching and invalidation tests for private Zeo edits, direct/transitive header edits, changed build settings, new specializations, and changed safety contracts with unchanged ABI.
5. Compare generated versus hand-written adapters for correctness, per-call cost, allocations, cold builds, restarted warm builds, diagnostics latency, and peak importer memory. Count Clang and C++ compiler launches; do not claim zero-cost runtime or fast warm edits without these measurements.
