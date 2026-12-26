# WASI async bindings

The async bridge connects Zeo task frames to Component Model callbacks and
waitable sets. For target and toolchain setup see [WASI components](wasi-components.md).

## Imports and exports

Scalar async functions can appear as imports and exports, including in named
WIT interfaces. Imports need an active Zeo async export scope. The export
returns a waitable-set status when an imported subtask is pending and resumes
the frame on the terminal callback. Cooperative suspension without a pending
subtask can use a one-shot timer. Supported shapes also include selected
scalar results and resource handles. Owned arguments survive suspension and
the caller and callee maintain their release obligations through completion.

## Cancellation and borrowed I/O

Cancellation asks pending imports to stop and waits for terminal events before
resuming cleanup. A provider that ignores cancellation can delay that cleanup.
An owned result from a cancelled resource-valued import is represented as a
cancelled outcome. Pending-start calls release arguments that never transfer
to the provider.

Supported WASI futures can return an unsigned 32-bit value or a
`result<u32, u32>` with an explicit terminal error. Byte stream reads retain
a writable slice through the host callback and return partial counts and
EOF. Use distinct buffers for overlapping reads. A stream and a separate
result future can communicate data and terminal error independently. Use a
native WIT adapter for shapes outside the generated binding support.

## Evidence

The [Rust reference integration fixtures](../../tests/wasi_wit_async.rs)
exercise independently implemented components, overlapping exports,
cancellation cleanup and future and stream results. Select the same suite
in the [compiler comparison](../development/compiler-differential.md) to
measure candidate coverage. The self-hosted implementation is split across
the [resolver](../../compiler/src/resolver/) and [driver](../../compiler/src/driver/).

See the [Component Model concurrency semantics](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Concurrency.md)
and [Canonical ABI callbacks](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md)
for the host protocol.
