# Zeo documentation

Start with the [language tour](guides/language-tour.md) and [runnable examples](../examples/).
Read the [core values](core-values.md) for the principles behind the design.

## Use Zeo

- [CLI and packages](guides/cli-and-packages.md) for commands, profiles, manifests, lockfiles, and the host toolchain.
- [Self-hosted project workflow](guides/self-hosted-cli.md) for creating and testing a project with a candidate installation.
- [Cross-compile a native target](guides/native-cross.md) with Zig.
- [Organize program tests](guides/testing.md) and understand [test visibility](reference/testing-model.md).
- [Verify source laws with Lean](guides/source-verification.md) and check the [verification contract and compiler coverage](reference/source-verification.md).
- [Use the VS Code extension](../editors/vscode/README.md).

## Read and write the language

- [Source grammar](reference/source-grammar.md) and [formatting style](reference/formatting-style.md).
- [Memory and regions](language/memory-and-regions.md), [text](language/text.md), and [closures](language/closures.md).
- [Generics and comptime](language/generics-and-comptime.md) and [runtime interfaces](language/runtime-interfaces.md).
- [Static storage](language/static-storage.md), [interior mutability](language/interior-mutability.md), and [thread permissions](language/thread-permissions.md).
- [Async execution](language/async.md) and the [CPU executor](reference/cpu-executor.md).
- [C interop](reference/c-interop.md), [C++ interop](reference/cpp-interop.md), [WASI components](reference/wasi-components.md), and [WASI async bindings](reference/wasi-async.md).
- [Host build steps](reference/host-build-steps.md).

## Work on Zeo

- [Contributor setup](development/contributing.md) and [repository test suites and timing](development/test-suites.md).
- [Self-hosting and release qualification](development/self-hosting.md), [bootstrap architecture](architecture/bootstrap.md), and the [illustrated bootstrap guide](guides/self-hosting-tutorial.html).
- [Rust reference inputs](development/rust-reference.md) and [black-box compiler comparison](development/compiler-differential.md).
- [Benchmark suites](../benchmarks/README.md), [measurement methodology](../benchmarks/docs/methodology.md), and [incremental build verification](development/incremental-compilation.md).
- [Language server architecture](architecture/language-server.md) and [toolchain internals](architecture/toolchain-internals.md).
- [Architecture decisions](adrs/) cover [portable C11 and backend independence](adrs/0012-c-output-first.md), [native toolchain reuse](adrs/0038-parallel-depfile-native-object-caching.md) and [incremental compilation](adrs/0044-incremental-compilation.md).

## Find evidence and releases

- [Research](research/) includes proposals for [shared build tools](research/zeo-build.md), [Wasm host capabilities](research/runtime-capabilities.md), and [checked formatting](research/compile-time-checked-formatting-lowering.md).
- [Release notes](releases/) describe changes in published versions.
- [Archive](archive/) contains frozen designs and scope records.
