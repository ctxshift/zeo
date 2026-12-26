# Kairo C++ interoperability: source review

Reviewed 2026-09-15. Main revision: [`6d64f22821ba22958645a35a112de1cdb139bc04`](https://github.com/kairolang/kairo/commit/6d64f22821ba22958645a35a112de1cdb139bc04). Bootstrap archive inspected separately at [`6412a5d1fbb06c4fe76db4df1afd05605c901b6b`](https://github.com/kairolang/kairo/commit/6412a5d1fbb06c4fe76db4df1afd05605c901b6b). This is static source inspection; no downloaded compiler, build script, or test was executed. Existing language decisions are unchanged.

## Conclusion

The central technique is to reuse a C++ compiler. The bootstrap compiler produces C++ source. The developing self-hosted compiler imports C++ declarations through Clang and emits an in-memory C++ token stream into Clang, which produces native object code. This avoids independently implementing every platform's C++ calling conventions and object layout. It does not eliminate C++ semantic, ownership, toolchain, or build-cost constraints. [Bootstrap build guide](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/BUILD.md), [token injection implementation](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/CodegenAction.k)

## Bootstrap compiler: compile generated C++

The project distinguishes the shipping C++-written Stage 0 compiler from the self-hosted Stage 1 compiler under development. Its architecture document describes Stage 0 as combining a program and imports into one C++ file, with semantic checking delegated to the C++ compiler. That document contains stale Stage 1 status statements, so its status claims should not be accepted without checking code. [Compiler architecture](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/README.txt)

The archived Stage 0 code substantiates the source-emission mechanism: `to_CXIR()` recursively concatenates imported output, `CXXCompileAction::init()` writes it to a generated `.cxx` file, and `compile_CXIR()` invokes an external C++ compiler. The driver also supports additional compilation actions, so “one file” describes the root's recursively emitted import closure, not a prohibition on all other translation units. [Recursive emission](https://github.com/kairolang/kairo/blob/6412a5d1fbb06c4fe76db4df1afd05605c901b6b/source/generator/include/CX-IR/CXIR.hh#L367-L450), [source-file creation](https://github.com/kairolang/kairo/blob/6412a5d1fbb06c4fe76db4df1afd05605c901b6b/source/controller/source/core/compile_action.cc), [C++ compiler invocation](https://github.com/kairolang/kairo/blob/6412a5d1fbb06c4fe76db4df1afd05605c901b6b/source/controller/source/core/compile_cxir.cc)

This makes C++ interoperability much easier: generated declarations and calls participate in the C++ compiler's ordinary type system, template instantiation and ABI implementation. It also means this bootstrap architecture is not evidence of the persistent per-module compilation performance sought by our design.

## Stage 1: import declarations, then inject C++ tokens

The observed implementation has four relevant pieces:

1. **Parse headers using embedded Clang.** `HeaderSet` groups ordered imported headers, builds a live Clang AST and an in-memory precompiled header (PCH), and retains Clang semantic-analysis state while imports are checked. This is Clang's C++ library API, substantially broader than merely reading names with the stable `libclang` C API. [HeaderSet](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Interop/Clang/HeaderSet.k)
2. **Translate foreign declarations into language-visible declarations.** `DeclImport` first declares names, then fills types, fields, bases, layout and linkage facts. The frontend can therefore resolve imported members. [DeclImport](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Sema/Foreign/DeclImport.k)
3. **Ask Clang to instantiate imported C++ class templates.** `ForeignInstantiate` completes a specialization through Clang and imports its members; it deliberately avoids reimplementing dependent typedefs, SFINAE and partial-specialization selection. Member bodies can remain pending until code generation. [ForeignInstantiate](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Sema/Foreign/ForeignInstantiate.k)
4. **Emit C++ tokens directly into Clang.** `KairoEmitAction` is a Clang `EmitObjAction`; the token sink calls `EnterTokenStream`. Source locations map tokens back to original language files for diagnostics. This avoids writing and lexing intermediate C++ text, but Clang still consumes the generated C++ constructs. [CodegenAction](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/CodegenAction.k), [TokenSink](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/TokenSink.k#L497-L513)

The backend reuses a header PCH, but explicitly documents a limit: only the main header set becomes the implicit PCH; other sets' headers are included textually and reparsed. The reviewed implementation demonstrates within-build reuse, not measured persistent caching across compiler restarts. [Backend](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/Backend.k#L155-L196)

## Claims versus current evidence

The public interop specification advertises bidirectional functions, classes, templates, concepts and coroutines. It describes `kcc` accepting `#include "file.k"`, generated C++ headers and objects, C++ exception catching, and platform C++ ABI compatibility. It excludes C++ named modules and throwing native Kairo exceptions into C++. These are the advertised interface, not an independently validated support matrix. [Interop specification](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Spec/Docs/c-c%2B%2B.md)

Concrete limits at the reviewed revision:

- `Compiler/Driver/Kcc.k` is empty and `EmitCXXHeader.k` contains only a file header. The documented integrated reverse-direction workflow therefore is not established by these driver files. Prototype code elsewhere does not establish a completed shipping workflow. [Kcc](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Driver/Kcc.k), [header emitter](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/EmitCXXHeader.k)
- Foreign-template argument export explicitly cannot yet represent native Kairo records in the header AST: `std::vector<KairoStruct>` is a TODO. A committed semantic test records fallback behavior for this limitation. [TypeExport](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Sema/Foreign/TypeExport.k#L11-L22), [native-argument test](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Tests/Sema/FFI/native_arg.k)
- The declaration importer explicitly skips several features, including deduction guides, variable templates, bit-field widths and non-type template arguments. The emitter rejects unsupported declaration, statement and expression kinds; generic arguments in type position still have a milestone restriction. [DeclImport limitations](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Sema/Foreign/DeclImport.k#L22-L26), [emitter](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/Emit/EmitIR.k)

The README explicitly calls the compiler unsuitable for production. Treat Kairo as an informative implementation study and evolving prototype, not proof that arbitrary C++ libraries already work seamlessly. [Project status](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/README.md)

## Ownership, exceptions and ABI caveats

The interop specification explicitly hands pointer lifetime and aliasing responsibility to the caller at foreign boundaries and warns that custom-allocator memory cannot simply be released with C++ `delete`. ABI-compatible machine code does not infer these contracts. Similarly, the advertised ability to catch C++ exceptions requires an exception/unwinding model; it cannot be assumed compatible with our explicit cleanup and non-unwinding panic rules. We did not execute exception or ownership tests. [Pointer and exception contract](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Spec/Docs/c-c%2B%2B.md)

Platform-ABI support also does not mean arbitrary compiler versions, standard-library implementations or build configurations can be mixed. Kairo's own build guide requires Clang plus libc++ and rejects libstdc++ for the documented Stage 0 build. Any adoption needs a tested target/compiler/standard-library configuration rather than a blanket compatibility claim. [Build requirements](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/BUILD.md#L17-L26)

## Comparison with other approaches

These are primary-source comparisons, not performance rankings.

| Language/tool | Mechanism | Relevant limit or lesson |
| --- | --- | --- |
| Nim | Its C++ backend emits C++ calls using declared `importcpp` mappings; imported generic objects map to C++ templates. | A source-generation approach already exists; selecting C++ output delegates backend work to a C++ compiler. [Manual](https://nim-lang.org/docs/manual.html#importcpp-pragma) |
| Swift | Imports C++ headers as Clang modules and exposes selected Swift APIs through generated C++ interfaces. | Broad interoperability still has an explicit support matrix: templates, rvalue references and exception handling have restrictions. [Guide](https://www.swift.org/documentation/cxx-interop/), [status](https://www.swift.org/documentation/cxx-interop/status/) |
| D | Matches C++ name mangling, calling conventions and selected class/vtable layout through `extern(C++)` declarations. | Direct binary interop requires compiler/platform-specific ABI work; it does not imply complete C++ language integration. [Specification](https://dlang.org/spec/cpp_interface.html) |
| Rust CXX | Generates both sides of an explicitly described, checked boundary, including supported foreign types and method calls. | Binding generation can provide ergonomic APIs without making the host compiler implement C++. Fallible bindings can catch C++ exceptions and return errors. Opaque vectors remain behind references or owning pointers. [Overview](https://cxx.rs/), [errors](https://cxx.rs/binding/result.html), [vectors](https://cxx.rs/binding/cxxvector.html) |
| Rust Crubit | Generates bidirectional C++/Rust bindings. | Another example of making the binding tool responsible for the boundary. Supported features must be checked separately. [Repository](https://github.com/google/crubit) |
| Carbon | Designs C++ header importing around a C++ frontend such as Clang. | A relevant direct-integration design reference; this proposal alone is not proof of implemented feature coverage. [Proposal](https://docs.carbon-lang.dev/proposals/p006358-c-interop-api-importing-and-semantics.html) |

## Fit for our language

**Assessment and recommendation, not a new accepted decision:** provide convenient generated C++ bridges first. The current [C++ boundary decision](../adrs/0003-c-boundary-for-cpp.md) already permits wrapper tooling. The [initial C backend](../adrs/0012-c-output-first.md) need not change.

A possible build arrangement is:

```text
language source -> checked bindings -> ordinary generated C -> objects
                                          calls C ABI
selected C++ APIs -> generated bridge.cpp + declarations -> bridge objects
                                      all objects -> linker
```

An optional host tool can use Clang to discover selected C++ APIs, with explicit contract declarations where headers do not establish ownership, lifetimes, failure or thread behavior. Generate stable native-language declarations, C-compatible signatures and separate C++ bridge units. C++ compilers handle overload selection, template instantiation and native calling conventions on that side. Our compiler does not need to be implemented in C++ to use such a helper.

The user-facing API can expose methods on an opaque foreign type even though the implementation calls generated functions. This does not require adding native classes or inheritance. Start with selected functions, opaque objects, methods, constructors/destructors, supported plain-data records and explicit template specializations. Treat inheritance adapters, arbitrary template combinations and cross-language coroutine integration as separate extensions.

### Contracts that must remain explicit

- **Cleanup and storage:** an explicit destroy/release operation, normally called with `defer`, invokes the correct C++ destructor and deallocator. C++ RAII can operate inside the bridge without introducing implicit native-language destructors. Opaque handles avoid assuming that nontrivial C++ objects can move by copying bytes. Caller-provided storage is possible only with validated size, alignment and lifetime rules; imported APIs may themselves allocate.
- **Safety:** importing a declaration does not prove it safe. A returned pointer may be borrowed or owned, a method may retain an argument, and mutation may invalidate a view. Binding contracts must express these facts; ambiguous APIs remain unsafe or require reviewed adapters.
- **Errors:** C++ exceptions must be caught and translated before crossing the C boundary. Exception-free targets require compatible APIs or a documented failure policy. Our typed errors, non-unwinding panic and cooperative async rules remain unchanged.
- **Binary compatibility:** compile bridges using the library's supported compiler, target ABI, standard library and flags. A C-facing bridge does not make arbitrary C++ binaries mutually compatible.
- **Diagnostics:** retain both the user binding location and C++ declaration/instantiation context. Explain an unsupported binding before dumping generated C++ errors where possible. Clang diagnostics help, but cannot supply our ownership contract automatically.

### Build and runtime consequences

Use one independently cached bridge unit per binding module or suitable specialization group. Cache API extraction, generated declarations, bridge sources and objects separately. Fingerprint transitive headers, ordered includes, macros, include paths, compiler/version, target ABI, flags and selected specializations. Avoid feeding C++ implementation headers into every ordinary generated C unit.

A private native-language body edit should leave unchanged bridge objects reusable. Header/template changes can legitimately rebuild bridge units; only changes to observed binding contracts should force native consumers to recheck. Precompiled headers can reduce parsing work but do not replace persistent object caching or dependency correctness.

The bridge need not serialize values, copy buffers or allocate merely to make a call. An extra function call may remain without cross-boundary inlining; shipping LTO may remove it, subject to compatible toolchains. Neither zero overhead nor our iteration target is established without measurement. Imported library allocations and work are separate costs.

This arrangement keeps C++ tools optional for users who need C++ libraries. The freestanding core can retain C-only vendor toolchains and no mandatory C++ runtime.

### Next evidence worth collecting

Before expanding the accepted scope, prototype one real C++ library boundary: construction/destruction, a borrowed view, an overloaded method, one explicit template specialization and a failing call. Measure cold compilation, warm private edits, header changes and per-call runtime; inspect diagnostics and unsafe contracts. Broader direct Clang integration should be justified by APIs this approach cannot serve adequately.

No compiler implementation, Kairo build, runtime benchmark, supported-device claim or language-policy change was made in this research.
