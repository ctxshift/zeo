# Benchmark suites

Run commands from the repository root. See [measurement and history methodology](docs/methodology.md)
for setup, comparison rules and report handling. Each suite guide lists required arguments.

| Suite | Root command | Compiler exercised |
| --- | --- | --- |
| [Native compilation and edit-to-launch](docs/compilation.md#edit-to-executable-launch) | `mise run bench -- --output NEW_DIRECTORY --notes DESCRIPTION` | Rust reference |
| [Warm native scaling](docs/compilation.md#warm-native-scaling) | `mise run toolchain -- node benchmarks/src/build/native_warm_curve.ts …` | Supplied Zeo, documented with the Rust reference |
| [Native test scaling](docs/compilation.md#native-test-scaling) | `mise run toolchain -- node benchmarks/src/build/zeo_test_scaling.ts …` | Supplied Zeo, documented with the Rust reference |
| [Frozen corpus acceptance](docs/acceptance.md) | `mise run bench:acceptance -- …` | Rust reference |
| [Matched Zeo, Rust and Go build graph](docs/build-equivalence.md) | `mise run bench:build-equivalence -- …` | Rust reference, rustc and Go |
| [Compiler self-build](docs/compiler-builds.md#compiler-self-build) | `mise run bench:self-build -- …` | Supplied self-hosted seed and its rebuilt executables |
| [Rust compiler build](docs/compiler-builds.md#rust-compiler-build) | `mise run bench:rust-compiler -- …` | Cargo and rustc, with the rebuilt Rust reference as an oracle |
| [Native build tracing](docs/build-trace.md) | `mise run bench:build-trace -- …` | Supplied self-hosted Zeo |
| [Ordinary program edit latency](docs/incremental-latency.md) | `mise run bench:incremental-latency -- …` | Supplied self-hosted Zeo |
| [Linux running-image digests](docs/build-trace.md#regression-controls) | `mise run bench:running-image-digest -- …` | Checkout digest adapter built by the supplied self-hosted Zeo |
| [MSVC native cache edit cycle](docs/build-trace.md#msvc-native-cache-edit-cycle) | `mise run bench:native-cache-cycle -- …` | Two supplied self-hosted Zeo compilers |
| [MSVC generated C edit cycle](docs/build-trace.md#msvc-generated-c-edit-cycle) | `mise run bench:generated-cache-cycle -- …` | Supplied self-hosted Zeo |
| [clang-cl generated C reuse controls](../docs/development/incremental-compilation.md) | `mise run test:clang-cl-cache -- …` | Supplied self-hosted Zeo |
| [MSVC generated C compile replay](docs/build-trace.md#msvc-generated-c-compile-replay) | `mise run bench:msvc-compile-replay -- …` | Host MSVC on retained generated C |
| [Paired warm Windows self-build](docs/build-trace.md#paired-unchanged-self-builds) | `mise run bench:msvc-warm-self-build -- …` | Two supplied self-hosted Zeo compilers |
| [Isolated MSVC cache operations](docs/build-trace.md#isolated-msvc-cache-operations) | `mise run bench:msvc-cache-operations -- …` | Supplied self-hosted Zeo and checkout digest adapters |
| [Native specialization census](docs/build-trace.md#native-specialization-census) | `mise run bench:specialization-census -- …` | Retained generated C from self-hosted Zeo |
| [Native compile jobs](docs/build-trace.md#native-compile-jobs) | `mise run test:native-jobs -- …` | Supplied self-hosted Zeo |
| [Wasm FMA native compile jobs](docs/compiler-builds.md#direct-wasm-fma-emitter) | `mise run bench:native-jobs -- …` | Supplied self-hosted Zeo and captured C |
| [Fresh-process semantic checks](../docs/development/incremental-compilation.md#fresh-process-definition-checks) | `mise run bench:incremental-check -- …` | Supplied self-hosted Zeo |
| [Fresh-process resolver checks](../docs/development/incremental-compilation.md#fresh-process-resolver-checks) | `mise run bench:resolver-check -- …` | Supplied self-hosted Zeo |
| [Lean verification](docs/lean-verification.md) | `mise run bench:verify-lean -- …` | Supplied Rust reference and self-hosted Zeo |
| [C++ header imports](docs/cpp-interop.md) | `mise run bench -- --cpp-interop …` | Rust reference and host C/C++ tools |
| [Mixed C++ and floating-point game loop](docs/game-loop.md) | `mise run bench -- --game-loop …` | Rust reference and host C/C++ tools |
| [Clang and Binaryen optimization](docs/optimizer-quality.md) | `mise run bench:optimizer -- …` | Rust reference, Clang and Binaryen |
| [Freestanding Wasm and C backend](docs/optimizer-quality.md#direct-wasm-fixtures) | `mise run bench -- --direct-wasm …` | Rust reference |
| [Read-only Wasm policy and I/O](docs/policy-io.md) | `mise exec -- node benchmarks/src/runtime/policy_io.ts …` | Supplied Zeo builds the guest before measurement |
| [WASI command](docs/wasi-command.md), [custom WIT](docs/wasi-custom.md), [HTTP service](docs/wasi-http-service.md) | `mise run bench -- --wasi-command …`, `--wasi-custom` or `--wasi-http-service` | Rust reference and wasi-sdk Clang |
| [WASI release budget](docs/wasi-release-budget.md) and [socket readiness control](docs/wasi-tcp.md) | `mise exec -- node benchmarks/src/wasi/check_wasi_budget.ts …` for the budget | Saved reports for the budget, rustc for the socket control |
| [Language server](docs/lsp.md) | `mise exec -- node benchmarks/src/lsp/lsp.ts …` | Supplied prebuilt language server |
| [Runtime byte helpers](docs/runtime-bytes.md) | `mise run toolchain -- node benchmarks/src/runtime/runtime_map.ts …` for map lookups | Supplied Zeo or the host C compiler, depending on the workload |

Run `mise run test:bench` for harness checks and frozen fixture reproduction with
Node and `mise run test:bench:layout` for the repository layout and its consumers.
Run `mise run test:bench:workloads -- --compiler PATH` with an existing
Rust reference compiler for generated source checks and expected diagnostics.
See the [test catalog](../docs/development/test-suites.md) and
[benchmark validation](docs/methodology.md#validate-the-harness) for more checks.

The frozen corpus uses the [parser](docs/parser.md), [containers and serializer](docs/containers.md),
[scoped services](docs/services.md), and [bytecode VM](docs/vm.md) workloads.
Each guide includes commands for a smaller standalone fixture.

Use the [black-box compiler comparison](../docs/development/compiler-differential.md)
for correctness and cutover checks. Use `mise run bench:history -- render`
to refresh the [generated trend tables](evidence/history.md). The
[measurement archive](docs/methodology.md#measurement-archive) indexes historical results.
