# C backends and Clang interoperability: established mechanisms for Zeo

Reviewed 2026-09-16. This is primary-source inspection, not a build or benchmark of the compared compilers. Recommendations are experiments for Zeo, not adopted language policy or measured speedups. Kairo means [kairolang/kairo](https://github.com/kairolang/kairo), as identified by the user. The separate [D C++ interoperability note](d-cpp-interop.md) covers ABI and ownership details.

## Recommendation

Keep the existing C backend while improving the work it schedules. The most immediately applicable precedents are Nim's independent native compilation jobs and content-stable generated files, MSVC's existing multi-file scheduler, and Clang's precompiled headers. Clang integration for importing foreign declarations is a separate decision from using Clang to compile generated code.

Prioritize eliminating unnecessary writes and native jobs, then parallelize genuinely independent cold-build work. Measure repeated header parsing before adding a precompiled-header cache. Investigate cross-unit optimization separately when iteration runtime misses its shipping comparison. An embedded Clang backend is a larger experiment; these sources do not establish that it is necessary to meet Zeo's targets.

## What the languages actually do

### D: its own C frontend versus a Clang-based binding generator

D's ImportC is a C compiler embedded in the D implementation. It accepts C definitions and emits native objects through that implementation; it is not D-to-C generation or an embedded Clang parser. It delegates preprocessing to an associated C toolchain and does not implement C++. BetterC is instead a subset of D with reduced runtime dependencies. [ImportC specification](https://dlang.org/spec/importc.html)

`dpp` is a separate tool: it parses included headers using libclang, translates declarations into D, preprocesses macro uses, and invokes a D compiler. Its README explicitly qualifies C++ support and recommends concentrating includes in one translated module. This provides a useful architectural separation between header ingestion and ordinary application compilation; it does not establish reliable automatic translation of arbitrary C++ libraries. [dpp implementation overview](https://github.com/atilaneves/dpp#details)

**Implication for Zeo:** cache imported declarations and separately compiled bridges. Do not build another C/C++ parser, and do not assume importing headers requires replacing the C backend.

### Nim: generated units, unchanged-output detection, parallel native jobs

Nim exposes C/C++ backends, a generated-artifact directory, and `--parallelBuild` with an explicit worker count or CPU detection. Its documented experimental frontend incremental option is distinct from reuse of generated C objects. [Compiler guide](https://nim-lang.org/docs/nimc.html)

At [Nim revision `8f1a8f6`](https://github.com/nim-lang/Nim/commit/8f1a8f6342642933c07be49b7250364cb8184ab6), `shouldRecompile` compares generated module text with the existing C file. Matching text avoids rewriting; an existing newer object can then be reused. `registerModuleCode` marks that unit cached. This is a concrete precedent for preserving unchanged outputs, not proof that Nim's timestamp condition satisfies Zeo's stronger content-validation requirements. [C generation source](https://github.com/nim-lang/Nim/blob/8f1a8f6342642933c07be49b7250364cb8184ab6/compiler/cgen.nim#L3058-L3125)

The native driver skips cached units, collects remaining compile commands, and executes them with a bounded `execProcesses` call before linking. It also switches oversized link commands to response files. Its build-instruction JSON records commands, dependencies, and compiler identity for particular reuse paths, but the inspected writer still writes that JSON unconditionally: copying Nim wholesale would not eliminate Zeo's metadata overhead. [Native driver and cache source](https://github.com/nim-lang/Nim/blob/8f1a8f6342642933c07be49b7250364cb8184ab6/compiler/extccomp.nim#L878-L1143)

For interop, `importc` supplies foreign declarations; `importcpp` emits C++ call syntax and requires the C++ backend. Header and expression annotations let the native C++ compiler implement the call rather than requiring Nim to recreate its complete frontend. [Foreign interfaces and `importcpp`](https://nim-lang.org/docs/manual.html#importcpp-pragma)

**Implication for Zeo:** maintain object-level reuse and compile only dirty units. Schedule those independently, while leaving cache publication and final linking behind a successful-completion barrier. Compare bytes before replacing deterministic generated artifacts.

### Kairo: in-process Clang, token injection, and header AST reuse

The inspected [Kairo revision `6d64f22`](https://github.com/kairolang/kairo/commit/6d64f22821ba22958645a35a112de1cdb139bc04) contains a developing compiler written in Kairo. The project distinguishes a functional but incomplete Stage 0 from Stage 1 development and warns that it is not production-ready. These findings describe that source revision, not verified behavior of a released compiler. [Project status](https://github.com/kairolang/kairo/tree/6d64f22821ba22958645a35a112de1cdb139bc04#current-status)

Its code generator fills a Clang token stream and injects it into a live preprocessor, then uses `clang::EmitObjAction`. Clang still parses and semantically processes the generated C++ tokens; this avoids the generated-text/lexing path, not every frontend pass. [Codegen action](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/CodegenAction.k)

Header import builds a live Clang AST and an in-memory precompiled header (PCH) per ordered header set. The work is queued with its own `CompilerInstance`; foreign declaration indexing consumes the AST. This cache belongs to one build, so it is not evidence of persisted reuse across restarted compiler processes. [Header sets](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Interop/Clang/HeaderSet.k), [foreign declaration index](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Sema/Foreign/HeaderIndex.k)

Codegen mounts those PCH bytes in a virtual filesystem and loads the main header set as the implicit PCH. Additional sets are included textually because a translation unit accepts one prefix PCH. [Codegen backend](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Codegen/Backend.k)

One shared backend instance retains file/source/target state across codegen actions. The source explicitly confines parsing/codegen to the driver thread and says future parallel units require an instance per worker. Preprocessor and semantic state are recreated per action. Embedding Clang therefore does not automatically make backend work parallel or eliminate repeated semantics. [Clang backend](https://github.com/kairolang/kairo/blob/6d64f22821ba22958645a35a112de1cdb139bc04/Compiler/Interop/Clang/ClangBackend.k)

**Implication for Zeo:** reuse parsed headers when that work matters; preserve source locations across the boundary. An in-process backend could amortize initialization, but adds compiler-library integration and version coupling. A PCH experiment with the current external driver tests part of that benefit first.

### Zig and Cython: distinguish translation caches from object caches

Zig 0.15.2 documents shared C translation machinery for `@cImport` and `translate-c`, including cached translated output and a dependency file. Reuse depends on the source, target, and C flags. This is evidence for treating foreign-header translation as its own cached operation, not an argument for adding Zig back to Zeo's dependencies. [Versioned C translation documentation](https://ziglang.org/documentation/0.15.2/#C-Translation-Caching)

Cython's optional cache stores generated C/C++, not native objects; its docs recommend a separate compiler cache for the latter. It can also extract common generated utilities into a shared module, with matching compiler version and macro settings. These are useful precedents for independent artifact layers and avoiding repeated runtime implementation, though Python extension behavior is not Zeo's runtime model. [Cython compilation and shared utilities](https://cython.readthedocs.io/en/stable/src/userguide/source_files_and_compilation.html)

## Existing native-toolchain features to try first

| Problem | Established mechanism | Zeo experiment and constraint |
| --- | --- | --- |
| Many independent C compilations | MSVC `/MPN`; Nim's bounded process scheduling | For real MSVC, group dirty sources sharing options into one response-file command with unique object names and a common output directory. Keep driver detection separate from MSVC-compatible flag syntax; do not assume `clang-cl` implements `/MP`. Use bounded external jobs for drivers without an equivalent facility. |
| Repeated runtime/header parsing | A prefix PCH, built once and consumed by many units | Key by compiler, target, language/options/macros, and actual header dependencies. Measure PCH creation, validation, loading, and total private-edit latency. |
| Unchanged files rewritten | Content comparison before artifact replacement | Preserve successful validation and atomic publication; skip only identical bytes. Count bytes/files written as well as compiled objects. |
| Runtime loss across separately compiled units | Existing cross-unit optimizers | First confirm the hot-call or optimization boundary from generated code/profiles. Compare incremental LTCG or cached ThinLTO before designing a custom cross-module optimizer. |

MSVC `/MP` bounds workers and distributes pending files, but does not parallelize linking or link-time code generation. `/Yc` PCH production and `/showIncludes` are incompatible, so create a PCH separately and avoid quietly disabling the scheduler. Multiple inputs must never race on one object output. These are explicit native-driver constraints, not a claim of a particular speedup. [MSVC `/MP`](https://learn.microsoft.com/en-us/cpp/build/reference/mp-build-with-multiple-processes?view=msvc-170)

Clang PCH files serialize compiler state and load AST data lazily. Its documentation also explains the single-prefix-PCH restriction and how modules generalize it. Reusing a PCH still leaves generated function bodies to parse and optimize. Moving large cold runtime bodies into a reusable object is another experiment, but tiny hot helpers may need local inline definitions; measure both compilation and runtime effects. [Clang PCH internals](https://clang.llvm.org/docs/PCHInternals.html)

MSVC `/LTCG:INCREMENTAL` limits reoptimization to affected files and differs from `/INCREMENTAL` linking; `/LTCG` is incompatible with the latter. Clang ThinLTO supports cross-module optimization with parallel backends and a linker-enabled cache, including COFF `lld-link`. Their caches and input formats are toolchain-specific. Neither feature promises that a given Zeo edit remains under two seconds. [MSVC LTCG](https://learn.microsoft.com/en-us/cpp/build/reference/ltcg-link-time-code-generation?view=msvc-170), [Clang ThinLTO](https://clang.llvm.org/docs/ThinLTO.html)

## Verification before adopting a change

Use the unchanged frozen corpus and correctness oracles. Keep native environment setup and the Rust compiler build outside measured Zeo invocations. Report cold, restarted no-op, private edit, public-interface edit, header/macro edit, and runtime results separately. Preserve the existing private-edit and runtime acceptance targets; do not redefine success around a faster subset.

For scheduling, test one failed native job, many long/Unicode paths, object-name collisions, and deterministic link input order. For PCH or imported-declaration caches, test transitive header edits, macro/target changes, and same-size content replacement. For cross-unit optimization, record the extra invalidated objects or optimizer-cache entries alongside runtime gains.

No compared compiler was built or timed for this note. Source inspection establishes mechanisms and limitations, not relative compiler speed. Recommendations beyond cited behavior are explicitly proposed experiments for Zeo.
