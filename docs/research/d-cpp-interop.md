# D C++ interoperability: ABI integration and its tradeoffs

Reviewed 2026-09-15. Documentation was checked against DMD source at [`16edbd7175e2049408a23d94606e8b483cbfb10e`](https://github.com/dlang/dmd/commit/16edbd7175e2049408a23d94606e8b483cbfb10e). This is source inspection, not a compiler build, test execution, or benchmark. Recommendations below are analysis for our language, not accepted policy changes.

## Summary

D demonstrates that useful C++ interoperability does not require embedding a C++ parser into every language compilation. Its core technique is to make native D object code obey selected C++ ABI rules. That is materially different from generating C++ source and asking a C++ compiler to implement those rules. However, declarations, layouts, lifetime operations, and template instantiations still require deliberate coordination.

For our C-output design, the most useful lesson is the separation between a compact typed foreign interface and independently compiled C++ implementation. Copying D's native ABI machinery would be a larger, less portable commitment than generating separate C-compatible bridges.

## 1. Mechanism and supported boundary

`extern(C++)` applies C++ linkage to declarations written in D. D matches mangling, calling conventions and supported virtual layouts; it does not adopt C++ overload resolution. Nonvirtual value types normally map to D structs, polymorphic types to classes. Multiple inheritance is restricted: only one base may carry fields. Bound C++ template specializations must be supplied in linked C++ objects or libraries. Thus a declaration such as a generic foreign function is not an instruction for D to compile arbitrary C++ template bodies. [D interoperability specification](https://dlang.org/spec/cpp_interface.html)

The source makes the mechanism concrete. DMD contains its own [Itanium-family mangler](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/src/dmd/mangle/cpp.d) and [Microsoft/Digital Mars mangler](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/src/dmd/mangle/cppwin.d). These consume D compiler declarations and types. C++ name compatibility is compiler implementation work, not a translation through C wrapper names.

ImportC is separate: it embeds C compilation, and its documentation explicitly excludes C++. It describes `dpp`, an external libclang-based declaration translator, as another route. Consequently, automatic header translation can be layered over D's ABI support, but is not what `extern(C++)` itself means. [ImportC documentation](https://dlang.org/spec/importc.html#import-cpp)

## 2. Important discrepancy between documentation and implementation

The interoperability page still broadly says that C++ constructors/destructors cannot be called directly and that C++ exceptions cannot be caught in D. Those blanket statements are not an accurate description of all current implementation capabilities. The same page even contains a constructor-binding example. Its lifetime and exception sections should therefore not be treated as a complete implementation matrix. [Specification](https://dlang.org/spec/cpp_interface.html#lifetime-management)

Pinned source provides narrower, more useful evidence:

- [`cppa.d`](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/runnable_cxx/cppa.d#L1308-L1425) declares foreign constructors and destructors, uses scope allocation, and contains platform-specific constructor workarounds. Corresponding implementations live in [`cppb.cpp`](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/runnable_cxx/extra-files/cppb.cpp).
- [`cpp_dtor.d`](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/runnable_cxx/cpp_dtor.d) and its [C++ partner](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/runnable_cxx/extra-files/cpp_dtor.cpp) check virtual destruction of D-defined C++-linkage objects. The C++ side explicitly destroys without freeing D-allocated storage.
- The [exception tests](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/runnable_cxx/cppa.d#L946-L1038) exercise catching `std::exception`, derived exceptions and D RAII cleanup under C++ unwinding on Linux x86-64. This is not evidence of uniform target support.
- Negative tests reject [catching C++ objects in `@safe`](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/fail_compilation/cppeh1.d) and [mixing D and C++ catches in one try/catch](https://github.com/dlang/dmd/blob/16edbd7175e2049408a23d94606e8b483cbfb10e/compiler/test/fail_compilation/cppeh2.d).

These tests establish intended, implemented cases at this revision; they were not executed during this review. They justify rejecting simplistic “D cannot do destructors/exceptions” comparisons while retaining target-specific qualification.

## 3. Safety is a reviewed interface contract

D's `@safe` checks function bodies; `@trusted` exposes a safe interface while assigning its manual verification to the author; `@system` denotes unchecked code. The function specification recommends treating foreign C/C++ implementations conservatively as `@system`. It also supports `scope` to restrict escape and `return scope` to associate escaping indirections with a return value. These annotations do not establish the truth of an external implementation. [Function safety and parameter contracts](https://dlang.org/spec/function.html#function-safety)

This pattern fits our ownership model in principle. A raw foreign binding can require an unsafe call; a reviewed wrapper can establish a usable safe contract. The wrapper must account for more than pointer validity:

- Is an argument retained, consumed, or merely borrowed for the call?
- What owner keeps a returned reference alive, and which operations invalidate it?
- Can callbacks reenter and mutate the same object while a borrow is outstanding?
- Can another thread or foreign alias mutate the object?
- Which operation destroys the object, and which allocator releases its storage?
- What happens to ownership on every failure path?

These are proposed review obligations, not claims that D checks all of them. An unsafe block authorizes the programmer to meet such obligations; it cannot make an invalid lifetime or incompatible deallocation valid.

D's memory allocation domains differ: ordinary D `new` and C++ allocation cannot be freely mixed. Its const system also differs from C++ const, and C++ RTTI is not interchangeable with D RTTI. [Interop specification](https://dlang.org/spec/cpp_interface.html#memory-allocation)

For our language, keep foreign destruction explicit through `defer`, and store the necessary destructor/deallocator capability with an owning wrapper. Treat borrowed C++ references as raw until an audited contract permits checked references. A C++ `const` method alone should not establish thread safety, deep immutability or absence of invalidation. Nontrivial C++ values should initially stay opaque: moving their address-bearing handle is simpler than claiming that relocating their bytes performs a valid C++ move.

## 4. Compilation and persistent recompilation

DMD documents separate module compilation, dependency reporting, and `.di` interface files containing only import-relevant information. It prefers `.di` over source when resolving imports. It also documents compiling multiple modules together as a way to reduce build overhead. These are useful mechanisms, but not proof of a persistent semantic cache or a numerical incremental-build advantage. [DMD build and interface documentation](https://dlang.org/dmd-windows.html#interface-files)

The following consequences are architectural inferences:

1. **A stable prebuilt C++ library plus compact bindings can make ordinary native-language edits cheap.** The application can reuse the C++ objects and avoid parsing its headers during that edit.
2. **Declaration generation must itself be cached.** Running a header translator every build would add frontend work that the core ABI route avoids.
3. **Template materialization remains real work.** A newly needed C++ specialization requires C++ compilation somewhere. Relocating that work into a producer library does not remove it.
4. **Correct invalidation still matters.** Separately written declarations do not automatically detect an upstream ABI change. A build that accidentally reuses incompatible bindings is incorrect, even if it is fast.

For our compiler, separate three fingerprints: imported safety/type contracts, bridge implementation, and compiled bridge object. A foreign implementation change may rebuild and relink the bridge while leaving users' checked bodies unchanged. A lifetime or thread-permission change must recheck affected users even if no machine code changes. Keep generated declarations stable, avoid root-wide bridge files, and include the actual target, toolchain, transitive headers, macro configuration and ABI options in foreign artifact keys.

## 5. Recommendation and experiment

Use D as evidence that a narrow declaration boundary and separately compiled foreign code can provide ergonomic calls without continuous C++ frontend work. For the current backend, generate C++ bridge objects with C-compatible entry points. Let the C++ compiler handle templates, lifetime operations and platform ABI details inside those objects. This preserves the existing C backend and explicit memory policy.

Direct C++ symbol calls from generated portable C are not a general substitute: C cannot express the full C++ ABI. Platform-specific assembler-name escapes cover only part of the problem. A future native backend could implement a D-like subset, but it would assume responsibility for layout, call lowering, mangling, special members and platform testing.

Before adopting broader integration, benchmark one real library with a prebuilt ordinary API and a template-heavy API. Measure cold builds, restarted warm no-op builds, private application edits, bridge implementation edits, new specializations, and header/ABI changes separately. Record frontend work, compiled objects and relinking as well as elapsed time. Reject hidden whole-project recompilation. No inspected D source establishes that our compile-time budgets would automatically be met; the architecture makes protecting ordinary edits feasible, and the experiment must establish the actual cost.
