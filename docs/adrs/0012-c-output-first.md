---
status: accepted
---

# Keep portable C11 output and a backend-neutral checked representation

## Context

Embedded targets and custom toolchains may have a C compiler and no LLVM
installation. Direct WebAssembly emission also needs Zeo's checked semantics
without passing through a native compiler. Tying those semantics to one
backend would make its representation and tool dependencies mandatory for
unrelated targets.

## Decision

Zeo owns its checked representation. Resolve language rules once, including
checked arithmetic, ownership and cleanup. Express target facts needed for
checking, such as pointer width, in Zeo terms. Each emitter chooses how to
implement those rules for its target. Direct Wasm emission can consume checked
functions without generating C.

Keep standalone C11 output available for inspection, independent compilation
and bootstrapping. Native builds compile that output with a compatible C
toolchain. Selecting Clang changes the C compiler. It does not select a
different Zeo emitter.

Keep backend-specific types, instructions, intrinsics and metadata inside
the relevant lowering and emission code. An optional LLVM IR emitter would
translate from Zeo's representation at that boundary. Neither the checker,
the C11 emitter nor direct Wasm emission may require LLVM for that translation.

Implement the compiler and runtime in Zeo wherever possible. Generated C11
is an output format. Keep handwritten C limited to operations required for
compatibility, features unavailable in Zeo, or performance targets a measured
Zeo implementation cannot meet. For example, a platform binding may need
native declarations while Zeo owns the search order and error handling.
Keep portable algorithms and policy on the Zeo side so other backends can
use them without adopting the C runtime.

Keep shared runtime sources independent of either compiler's implementation
tree. Both compilers use the same sources, and the offline distribution
ships them with the native support headers required by generated C.

## Consequences

Compare emitters on shared programs for observable behavior, diagnostics,
ABI, traps and floating-point semantics. Measure emission, external compilation,
linking and edit latency separately. A faster C compiler still pays for C
parsing and preprocessing.

Keep reusable artifacts specific to the emitter, target, toolchain and
options that produced them. The Windows generated C dependency proof uses
the selected driver's own frontend plan and dependency observations. It
applies after C emission. See [native object reuse](0038-parallel-depfile-native-object-caching.md)
and [toolchain internals](../architecture/toolchain-internals.md).
