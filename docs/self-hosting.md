# Zeo self-hosting plan

Matrix revision **1** covers the Phase 2 transition from the Rust implementation
to a Zeo implementation with a generated C source bootstrap. The matrix is an
acceptance contract. Its witnesses describe the Rust baseline and the work
required to qualify a candidate. Update the revision when changing a required
feature, a host, the stage inputs, or a compatibility rule.

## How Zeo builds itself

A release kit includes the compiler already translated into C. That snapshot
lets a machine build its first Zeo compiler without Rust or an older Zeo
installation.

```text
 Generated C bootstrap snapshot
               │
               ▼
       Native C toolchain
               │
               ▼
          Stage 0 Zeo
               │
               ▼
  Locked Zeo compiler sources
               │
               ▼
          Stage 1 Zeo
               │
               ▼
  Same locked compiler sources
               │
               ▼
          Stage 2 Zeo
               │
               ▼
     Verify stage agreement
               │
               ▼
          Release zeo
```

Stage 0 compiles the bundled Zeo sources to build Stage 1. Stage 1 repeats
the build with the same sources, dependencies and settings to produce Stage 2.

To verify agreement, run the same tests with both rebuilt compilers and have
each emit C for the compiler itself. On each host, the generated C files,
headers, support files and deterministic metadata must match byte for byte.
The linker can still produce different executable bytes.

The diagram shows the release qualification process. An ordinary
[installation from the release kit](../scripts/bootstrap-release/README.md)
stops at Stage 1. See [Stages and fixed inputs](#stages-and-fixed-inputs)
for the full comparison procedure and the origin of the snapshot.

## Reference inputs

The Rust seed and independent comparison implementation are pinned to
`b5e698e39a356f5495461ce2b74c758d22140e81`, the completed verification
foundation revision. It reports Zeo `0.3.5` in the [manifest](../Cargo.toml).
Reconstruct the seed by checking out the full commit and running
`cargo build --release --locked --bins`. Keep a separate Rust executable and
target directory for differential runs. The tag and version string alone
cannot identify this checkout.

| Input | Revision or lock |
| --- | --- |
| Rust and Cargo | `1.91.1` from [rust-toolchain.toml](../rust-toolchain.toml) and [.mise.toml](../.mise.toml). The observed Rust commit on Windows x64 is `ed61e7d7e242494fb7057f2657300d9e77bb4fcb`. |
| Rust workspace | Root [Cargo.lock](../Cargo.lock), Git blob `7c333fa3b42b2f2ec35a03626caa6dd79917714b` at the seed, pins registry dependencies and checksums. The local `zeo-build` and `zeo-playground` crates come from the same checkout. |
| Published Zeo packages | The [package pins](#published-package-pins) identify the seed's templates and proposed compiler prerequisites. A compiler `package.toml` and its locked graph are deliverables of the prerequisite and resolver work. The Rust seed itself has no Zeo std dependency. |
| C and C++ platform inputs | Capture actual C/C++ driver, linker, archiver, SDK, system headers/libraries, target and flags per host. The Windows native CI recipe pins LLVM `23.1.2` by architecture-specific archive digest for `libclang`. Linux and macOS CI select system tools whose versions must be recorded in each run. See [native CI](../.github/workflows/native-ci.yml). |
| Guest targets | Managed WASI SDK `34.0`, Wasmtime `49.0.1`, wasm-tools `1.259.0`, wit-bindgen `0.62.0`. Use the per-host SHA-256 pins in [the tool manifest](../src/foreign/wasm_toolchain.rs) and preserve the selection receipt. Capture any Zig or Binaryen executable version and digest for comparisons that use it. |
| Lean verification | Lean `4.24.0` from [lean-toolchain](../verification/lean/lean-toolchain). [lake-manifest.json](../verification/lean/lake-manifest.json) has an empty external package graph at the seed. |
| VS Code | Node `25.6.1`, [package-lock.json](../editors/vscode/package-lock.json), Git blob `20f2c8354cec7a416269acaf28fef5111c8be011`. Use `npm ci` in `editors/vscode`. Stage the LZ4 editor fixture at `aa4647fad575d01a874aaaadcdbe8e6a40e072f5` with the file digests in [the CI preparation script](../examples/lz4-inspector/prepare.ps1) before running the full LSP corpus. |
| Benchmark fixtures | Keep the [test runner package lock](../benchmarks/fixtures/test-runner/package.lock), [WASI TCP fixture lock](../benchmarks/fixtures/wasi-tcp/Cargo.lock), and [Typhon adapter lock](../benchmarks/typhon-http/adapter/Cargo.lock) at the recorded corpus commit when exercising those workloads. |

From a fresh seed checkout, use `git rev-parse HEAD` and
`git rev-parse HEAD:Cargo.lock HEAD:editors/vscode/package-lock.json` to verify
the source and lock identities. Use `rustc -vV` and `cargo -V` to record
the executable versions. Run Rust builds and tests with `--locked`; initial
registry hydration may be needed. Preserve the locked sources and Rust
toolchain inputs needed to reconstruct the reference independently of the C
snapshot. Use [the contributor check commands](contributing.md#compiler-development)
for native tests.

### Published package pins

The seed's [init implementation](../src/tools/init.rs) selects the following
templates. The revisions are peeled release tag commits in the first-party
stdlib repository. The digests identify the downloaded release archives.
The package resolver records its own payload hashes in `package.lock`.
Keep both identities with baseline logs.

| Package | Used by | Source commit | Archive SHA-256 |
| --- | --- | --- | --- |
| `zeo-std 0.2.6` | Hosted Windows x64 and Linux x64 templates | `5f6d96f00c73c0ada4ee1778bd7e51355570e3bc` | `b2209b12f17a08bb25061729a8311fa7d8e02b125c595cefe19b1aa879af8971` |
| `zeo-std 0.2.7` | Hosted macOS Arm64 template | `2430685d592f5f5a480e78900e748888d0a71f03` | `b7bdd03ebf1f7ddb621a8fbef1cedffcb9efadbbfbfa2b0aeed59d04ad2772ed` |
| `zeo-std 0.2.8` | Hosted Linux Arm64 template | `d61325c55030fbcf3ed26f5752c23b5b28a846ec` | `50c2e6ffee0335de3cfa7ab215fb11c7efd5c8f0be9674083d01e13c2fcddaf4` |
| `zeo-std 0.2.11` | Hosted Windows Arm64 template and initial compiler prerequisite probes | `59df92b73078f87db49562b3c1d2c3d0cb1ee43c` | `9cc9a310c79bf79b70ec1ab40b5334b404a3dc6b130e38e50022aaa9698ff351` |
| `zeo-std 0.2.4` | WASI command and HTTP command templates | `d0a4673ca1f55f879dabbddcff773a283920fcc4` | `28087afe2191a73fc53397a58036c4eebcbf681c79b2031535c906d396e30a67` |
| `zeo-http 0.2.5` | WASI HTTP command template | `d74f2d38a1750f9ef60910e8ef96b977378c2435` | `28faf47a9db32f1485bf3cec5bf94d59725d651a7b3737050d5f33cd7d89f03c` |
| `zeo-core 0.2.3` | Std `0.2.4` | `a2a0c4f55d5919a6db44f9e04d507e133be9ded5` | `8969c09fdd93219d76b92a029968cd2359648ce7e1bb7679004b86e9111bd8c8` |
| `zeo-core 0.2.4` | Std `0.2.6`, `0.2.7`, `0.2.8` | `b98c57e72e0ae50bb20ec8458dafaf8552739ad9` | `b2cc532a0c42c898332faf1ab543b51485dbac8b5a7a2495f6eddef6037c3596` |
| `zeo-core 0.2.7` | Std `0.2.11` and locked test runner fixture | `59df92b73078f87db49562b3c1d2c3d0cb1ee43c` | `4bc2a5af51f8ff9e250432a8b59246268a9a546015fb6bc668d51e7a5110d0e9` |

Use Std `0.2.11` with Core `0.2.7` as the initial prerequisite probe inputs.
That archive declares native assets for all five candidate hosts. Probe the
actual file and process APIs, including their native dependencies, before
accepting the compiler dependency graph. Keep whatever sources and build inputs
the compiler needs in the offline release closure. For example, if a native
library is needed by that graph, provide its pinned build inputs or qualify
it explicitly as a system prerequisite on each applicable host. A hosted
template's vendored binary asset alone is insufficient evidence for a C source
bootstrap. Any alternative Std/Core pin must update the matrix and be verified
from a fresh checkout with the committed compiler lockfile.

In a fresh Windows x64 seed checkout, a hosted template switched to Std
`0.2.11` passed locked checking, testing and execution. The generated lock
recorded Std payload SHA-256
`e715851081491a832ca51cbd30ba6c5f52ff0c4a0e6a50c2bf1544100239a501` and Core
payload SHA-256
`50bad86cbd53eca06c5fb66267b878c40a95b2ba81f689d9172a7aeb329b59d7`.
This smoke case exercises package resolution, compilation and console output.
The compiler prerequisite probes provide the remaining workload coverage.

### Compiler prerequisite qualification

The [locked probe package](../tests/fixtures/compiler-prerequisites/package.toml)
reads an expression from a source directory, builds an AST and symbol table,
folds the expression into a C function, and feeds it to a child process. A
scoped arena provides scratch storage for directory entries. The
driver checks both child output streams and the exit status before publishing
the generated file. The runner compares exact output bytes on two inputs and
checks that input errors and spawn failure clean up the output directory.
It also checks integer encoding and arithmetic in `zeo test` and compares
structured rejections across `check`, `emit-c`, and `build`.

From a fresh checkout of the probe revision, run these commands from the
repository root. Use a new `--out` directory for every qualification. Initial
hydration requires GitHub access for the Std/Core release assets and tag refs.

```sh
mise exec -- cargo build --release --locked --bin zeo
mise run toolchain -- python3 scripts/verify-compiler-prerequisites.py --zeo target/release/zeo --out target/compiler-prerequisites
```

On Windows, use the native MSVC tools for the host architecture.

```powershell
mise exec -- cargo build --release --locked --bin zeo
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
mise run toolchain -- python scripts/verify-compiler-prerequisites.py --zeo target/release/zeo.exe --out target/compiler-prerequisites
```

The runner confirms the release tag commits and archive digests, fetches into
the copied package's fresh package cache, and checks that the committed
[`package.lock`](../tests/fixtures/compiler-prerequisites/package.lock) stays
byte-identical. After hydration, `zeo check`, `zeo test`, and `zeo build` with
`--locked` can replay from that copy offline. The runner builds the workload
with the iteration profile, runtime checks on, and the system linker. Preserve the `evidence/`
directory for the per-host commands, versions, diagnostics, and output receipts.
Native CI runs the same probe on all five hosts in the matrix and publishes this
directory per host.

The AST uses typed indices into a growable vector and byte spans into a retained
UTF-8 buffer. A node with an inline recursive field has no finite layout, and
vector owner slots reject nodes containing borrowed fields. The
[rejection sources](../tests/fixtures/compiler-prerequisites/reject/) reproduce
both restrictions. The workload exercises the index and span representation,
including recursive evaluation after vector storage has grown. Nested
`Result` and `Option` payloads are handled with successive `match` expressions.

The hosted filesystem and subprocess paths use Std's packaged libuv asset.
Std `0.2.11` includes `src/native/build-libuv.py`, which pins libuv `v1.52.1`
at `1cfa32ff59c076ffb6ed735bbc8c18361558661f`, along with the headers and the
five archive digests.

### Offline compiler host I/O

The [compiler lock](../compiler/package.lock) selects Std `0.2.11` and Core
`0.2.7`. The [source loader](../compiler/src/source/source.zeo) uses
`std.file`. The [native driver](../compiler/src/driver/native_command.zeo)
uses `std.file` and `std.process`. Std's native manifest compiles
`filesystem.c` and `process.c`, which call `uv_fs_*` and `uv_spawn`. Its
`native-assets` table supplies a static libuv archive for each matrix host.

[Stage the host I/O bundle](../scripts/bootstrap-host-io.py) from a fresh
checkout with the uplift commit in Git history. Set `$seedExe` to the
native Rust seed built from the [reference revision](#reference-inputs).
Stage preparation uses the seed to build the pinned uplift compiler and
emit the locked prerequisite workload. The uplift compiler emits the
actual compiler's locked C closure. Preparation can fetch the pinned
Std/Core packages or use `--package-cache` with a hydrated cache.

All hosts require Python 3.12 or later, CMake 3.20 or later, and Ninja.
On Windows, run the following from the repository root with the native
MSVC tools and Windows SDK. On Linux and macOS, use `python3`, a native
`cc` (or `CC`), and the system toolchain and SDK.

```powershell
New-Item -ItemType Directory -Force target/bootstrap-downloads
curl.exe -fL -o target/bootstrap-downloads/libuv.tar.gz https://codeload.github.com/libuv/libuv/tar.gz/1cfa32ff59c076ffb6ed735bbc8c18361558661f
mise run toolchain -- python -B scripts/bootstrap-host-io.py stage --seed $seedExe --uv-source target/bootstrap-downloads/libuv.tar.gz --out target/h0
```

The bundle carries the replay scripts, emitted C, runtime and dependency
shims, native build recipe, locks, and complete upstream libuv source archive.
Staging removes the Rust seed's absolute `#line` locations from the probe
C. The libuv archive SHA-256 is
`3abc9a0542cccce3dc820aa7b85e44ab20c102625ebb0b78c72dfb4e30335530`.
Keep upstream's MIT notice in `LICENSE`, bundled-code notices in
`LICENSE-extra`, and CC BY 4.0 notice in `LICENSE-docs` with the
archive. Core's floating-point support notices accompany its shims. The
offline build uses libuv's upstream headers and builds its `uv_a` target.
Both the compiler and workload link it statically.

Transfer `target/h0/bundle` to a fresh directory on the matching host. Obtain
the expected digest from `target/h0/manifest.sha256` through a trusted channel.
Before running either bundled script, save this verifier from a trusted copy
of this guide as `verify-bootstrap.py` **outside** the bundle.

```python
from hashlib import sha256
import json
from pathlib import Path
import sys

bundle = Path(sys.argv[1])
manifest = (bundle / "inputs.json").read_bytes()
if sha256(manifest).hexdigest() != sys.argv[2].lower():
    raise SystemExit("Altered required input: inputs.json")
data = json.loads(manifest)
if data["format"] != 2:
    raise SystemExit("Incompatible bootstrap manifest")
directory = bundle / "source/scripts"
if directory.is_symlink() or directory.is_junction():
    raise SystemExit("Unexpected link: source/scripts")
names = {"bootstrap-host-io.py", "compiler_prerequisite_workload.py"}
for name in sorted(names):
    path = directory / name
    if not path.is_file():
        raise SystemExit(f"Missing required input: source/scripts/{name}")
    digest = sha256(path.read_bytes()).hexdigest()
    if path.is_symlink() or digest != data["source"].get(f"scripts/{name}"):
        raise SystemExit(f"Altered required input: source/scripts/{name}")
if {path.name for path in directory.iterdir()} != names:
    raise SystemExit("Unexpected files in source/scripts")
print("Verified bootstrap replay scripts")
```

Open a shell with the native toolchain configured. On Windows, use a Developer
PowerShell for the bundle's target architecture. Run these commands beside
the transferred `bundle` directory. Set `$sha` to the trusted digest. Stop if
verification fails.

```powershell
python -I -B verify-bootstrap.py bundle $sha
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
python -E -B bundle/source/scripts/bootstrap-host-io.py build --bundle bundle --manifest-sha256 $sha --out out
```

In a POSIX shell, set `sha` to the trusted digest and run the same sequence.

```sh
python3 -I -B verify-bootstrap.py bundle "$sha" &&
  python3 -E -B bundle/source/scripts/bootstrap-host-io.py build --bundle bundle --manifest-sha256 "$sha" --out out
```

Python's `-B` flag keeps bytecode caches out of the bundle. The build uses
the staged inputs, has no fetch step, and limits subprocesses to the native
toolchain and system utilities. It rejects Rust, Cargo and installed Zeo
on that search path. It verifies all input hashes before C configuration and
exercises missing and altered libuv, generated header, CMake, and replay
script inputs. The native recipe applies Zeo's strict floating-point flags
to the compiler, probe, and native shims. A successful run checks that Stage 0
can read and check Zeo input and emit C. The workload checks directory and file
operations, child stdin, stdout, stderr and exit status, and error-path cleanup.

Dispatch [Offline bootstrap host I/O](../.github/workflows/bootstrap-host-io.yml)
at the candidate revision. For initial qualification while the workflow
is new, dispatch [Native compiler tests](../.github/workflows/native-ci.yml)
on a candidate branch named `bootstrap-host-io/<candidate>`. A manual run on
that branch invokes only the host I/O matrix. Retain each
`bootstrap-host-io-<host>` artifact.
A pass requires `qualified.json` for the named host with the expected source
revision in `inputs.json`. CI transfers the bundle to a temporary directory
outside its checkout and verifies the scripts before launching the replay.
The artifact includes the replay bundle, manifest SHA-256, script
verification, tool and SDK records, native commands, test results, and
compiled artifact digests. The full Stage 1 and Stage 2 rebuilds remain
part of the [release gates](#release-gates-and-trust).

The [five-host qualification run](https://github.com/ctxshift/zeo/actions/runs/50785847650)
used revision `12bc5231105aca6abb0a0d64b1f502c172a16428`. Windows x64 and
Arm64, Linux x64 and Arm64, and macOS Arm64 each passed the three Stage 0
checks, nine I/O cases and ten input integrity checks from a transferred
bundle. Each manifest covered 143 source files plus the pinned libuv archive.

## Feature matrix

**Bootstrap** rows must work to compile or exercise the compiler on each
candidate host. **Parity** rows must be exercised before cutover on every
applicable supported host or output target. **Consumer** rows have separate
entry points and release checks. They can retain their host adapters outside
the compiler's bootstrap build closure. Links to existing tests identify Rust
witnesses to bring into the shared corpus. Named gates describe the candidate
work that remains.

| Capability | Scope | Rust surface and acceptance witness |
| --- | --- | --- |
| Implementation substrate | Bootstrap | Use modules, sized signed/unsigned integers and bytes, structs, variants, matching, generics, static calls and recursion, explicit storage (vectors, maps, arenas and recursive data through typed handles or references), ownership and cleanup, `Result`/`Option`/`try`, UTF-8 text, file and directory I/O, environment, arguments and child process status/streams. [Integer fixture](../tests/fixtures/native_integer_edges.zeo), [memory](../tests/suite/memory.rs), [maps](../tests/suite/map.rs), [host I/O](../tests/suite/host_io.rs), [OS primitives](../tests/suite/os_primitives.rs), [text](../tests/suite/text.rs). **Prerequisite probes** must check the actual compiler workload and errors on each host. Resolve any uncovered capability or qualify a tested alternative before relying on it. |
| Driver, sources and diagnostics | Bootstrap and parity | [CLI dispatch](../src/tools/cli.rs), [diagnostics](../src/diagnostics.rs) and [project discovery](../src/workspace/project.rs). **Driver and diagnostic gate** covers loose sources and packages, missing inputs, Unicode and CRLF, logical source identity, span rendering and exit codes. Replay [CLI tests](../tests/cli_help.rs) and the [incorrect type](../tests/fixtures/incorrect_type.zeo) fixture. |
| Lexer and parser | Bootstrap subset, full grammar at parity | [Syntax](../src/frontend/syntax/) includes literal widths and escapes, comments, grammar and recovery. **Lexer** and **parser gates** compare normalized tokens/trees and spans on the compiler, [malformed source](../tests/fixtures/malformed.zeo), and the [foundation package](../examples/verified-parity/), including tests, contracts and all three law layouts. |
| Packages, modules and symbols | Bootstrap subset, full workflows at parity | [Resolver](../src/workspace/packages.rs), [package fetch](../src/workspace/package_fetch.rs), [symbols](../src/symbols.rs), [manifest config](../src/workspace/config/). **Resolver gate** requires offline locked compiler closure, stable ordering, target selection, visibility and cycle/conflict rejection. At parity also cover `init`, offline `lock`, HTTP/registry `fetch` and integrity failures, and discovery of named tests, integration targets and proof-only sources. Use [init tests](../tests/suite/init.rs), [project modules](../src/workspace/project/), and [test layout](../tests/fixtures/test_layout/). |
| Type system, generics and patterns | Bootstrap subset, full semantics at parity | [Checker](../src/semantic/check/) and [generic processing](../src/frontend/generics/). **Type checking gate** compares inference, resolution, integer widths and conversions, signatures and selected calls, recursive data, and exhaustive matches. Replay [generic tests](../tests/suite/generics.rs), [interface tests](../tests/suite/interfaces.rs) and rejection cases. |
| Comptime, targets and arithmetic | Bootstrap subset, full semantics at parity | [Evaluator](../src/semantic/comptime/) and [reflection](../src/frontend/reflection/). **Comptime gate** compares constant folding, exact integer boundaries, target widths and `comptime if` pruning, then reflection, evaluator limits and external inputs at parity. Use [generics and comptime](generics-and-comptime.md), [declared inputs](adr/0004-track-external-comptime-inputs.md), and [the generics suite](../tests/suite/generics.rs). |
| Ownership, borrows and cleanup | Bootstrap and parity | [Ownership](../src/semantic/check/ownership.rs), [loans](../src/semantic/check/borrow.rs), [lifetimes](../src/semantic/check/lifetimes.rs) and [cleanup](../src/semantic/check/cleanup.rs). **Ownership gate** compares use after move, aliasing, escaping references, branch joins, double cleanup, early returns and deferred cleanup order. Use [memory](../tests/suite/memory.rs) and [permissions](../tests/suite/permissions.rs). |
| Checked IR and lowering | Bootstrap and parity | [Checked IR](../src/semantic/check/ir.rs), [checker](../src/semantic/check.rs) and [emitter](../src/codegen/). **Checked IR gate** compares resolved identities, control flow, layout, effects and source provenance. Check [short-circuit evaluation](../tests/fixtures/control_flow.zeo) and [early returns during array initialization](../examples/verified-parity/src/app/main.zeo). In [the deferred cleanup suite](../tests/suite/programs/results_defer.rs), run `runs_result_cleanup_on_every_structured_exit` for cleanup order and `panic_terminates_without_running_deferred_cleanup` for a division-by-zero trap that bypasses cleanup. Preserve the checked program seam used by verification. |
| Generated C, runtime and ABI | Bootstrap subset, full supported C path at parity | [C emitter](../src/codegen/c/) and [runtime](../src/codegen/runtime/) generate separately compiled units per [ADR 0012](adr/0012-c-output-first.md). **C emission gate** checks execution, ABI/layout, trap locations, and explicit checked/unchecked and float modes. At parity replay [programs](../tests/suite/programs.rs), [runtime failures](../tests/suite/panic_locations.rs), [async and cancellation](../tests/suite/async_tasks.rs), [dynamic interfaces](../tests/suite/interfaces.rs), and the other runtime suites in [the integration corpus](../tests/suite/). |
| Build commands, native toolchain and workspace cache | Bootstrap uses `check`, `emit-c`, `build`, `run`, `test` and the locked native executable path. Parity covers the full CLI build workflow. | [Build driver](../src/tools/cli/driver.rs), [toolchain](../src/workspace/toolchain/), [cache](../src/workspace/cache/), [test runner](../src/tools/test_runner.rs). **Build orchestration gate** builds and runs the compiler and tests without a Rust fallback. Exercise profiles, toolchain selection, native artifact kinds and link inputs, named tests, controlled/uncontrolled build steps, cache invalidation, failed publication and no stale execution. Replay [build steps](../tests/suite/build_steps.rs), [native cache](../tests/suite/build_cache.rs), [native artifacts](../tests/interop/native_artifacts.rs) and [test execution](../tests/suite/testing.rs). |
| Foreign interfaces | Bootstrap uses the C ABI needed by selected runtime adapters. Header import and wrappers are parity. | [C import](../src/foreign/c_import.rs), [C++ import](../src/foreign/cpp_import/), [interop](../src/foreign/interop/). **Parity qualification** covers supported header and binding contracts, exported symbols, layout, callbacks, C++ exceptions, and native/cross toolchain restrictions. Replay [interop tests](../tests/interop/) with `ZEO_REQUIRE_LIBCLANG=1`. Qualify the bootstrap closure with libclang and a C++ toolchain unavailable. |
| Output targets | Bootstrap produces the compiler for its native host. Cross-native, freestanding Wasm and WASI are parity. | **Parity qualification** replays [native cross builds](../tests/interop/native_cross.rs), [freestanding](../tests/suite/wasm_freestanding.rs), [direct Wasm](../tests/suite/direct_wasm.rs), [WASI CLI](../tests/suite/wasi_cli.rs), [HTTP](../tests/suite/wasi_http.rs) and [WIT async](../tests/wasi_wit_async.rs). Include platform restrictions, C backend, experimental direct-Wasm supported subset, WIT bindings, setup/doctor, component inspect, run/serve and capability grants. |
| Source tools | Parity | [Formatter](../src/tools/formatter.rs), [source tools](../src/tools/source_tools/) and [analysis](../src/tools/analysis.rs) support `fmt`/`fmt --check`, lint, JSON diagnostics and checked graphs. **Source tool and editor gate** checks formatting stability, comments/literals, warning exit status, graph visibility and malformed input. Replay [fmt](../tests/suite/fmt.rs), [source tool](../tests/suite/source_tools.rs) and [graph tests](../tests/check_graph.rs). |
| Lean verification | Parity, opt-in | [Verification implementation](../src/tools/verification/) and [checked source verification ADR](adr/0043-checked-source-verification.md). **Existing verification gate** replays export/suggest/check, audited obligations and the existing translation and backend evidence at their documented coverage. Preserve separation between source, checked IR, C and restricted backend checks. Run the [verification suite](../tests/verify_cli.rs) and [foundation qualification](../examples/verified-parity/qualify.py), including false and stale evidence, visibility and Lean-free build and export. |
| LSP and VS Code | Consumer of frontend analysis, required release interface | [Analysis API and protocol](language-server.md), [stdio executable](../src/bin/zeo-lsp.rs), [VS Code client and grammar](../editors/vscode/). **Source tool and editor gate** replays [analysis](../tests/analysis.rs), [LSP corpus](../tests/lsp.rs) and packaged activation. Check UTF-16 ranges, overlays, invalidation/cancellation, navigation, completions, edits, formatting, diagnostics and vocabulary. Keep protocol framing, packaging and the client separate from host compiler construction. |
| Build SDK | Consumer API plus backend functionality used by the compiler | [Rust `zeo-build` crate](../crates/zeo-build/) provides native detection/probing, workers, validated link inputs and mixed direct-Wasm compile/link/cache support. **Build orchestration** and **parity qualification** cover equivalent compiler behavior without a Rust launcher. Preserve the separate Rust SDK and its [independent frontend probe](../crates/zeo-build/tests/independent_frontend.rs) while it remains in use. |
| Browser playground and policy tooling | Separate consumers | [Playground crate](../crates/zeo-playground/) consumes the host-disabled frontend through Wasm. The [policy prototype](../tools/zeo-policy/README.md) consumes the direct-Wasm artifact through a separate Python/Wasmtime host. Keep their current entry points operational during cutover. Check the playground build through [docs CI](../.github/workflows/docs.yml) and run the policy integration test on the example built by the candidate as part of **parity qualification**. |

The initial compiler uses the smallest tested set in the bootstrap column.
Full parity requires the remaining implemented language and runtime behavior
exercised by the baseline corpus. Porting the editor, SDK and playground to Zeo
does not belong to the bootstrap. Defer new verification systems and proofs
of the compiler, a new native backend, experimental target expansion,
unrestricted build generators, and independent trust verification to later
work. Retain the existing supported behavior of the experimental direct-Wasm
backend within its documented limits.

## Host and output matrix

The intersection of the [native CI](../.github/workflows/native-ci.yml) and
[release archive](../.github/workflows/release.yml) matrices supplies the five
required candidate hosts. This is evidence of the Rust testing and packaging
scope. Each candidate needs its own C-only and fixed-point results before it
may be advertised as a bootstrap host. No C bootstrap has been qualified at
matrix revision 1.

| Native bootstrap host candidate | Rust CI / release runner | Native C baseline to qualify | Evidence status |
| --- | --- | --- | --- |
| Windows x64 | `windows-latest` / `windows-latest` | x64 MSVC, Windows SDK and native linker | Phase 1 verified from a clean x64 checkout. C bootstrap pending. |
| Windows Arm64 | `windows-11-arm` / `windows-11-arm` | Arm64 MSVC, Windows SDK and native linker | CI and archive recipe. Hosted std smoke is skipped by the pinned release workflow on this host. Require an explicit locked hosted smoke and C bootstrap run. |
| Linux x64 | `ubuntu-24.04` / `ubuntu-22.04` | GCC/system linker and GNU libc | CI and archive recipe. Qualify source installation and bootstrap using the release environment as well as the CI runner if they differ. |
| Linux Arm64 | `ubuntu-24.04-arm` / `ubuntu-24.04-arm` | GCC/system linker and GNU libc, with separate Clang strict-float parity | CI and archive recipe. C bootstrap pending. |
| macOS Arm64 | `macos-15` / `macos-15` | Apple Clang, system linker, `ar` and macOS SDK | CI and archive recipe. C bootstrap pending. |

Output targets are a separate axis. Hosted output includes native executables,
static libraries and shared libraries on the supported native targets.
[ADR 0042](adr/0042-native-targets-with-zig.md) defines Zig cross output to
`x86_64-linux`, `aarch64-linux` and `aarch64-macos`; verify artifacts on the
target or an explicitly identified runner. The portable outputs are
`wasm32-freestanding`, `wasm64-freestanding` and `wasm32-wasip3`, including
supported WASI 0.3.0 and 0.3.1 worlds. None adds a bootstrap host. Adding
macOS x64, another OS/architecture, or a Wasm-hosted compiler requires a new
matrix revision and qualification.

## Observable compatibility

The [differential harness](../benchmarks/compiler-differential.md) runs both
compilers on the same immutable fixture inputs. Capture the command, exit
status, stdout, stderr and resulting files.
Positive cases compare resolved package/target identity, observable program
output, status, checked traps, cleanup order, generated interfaces and ABI.
Compare graph, syntax and checked IR records by stable logical source,
declaration and type identity. Preserve semantic ordering and spans. Internal
indices and generated C layout may differ between Rust and Zeo when
execution, ABI, runtime checks and source provenance agree.

Rejection cases compare status, diagnostic severity and code when present,
logical file, primary range, relevant related spans and notes, and diagnostic
ordering. Compare the actionable message for unstructured failures, including
usage errors and missing tools. Normalize checkout prefixes, path separators
where equivalent, color and platform stream line endings. Keep CRLF and UTF-8
source bytes fixed and preserve corresponding byte/range information. Reject
unexpected success, panic, crash, extra or missing diagnostics, Rust fallback,
or output publication after a failed build. Unsupported cases during the port
must fail explicitly and remain cutover blockers when the matrix requires them.
Record every intentional compatibility difference with a reason, a corpus
case and a release decision.

On Windows, when an integration target declares root `IT` and the directory
is spelled `it` on disk, the pinned Rust seed can discover the same test
as both an integration test and a unit test. Selecting `app` can expose
that integration test as a unit. The `integration-case-0` through
`integration-case-3` differential fixtures record the seed's listings and
execution. The Zeo resolver retains physical-directory exclusion for
release, so the suite discovers the integration test once and `app` has
no tests. Selecting `it` discovers the integration test in both compilers.
The exact-case control excludes the directory from unit discovery in both.
This follows the [test source model](testing-model.md#unit-tests).

Compare `debug`, `iteration` and `shipping` under matching options.
[ADR 0035](adr/0035-explicit-unchecked-builds.md) keeps runtime checks on
by default in every profile. Exercise explicit unchecked mode with inputs
meeting its preconditions, and verify that checked-result operations and
compile-time rejections retain their contracts. Pin strict/fast floating-point
policy independently. Check both clean and warm build behavior. Capture
timing, peak memory and output sizes using [the benchmark methodology](../benchmarks/README.md)
with the same inputs, toolchains and measurement boundaries.

## Developing the Zeo driver

[The compiler package](../compiler/package.toml) builds `zeo-dev` directly
from Zeo source. Its [lockfile](../compiler/package.lock) uses the Std 0.2.11
and Core 0.2.7 payloads qualified by the prerequisite package. The Rust seed
is a build input and a separate comparison executable. The native
development driver has no compiler subprocess dispatch.

Build the seed from its [pinned revision](#reference-inputs) using the
[archive and Cargo commands](../benchmarks/compiler-differential.md#reconstruct-and-run).
From the candidate repository root, run the following commands in order.
On Windows append `.exe` to both executable paths. Initial package hydration
requires network access. Check that fetching leaves the committed lockfile
byte-identical. The remaining package operations use `--locked` and can replay
with the hydrated package cache.

```sh
target/seed-cargo/release/zeo fetch compiler/package.toml
git diff --exit-code -- compiler/package.lock
target/seed-cargo/release/zeo fmt compiler --check
target/seed-cargo/release/zeo check compiler/package.toml --target zeo-dev --locked
mise run toolchain -- target/seed-cargo/release/zeo test compiler/package.toml --target zeo-dev --locked
mise run toolchain -- target/seed-cargo/release/zeo build compiler/package.toml --target zeo-dev --locked --profile iteration --runtime-checks on --linker system -o target/zeo-dev
python scripts/verify-compiler-driver.py --seed target/seed-cargo/release/zeo --driver target/zeo-dev --out target/driver-proof
```

Select a development stage using the first argument to `zeo-dev`.

| Command | Behavior |
| --- | --- |
| `source FILE.zeo` | Loads a regular loose source, validates UTF-8, and writes the original bytes to stdout. Success exits 0. |
| `lex FILE.zeo` | Writes tokens through EOF and decodes quoted literals. Reports lexical errors and exits 1 if any occurred. |
| `parse FILE.zeo` | Writes a postorder syntax tree for a loose source. Reports syntax errors and exits 1 if any occurred. |
| `resolve package.toml` | Selects targets, validates the offline package graph and published payloads, and writes module, source, import, declaration, and binding records. Accepts `--target NAME`, `--mode build\|test\|law`, `--locked`, and `--package-cache DIR`. |
| `diagnostic FILE.zeo START END` | Renders a synthetic error at an explicit byte span and exits 1. Pass `--diagnostic-format=json` to inspect both endpoints. |
| `check FILE.zeo` | Checks an executable loose source, including its required `main` entry. Reports syntax, type, and unsupported-construct errors on stderr. |
| `types FILE.zeo` | Checks declarations and writes type records without requiring an executable entry. `--partial` continues past unsupported declarations for corpus inspection. |

The resolver uses the seed's package identity and payload encodings. A
package with dependencies requires an existing lock, and `--locked` also
requires one for a dependency-free package. The default cache is
`.zeo-packages` beside the manifest. Editable lock records use canonical
directories relative to the workspace and follow package ID order.
Build mode selects one ordinary
compilation graph and skips paired test and law files. Test mode discovers
inline and paired tests throughout the root package. Selecting an integration
target confines test discovery to its root module. Unit test discovery visits
each physical directory once. Law mode discovers inline and paired laws in the
default build target and loads declared law targets in the package suite.
Selecting a declared law target
confines discovery to its law root, even when the target imports a build
module. The resolver checks physical law directories for aliases and overlap.
Existing law roots must be directories. Unselected roots may be absent.
Verification rejects repeated physical source files in the selected closure,
including hard links. Distinct files may contain identical text.
A paired file can bind the private functions in its exact-case implementation sibling.
Its own private helper takes precedence over a helper in the sibling.
File-private symbols include the filename in their identity. Shared symbols
use the package, module, declaration namespace, and name. Values, types,
and functions resolve in separate declaration namespaces.

The development resolver handles the TOML forms used by the locked compiler
and differential fixtures. General TOML string escapes, quoted keys, workspace
generation, and registry acquisition remain outside this stage. Package
resolution uses a static input snapshot.
Binding records carry the caller's package, module, filename, reference spelling,
kind, and half-open line and column span, followed by the resolved declaration's
package, module, filename, and name. They cover statically identifiable
imports and source declarations, including enum variants, tuple constructors,
and named record initializers. Construction checks field visibility in the
defining file, its paired test or law file, and the caller's module.
Grouped callees retain their spelling through explicit specialization and
comments before the opening parenthesis. Lookup uses the path components.
An explicitly specialized direct call selects a visible generic function
first, then a visible tuple constructor. Local values do not shadow names or
module aliases in these calls. Ordinary expressions retain lexical shadowing.
Constructors bind to their types. Record fields escape backslashes, tabs,
and line endings.
Foreign bindings, generated declarations, overload selection, type-dependent
member resolution, and full semantic diagnostics remain later stages.
See the [resolver differential](../benchmarks/compiler-differential.md#compare-the-development-resolver)
for the comparison and clean checkout recipe.

Errors go to stderr and exit 1. Source spans are half-open, with zero-based
byte offsets and one-based line and Unicode scalar columns. LF advances the
line, CRLF occupies two source bytes, and EOF allows a zero-width span.
Offsets inside a UTF-8 scalar, reversed spans and offsets past EOF fail.
The source API accepts a logical path separately from the file it reads.
The loose-file CLI uses the supplied path as its identity, including its
directory spelling. Package identity and path canonicalization belong to
package discovery.

The lexer skips a leading UTF-8 BOM, ASCII whitespace and comments. Each
stdout record has tab-separated token kind, start byte and end byte, followed
by one decimal field per decoded byte of a quoted literal. Slice the original
source at the recorded range to recover the exact spelling, including
numeric prefixes, separators and exponents. The lexer preserves numeric
spellings for contextual validation, width checks and rounding in later
stages. EOF is a zero-width token at the file length.

The lexer reports errors to stderr in source order. With
`--diagnostic-format=json`, each line contains one diagnostic report. A
point diagnostic has equal start and end offsets. An unexpected scalar is
skipped in full, a quote interrupted by a newline resumes at the next line,
and an unterminated quote or comment ends at EOF. A closed literal with
invalid content still has a token record and reports its decoding error.
Run the [lexer differential](../benchmarks/compiler-differential.md#compare-the-development-lexer)
to compare records, decoded bytes and error spans with the pinned Rust lexer.

The parser emits four tab-separated fields per node: kind, start byte, end
byte, and the zero-based index of the first node in its subtree. The node
itself ends that subtree. Read immediate children backwards by stepping
from a child to the node before its subtree, or reverse the result for source
order. The final `File` node covers the complete input, including a BOM,
comments, and whitespace. Slice the original input using a node's byte
range to recover its spelling and the punctuation and trivia between its
children. The syntax tree retains grouping and modifiers, including forms
the Rust AST desugars. The development resolver and checker consume this tree.

The parser keeps declarations that completed successfully and represents
skipped input with `Error` nodes. Recovery resumes at the seed's declaration
boundaries and records up to 20 syntax diagnostics. A lexical scanning error
retains the parsed prefix and reports the first lexical diagnostic, as the
seed does. The development parser caps grammar recursion at 128 calls
to protect the native stack. The differential has a 64-parenthesis
witness that exceeds this bound and that the seed accepts. Run the
[parser differential](../benchmarks/compiler-differential.md#compare-the-development-parser)
for the seed comparison and replay commands.

The development checker resolves types and calls within a loose source, and
checks value name conflicts before checking declarations in source order.
It handles contextual integer types and
literal widths, explicit integer conversions, function signatures and type
arguments, record and tuple construction, enum payloads, `Option` and `Result`,
finite decimal floating literals, arithmetic compound assignment on integers
and floats, and exhaustive integer and variant matches. It rejects recursive
aggregate layouts, including cycles through references and variant payloads.
Generic declarations check recursive layouts and nested tuple and array
elements with type parameters in place. Direct field storage is checked at
instantiation, in field declaration order. Applied types require nonvoid type
arguments even when a parameter is unused. Lifetime-only instantiation checks
local field storage and leaves the layout of imported nominal fields to package
checking.
The checker uses the structural type of an implementation target to find
candidates and proves type argument bounds for the matched target. It tracks
active layout and bound queries across reentry. Layout checks visit written
nominal type arguments even when fields do not store them. The limits on layout depth
(`MAX_LAYOUT_DEPTH`) and active obligations (`MAX_ACTIVE_OBLIGATIONS`) are 128.
Declarations exceeding either limit are unsupported.
Generic function calls use explicit specialization. Tuple record calls require
explicit type arguments or an expected nominal type. Generic variant
constructors use the expected nominal enum type. For local interfaces, the checker
can select a qualified implementation and detect ambiguous bound methods.
Receiver calls consider methods with a first parameter of type `Self` or a
reference to `Self`. For interface methods the contract supplies the receiver
declaration, and the selected implementation supplies the call signature.
Eligible inherent methods have priority. A field receiver uses the type of
the field, including when its name is also an interface name. Type-qualified
calls can name an inherent method on a local record or enum, including a
concrete specialization. An explicit interface call such as `I.f::<P>(p)`
resolves the interface name in the type namespace. A bound-qualified call such
as `T.I.f(p)` resolves the named contract in `T`'s bounds. Explicit
specialization on a bound parameter, such as `I.f::<T>(p)`, requires an
eligible receiver method. Type-qualified calls on the bound, such as
`T.I.f()` and `T.f()`, can select static methods.
The built-in `Eq` contract provides the borrowed comparison signature for
`T.eq(&a, &b)` and `T.Eq.eq(&a, &b)`. The inventory records a
`builtin_signature` row with the method's occurrence in the call as its
target byte offset.

An unguarded arm covers a variant for exhaustiveness and the reachability
of subsequent arms. Integer matches require an unguarded fallback.
A completed arm or conditional branch with no tail value contributes `void`.
Diverging arms and branches contribute no type to the result. An unreachable
tail still receives its contextual type hint and is checked for errors. Void initializers
are rejected before a local is bound. When all initializer branches diverge,
a local needs an explicit nonvoid type. Match arms use the enclosing type
annotation for literal inference when one is available.
Nominal type uses and constructors both validate declared type argument
bounds. An abstract nominal declaration defers storage validation of its own
fields until instantiation. Its field types still validate any nested
application, including argument restrictions, bounds and the applied
aggregate's storage. Bounds on the applied type's fields are checked before
validating its storage. Nested bounds are checked before verifying the arity
of an enclosing generic declaration. Ordinary resolution checks the arity of
non-generic declarations. Written lifetimes participate in arity checks
before the checker erases them from the storage shape.
Each argument's layout and restrictions are
then checked in source order. Malformed built-in applications retain their
arguments for this traversal. Repeated
method-bearing bounds report each collision after abstract bounds and
rewrite diagnostics have been checked. Generic bodies check bound call rewrites
before ordinary statement checking. A zero-length array can satisfy `Copy` regardless of
its element's `Copy` bound, and its element still needs a valid layout. Record fields and ordinary tuple and array elements
require sized values. References remain legal in parameters and tuple variant
payloads. Locals and pattern bindings cannot shadow generic parameters.
Assignment destinations must be writable places in the supported subset,
including mutable locals and checked mutable references. Bare `Slice` provides
read-only bytes, while bare `SliceMut` permits indexed byte writes through the
value or an exclusive reference. Both support lifetime-only applications.
Ordinary type equality preserves reference and slice mutability. Assigning
to `_` discards a value only with plain `=`. Discarded match statements check
each arm independently and continue to require exhaustive coverage.

The checker validates aggregate layouts and function signatures before
checking ordinary bodies. Abstract aggregate validation follows records
before enums and starts layout resolution from each written field type.
Expansion validates interface names and reserved method signatures before
visiting concrete implementations in source order. It rewrites the selected
override's bounds before comparing the required and actual signatures.
Ordinary signature diagnostics visit free functions, implementation members,
and interfaces in that order. Each abstract interface contributes its
requirements before the signatures of its default bodies. Diagnostic batches
stop at 20 errors. Snippet
columns use four-column tab stops and the pinned seed's Unicode scalar
display widths. `core.mem.len` requires a checked slice. Derived Eq
implementations check the concrete arguments of their generic declaration.
Qualified built-in Eq calls follow the seed's expansion rules. A receiver
also needs a visible implementation installed by expansion. Concrete nominal
uses can install implementations through their declared bounds. Abstract
templates share the methods installed by their signatures and bodies.
Concrete expansion uses the selected override or inherited default and
validates specializations before entry validation and concrete body
diagnostics. Template and interface default bodies use the same call rewrite
rules for generic functions, tuple constructors and specialized inherent calls.
Function specialization counts all written arguments before resolving their
types. Nominal applications check leading lifetime arguments separately.
A non-generic tuple constructor checks its arity during ordinary body checking.
A specialization used as a value needs a direct call context. Non-generic
inherent owner lookup resolves local records before enums and stops at the
owner. File-private aggregates take precedence over same-named module
aggregates. A bare declaration name checks the selected aggregate's arity before
layout. Local `Option` and `Result` declarations take precedence over the
built-in sums. Expansion resolves and lays out each nested field or type argument
before visiting its next sibling, carrying the active recursive path with it.
It reuses completed layouts by nominal instance and depth budget with a cache
key distinct from shape-only validation.
Concrete body checking visits free functions before implementation bodies
and checks each generated body in expansion order.
Each resolved specialization is checked in expansion order, once per
template and type-argument identity.
Derived comparison for a payload enum requires every type
argument to satisfy Copy, including arguments used only in zero-length
arrays. Separately, Option payload ownership follows substituted fields,
tuples and enum payloads. Empty arrays carry no ownership. Tuple, array and
Option types can satisfy structural Eq bounds without exposing a direct
comparison operator. Comparison method selection uses the types revealed by
both operand expressions before ordinary inference, and adapts each operand
to the selected method's shared reference parameter. A projection uses the
ordinary receiver type hint for its base. These hints include the types of
visible statics after local bindings. A conditional written directly as a
comparison operand can also take its hint from a branch expression. Primitive
comparisons use the inferred operand types and keep their own mismatch locations.
Tuple expressions check their elements in source order
and use the corresponding expected type even when the lengths differ. Explicit
numeric conversions distinguish literal spelling from independently typed
expressions. Checking a converted literal does not evaluate its runtime
exactness or require that its magnitude fit the destination.

The type report writes a disposition, syntax kind, and declaration start byte
for each visited declaration. `checked` means the declaration completed type
checking. `unsupported` identifies a deferred declaration. `discovered` marks
a recognized intrinsic import without claiming package resolution. `shadowed`
identifies a declaration hidden by a file-private aggregate of the same name.
The five
tab-separated fields in a type row are row kind, source start byte, declaration name, target
start byte, and rendered type. Call signatures use the selected concrete
parameter and return types. A partially checked declaration contributes its
disposition alone. `--partial` still fails on syntax or type errors.

The standalone checker uses local declarations and a subset of Core/Std
intrinsics. Parameterized implementation declarations, manually implemented
built-in Eq, and dependent lookups report unsupported. Concrete implementation heads may name a specialization,
with its bounds checked at use. Typed-slice storage remains deferred. The
checker resolves element types and layouts for both `Slice<T>` and `SliceMut<T>`
before checking storage. It checks enclosing types and complete signatures,
including interface compatibility, before reporting the deferral. The locked
differential checks the compiler's `write_utf8` and `continuation` together.
Checking all of `decode_into` and its callers still needs package-wide name
resolution and Buffer support. During generic or derived-method expansion, duplicate
statics are diagnosed as duplicate generated initializer functions. Package-wide type resolution, associated types
and constants, foreign declarations and dependent calls, and the remaining
pattern, floating operation, and intrinsic forms are outside current coverage.
The standalone checker uses resolved local types and call signatures to check
initialization, moves, shared and exclusive loans, returned lifetimes, and
cleanup on structured exits. It checks deferred code in reverse registration
order against the state at each exit, with `errdefer` on failure paths.
Direct record field moves track the owner's remaining fields across branches
and deferred cleanup. Calls apply the selected signature's borrow permissions
to receivers and arguments. The checker validates unexercised cleanup from its
registration state. Loop joins retain stable `Text` origins across zero or more
iterations, including immutable aliases of values derived through lifetime-preserving
calls and `try`. A back edge that adds a stable origin triggers a recheck of
the loop from the joined entry, including lifetime checks before reassignment.
Further widening and mutable feedback require a fixed point and report unsupported.
Ownership-changing loop edges, nested projected moves, and partial
`Result` handling remain deferred. Package-wide ownership coverage and checked
IR remain separate gates.
The [type differential](../benchmarks/compiler-differential.md#compare-the-development-checker)
records the compiler corpus by declaration and compares supported witnesses
against the pinned Rust tools.

The standalone checker validates module constants before signature and body
diagnostics. It folds integer and boolean expressions, propagates local
constant values when selecting `comptime if` branches, and applies the
selected target's pointer width to word integers and array lengths.
Fixed-width integer folds use signed magnitudes through 128 bits, with
range checks before every result is accepted. Function specializations
can bind literal comptime integer or boolean arguments and use bound integer
values in array lengths. The resolver uses this path for `build_text`'s
dependent array parameter. The digest's length constants, fixed-width
initializer arrays, wrapping operations and explicit conversions are covered
in the standalone source and locked package replays.

The checker evaluates scalar `comptime.eval` jobs after body checking. It
supports direct scalar calls, locals, conditional blocks, simple assignment
and bounded loops. Static scalar initializers, array literals and tuple
struct fields use the same integer operations. The checked, saturating and wrapping integer
intrinsics keep their own contracts. Disabling native runtime checks leaves
required compile-time failures in place. Use
[`types --folds`](../benchmarks/compiler-differential.md#compare-the-development-comptime-checker)
to inspect the folded scalar results. The driver reads only explicitly
declared input files, bounds each read and folds their contents as scalar
literals.

The package integration gate still needs cross-file constant and value
argument lookup for resolver calls, as well as foreign declarations and
the native adapter calls in the Windows source and directory modules.
Reflection, general aggregate and floating-point evaluation, and exact
accounting for all evaluator operations remain parity work.

The development driver's `checked` command lowers checked functions to typed
bodies. It retains source-local spans, ordered operands, resolved calls and
local bindings, checked arithmetic and bounds sites, decoded literals,
record and enum layouts, and C ABI boundaries. Short-circuit operators carry
conditional evaluation of their right operand. Verified flow facts distinguish
normal cleanup, error cleanup, propagation, and ownership transfer. Loop jumps
and defer sites retain the information needed by verification barriers. An
error in checking or lowering prevents publication of the program.

Package lowering uses the checked executable closure. The
[checked IR replay](../benchmarks/compiler-differential.md#compare-checked-bodies)
compares the fixture corpus and the locked `zeo-dev` executable closure with
the final checked program from the pinned Rust seed. It covers concrete
specializations, method receivers, foreign calls, static initializers, typed
intrinsics, explicit transfers, record qualifiers, and normal and error
exits. The comparison validates the typed calls to synthesized equality
helpers before projecting their bodies into checked equality operations. The
gate qualifies checked IR as input to C emission. The verifier currently
consumes the Rust checked program.

The development driver's `emit-c` command writes the hosted bootstrap
closure as C. The shared `zeo_program.h` defines layouts and prototypes,
`zeo_entry.c` defines static storage and the executable entry point, and
numbered `zeo_unit_*.c` files contain batches of checked functions. The
batch order follows the checked program. The runtime header and generic
runtime routines are source inputs to the C compiler. Use the locked
package's native inputs when linking an executable that imports C symbols.
The [C emission replay](../benchmarks/compiler-differential.md#compare-native-c-emission)
compares execution with the Rust seed and regenerates the closure with a
compiler linked from the first emission. The hosted bootstrap covers both
runtime-check modes and lowers `f32` and `f64` literals, arithmetic,
compound assignment, negation, comparisons, and derived equality on float
fields. It rounds decimal literals directly to their checked width and emits
exact hexadecimal C constants. Literal static arrays use compact zero
initializers when every element is positive zero. Static float arithmetic,
negated constant aliases, and record static initializers remain outside the
native bootstrap subset. Strict emission uses the shared floating-point
helpers and resets the
floating-point environment at executable and foreign-call boundaries.
Fast emission uses native C operators. Broader language parity and release
snapshots have separate gates.

### Windows x64 native build driver

The Zeo-written driver supports `check`, `emit-c`, `build`, `run`, and `test`
for the locked hosted executable closure. `emit-c INPUT -o OUTPUT` writes one C file
for a loose source or a new directory of translation units for a package.
The emitted C uses the compiler's runtime headers. `build` and `run` take either
a loose source or a package manifest. `test` compiles named test blocks and
runs a selected integration executable's `main` when it has no named tests.
The driver uses the selected package and the resolved dependency graph's C
sources, include directories and library inputs. The corresponding manifest
fields are `common-sources`, `native-sources`, `c.sources`, `c.include-dirs`,
`c.link-inputs`, and `native-assets.windows-x64.link-inputs`. The Windows and
Windows x64 C tables also participate. `--runtime-root` points to the matching
checkout containing `compiler/src/native` and `src/codegen/runtime`. Without
an override, the driver uses the installation's `share/zeo/source` or the
current checkout for a development binary. Package test images are placed
under `build/tests` relative to the manifest. A loose test uses
`build/tests` in the current directory.

The driver takes the first absolute MSVC bin directory on `PATH` containing
both `cl.exe` and `link.exe`. Use `mise run toolchain` to initialize the
Windows x64 Visual Studio environment. Debug uses `/Od` and includes Zeo trap
locations. Iteration and shipping use `/O2`. The C floating-point option and
Zeo's runtime-check option are applied independently. `run` passes arguments
after `--` to the program and preserves its Windows exit status, including
negative `i32` values. The compiler, linker, and `--explain` write diagnostics
to stderr so stdout carries only the program's output during `run`.

Each native build uses a private staging directory beside its output.
The compiler preprocesses each C unit and compiles that snapshot to an object.
The object cache defaults to `.zeo-cache` beside the output. Use
`--cache-dir DIR` with `build` or `run` to select a separate root. The
cache directory must be outside the output file path. The cache key includes the
preprocessed bytes, compiler component digests and relevant flags. Each record stores the key
and the object's digest. The driver copies and verifies the record against
the requested key and object bytes before using it. On a miss it compiles and
atomically publishes a replacement cache record. The driver always relinks with
private copies of the declared libraries. Before replacing the executable it
rereads the C inputs and compares the declared libraries with their copies.
A failed compilation, link or input recheck preserves the previous image.
`run` starts the successful build's private image. `--no-cache` disables
object reuse and `--explain` reports the outcome for each unit.

The controlled `zeo:template` step for editable packages reads declared files
and environment values into memory. It expands include and environment
directives before source resolution and registers the generated module under its
logical package path. Each invocation runs template expansion. Its output
participates in downstream native object reuse.

#### Reproduce the build orchestration gate

Start with the Windows x64 native environment, the pinned Rust seed, and an
already hydrated copy of the compiler's locked dependency cache. Pass the
commit that raised the Zeo-written checker's specialization budget as
`--uplift-revision`. That compiler fits the pinned Rust seed's
256-specialization limit. The uplift compiler generates the larger Zeo-written
driver. Set `$seedExe` and `$lockedPackageCache` to the seed executable and
hydrated cache paths.

```powershell
mise run toolchain -- python benchmarks/native_bootstrap.py --uplift-revision 3877664 --seed $seedExe --seed-sha256 97839379ac8fbb9f2db1b3175ce7cfb09d7ec904258d56c40f00ac64066b2d40 --package-cache $lockedPackageCache --out target/native-bootstrap
```

The runner builds the uplift compiler with the pinned seed once. It archives the
candidate sources, then uses the uplift compiler to emit the C snapshot. MSVC
links that snapshot into Stage 0. Stage 0 builds Stage 1 in a fresh unpack,
and Stage 1 builds Stage 2 in another fresh unpack. Each build after the Rust
seed uses an executable search path limited to the C toolchain
and Windows system tools. Checking and C emission use an empty path. The
runner checks the seed executable against the recorded Windows x64 digest,
compares C bytes, exercises deliberate mismatch detection, and runs all five
compiler package tests from a clean unpack using Stage 2. It compares clean and
warm self-build images and runs the native fixture with normal, extended, empty,
and missing search paths. The fixture checks damaged and misplaced cache
records, dependency and library changes, preprocessing and link failures,
and failed replacement of a locked output. It confirms the prior image still runs, releases the lock, and checks
that the next build publishes the edited image. It moves a package whose C
source reads `__FILE__` to another checkout path while retaining the object
cache. The stable units hit the cache and the path-sensitive unit is rebuilt.

The package witnesses compare the driver and pinned seed on named-test
discovery, successful and failing assertions, filtering, and unresolved calls
with source locations. The driver lists tests without the C toolchain. One
test image dispatches to one selected named test or standalone integration
`main` per process. The driver collects each exit status and captured output,
then reports failures and totals after every selected case has run. Each
stream retains its final 64 KiB. After the direct child exits, the driver
drains queued output and closes the pipes, allowing the next case to run.
Propagated errors show the failing `try`
expression from the source captured at compilation. A compile error in the
selected test graph prevents its shared image from running.
Targets that share a module keep separate test identities. Listing includes a
standalone target with a missing entry point, and selecting it for execution
reports the missing entry before the harness runs.
Listings, filters, and execution reports use the same qualified labels with
`::` between segments. Root-module unit tests start with the package name.
Listings use absolute source paths. Integration targets are listed first in
target-name order, with each standalone entry before its target's named tests.
Unit tests follow in order of qualified name.
Package checking validates production entries before loading test-only files.
Each eligible target gets a separate test graph that includes its reachable
local imports and the sidecars in directories containing named tests.
Freestanding WebAssembly targets skip their test graphs. Hosted targets
still check their imports when an imported module also serves a freestanding
target. Unit-test discovery enforces sidecar pairing when running tests.
A filtered run checks the shared graph, where a type error in an unselected
integration `main` can prevent execution. Listing still works in that case.
The development driver runs named integration tests discovered in sidecars.
The pinned Rust seed lists those tests but can fail to find them during
execution. Receipts record invocations, exit codes, hashes, generated C, cache behavior,
and the toolchain environment.

#### Windows x64 self-build reference

To reproduce the historical source pair, use the runner from
`cd837f258ca994f0299489116dddd28fe5bb3601` with
`--revision cd837f258ca994f0299489116dddd28fe5bb3601` and
`--uplift-revision 38776644f4bb221bb0ba8f7ef56f35c95368c68f`.
With the recorded MSVC inputs, the two clean successors and the warm rebuild
produced identical executables. A third build from a fresh archive using
the second successor reproduced the executable and all 54 generated files.
That third compiler also passed all five compiler package tests.
The executable digest depends on the native toolchain. Compare successive
builds within one environment.

#### Native header imports in the compiled compiler

The compiled native driver resolves selected C functions and C++ functions
with non-throwing signatures through libclang. C++ imports can select an
overload by its parameter types or infer a unique function from a short
import. C function pointer parameters use typed `Callback` values when their
ABI is supported. Calls through foreign bindings require an `unsafe` block.

The compiler generates C ABI adapters and compiles them with the host
toolchain. Header changes participate in native input revalidation. The
driver checks the selected header and its transitive includes before
publishing output over an existing path. Native shared-library C emission
marks explicit `export C` declarations for the platform linker.

Libclang is opened when the compiler reads a header import. The compiler
and the C-only bootstrap can build with libclang unavailable. Set
`LIBCLANG_PATH` to an installed LLVM library directory for the import probes.

Run the [compiled foreign interface probes](../tests/interop/compiled_headers.py)
from the repository root. Supply the compiled driver, an existing scratch
directory, and its archived runtime source tree.

```powershell
mise run toolchain -- python tests/interop/compiled_headers.py $candidateExe $scratchParent --runtime-root $runtimeRoot
```

The probes exercise native C and C++ calls, header edits, overload selection,
callbacks, and loose C exports. On Windows they also link the emitted C into
a DLL and call normal and packed `repr(C)` exports by value. Selected header
records, constants and macros, C++ classes and templates, and mapped C++
exception results remain part of foreign interface parity.

#### Remaining build parity

Loose sources validate import aliases and missing modules before type
checking. The driver can lower the supported operations of the root
`intrinsic` namespace through an explicit alias. Loading existing local
module directories from a loose source and lowering all qualified intrinsic
families remain open. Package manifests use the package resolver.

The installed driver can create a project and write its lockfile from
installed packages. Its `fetch` command works offline. Populate the
package cache with the exact versions named in the generated manifest
before running it. Downloading missing packages remains a parity gap.

The compiled driver links Windows x64 executables with MSVC and uses
[Zig for cross builds](native-cross.md), including static and shared
libraries. Other linker choices, arbitrary native flags, and incremental
link slots still need parity checks.

Freestanding Wasm supports C-backed builds and direct emission for a
subset of checked programs. The direct backend still lacks broad memory
and aggregate support. Mixed builds require a guest C toolchain. Cached
relinking without that toolchain remains open. WASI components can use
native adapters for custom worlds. Generated Zeo WIT bindings and
component caching remain open.

The seed runs an external generator and preserves its last image after a
generator failure. The development driver rejects external generators and
supports editable-package `zeo:template` steps. Registry build steps and
template generation caching remain open. A release snapshot still needs the
locked dependency build inputs and the per-host release gates below.

The driver comparison checks byte-preserving loads, error categories and
locations against the Rust seed. It uses four Rust diagnostics as coordinate
oracles and supplies their byte offsets to the synthetic diagnostic stage.
This stage emits the location header and primary JSON range. Snippets,
related locations, and full diagnostic schema parity remain part of the
driver and diagnostic gate. Missing files use portable wording in the
development driver and retain the caller's path. The runner also tests
unsupported package and compiler commands with the native driver copied to
its own directory and an empty executable search path. It checks that the
commands publish no files and retains both streams and exit status per run.
The [full differential harness](../benchmarks/compiler-differential.md)
remains the parity gate for the later compiler stages.

## Stages and fixed inputs

The **Rust seed** builds the first runnable Zeo-written compiler. Use that
compiler to emit the initial snapshot of the matching Zeo sources. Preserve
its generator identity and the Rust seed revision. The release bootstrap
then starts from the archived snapshot.

| Stage | Inputs and result |
| --- | --- |
| Stage 0 (C seed) | Build the archived separate C units, headers and support sources with the declared host C toolchain. The result is a runnable Zeo compiler. |
| Stage 1 (rebuilt compiler) | Use Stage 0 to build the matching locked Zeo compiler sources. Save the resulting compiler and the complete input/build record. |
| Stage 2 (next compiler) | Use Stage 1 to build those same sources under the same inputs. Save the compiler and build record independently. |

Run the shared corpus with Stage 1 and Stage 2, then use each to emit C
for the matching compiler sources into separate clean directories. Compare the
complete relative file list, unit and header bytes, support files and
deterministic build metadata byte for byte on each host. Qualify the
snapshot's regeneration independently with its declared generator and verify
that an intentionally changed stage artifact fails comparison.

Fix the source revision and file bytes, target/ABI and platform selection,
package and tool locks, native support sources, driver arguments, compiler and
linker identities, SDK and include inputs, optimization/check/float policies,
declared comptime and build-step inputs, environment allowlist, locale, and
source/path mapping. Use separate fresh output and cache directories or
explicitly disable reuse for stage comparison. Repeat from another checkout
root. Keep local paths, timings and invocation logs in the evidence receipt
outside the deterministic payload. Scope comparisons to a common declared
input tuple. Host-dependent emissions may yield distinct snapshots.

The **C snapshot** must have a versioned manifest with the compiler source
commit, generator identity and provenance, per-host inputs, flags, relative
paths and digests of every required payload file. Include all C11/C17
translation units, headers, runtime/support C, build metadata, and offline
instructions sufficient to reproduce the executable through ordinary host
build utilities. Account for every dependency needed to rebuild the matching
Zeo sources in Stage 1. Verify the manifest against the actual unpacked files
and normalize archive order and recorded timestamps and modes. Prove that a
missing or modified required file fails before it can silently change the
compiler. Use separate units per ADR 0012.

### Package a versioned C snapshot

The [snapshot packer](../scripts/bootstrap-snapshot.py) assembles one archive
per native host from a qualified host I/O bundle, a Git source revision and the
published locked Core and Std payloads. It checks that the compiler and runtime
match the emission inputs and verifies the complete package payloads against
the original compiler lock. It carries the original compiler manifest and
lock as provenance. A snapshot-only manifest and lock select Std's source-only
projection using the `bootstrap` registry identity and a newly computed
content digest. The original Std manifest's native-asset tables, published
libraries and asset checksum list are excluded from the projection. Stage 0
and Stage 1 link libuv built from the pinned source archive. Packaging
relocates the qualified units' Std runtime diagnostic locations to the
projection's identity. The manifest records the original generated file
digests and the substitutions so regeneration with the snapshot lock can
compare the complete C file set byte for byte.

The archive uses sorted relative paths, zero timestamps and ownership, mode
`0755` for directories and `0644` for files. Its manifest enumerates the
complete unpacked tree. Invocations and tool receipts stay outside the
archive. The version 1 archive index pins the host I/O manifest digests to
the CI run and its Rust seed toolchain evidence.

From the repository root, set `BUNDLE` to a staged `bundle` directory,
`BUNDLE_SHA256` to its trusted manifest digest, `REVISION` to the matching
compiler source commit, and `LOCKED_CACHE` to the hydrated cache containing
`zeo/zeo-core/0.2.7` and `zeo/zeo-std/0.2.11`.

```sh
python -B scripts/bootstrap-snapshot.py pack --bundle BUNDLE --bundle-sha256 BUNDLE_SHA256 --revision REVISION --package-cache LOCKED_CACHE --out target/snapshot
```

The packer writes `zeo-bootstrap-v1-HOST-REVISION_PREFIX.tar`, `archive.sha256`
and `manifest.sha256` in the output directory. Check both digests against the
[version 1 archive index](bootstrap-snapshot-v1.json), or obtain them through
another trusted channel for a new snapshot. Assemble the consumer release kit
from the indexed archive with the development packaging command.

```sh
python -B scripts/package-bootstrap-release.py --archive ARCHIVE.tar --out target/release-kit
```

The kit wraps the unchanged v1 archive with a CMake entry point and the source
for a Zeo bootstrap driver. Transfer the kit and publish its SHA-256 through the
trusted release channel. Follow the [offline build and installation guide](../scripts/bootstrap-release/README.md)
to build Stage 0, rebuild the locked compiler as Stage 1, and check the installed
binary using local inputs and the native C toolchain.

The [original v1 build recipe](../scripts/bootstrap-snapshot.md) remains part
of the indexed archive and serves the Python qualification path. Re-run packing
with `--regenerate-with GENERATOR` on the matching host
to re-emit and compare every generated file with the declared generator. Use a
new output directory for each run, with `mise run toolchain --` before the
Python command when testing from the development checkout.

For this snapshot, the [five-host host I/O run](https://github.com/ctxshift/zeo/actions/runs/50785847650)
emitted the compiler at `12bc5231105aca6abb0a0d64b1f502c172a16428`.
The compiler and runtime inputs are identical at snapshot source revision
`d8a701a0f25a586dbf7062ea23699bb7a64fb6ac`. Use each artifact's `h0/bundle`
and the checked `h0/manifest.sha256` to assemble the corresponding snapshot.
The earlier host I/O run qualifies the original C and libuv inputs. The
versioned archives have their own source install and fixed-point release gates.

### Qualify the current offline source distribution

Use the [self-hosted source distribution guide](../scripts/self-hosted-release/README.md)
to install a current candidate from its locked source archive and replay
the installed tools with the v1 snapshot as Stage 0. Collect the host
receipts alongside parity evidence from the same candidate commit.

### Replay the offline bootstrap through Stage 2

Dispatch `native-ci.yml` from a `bootstrap-snapshot/<candidate>` branch to run the
[C snapshot workflow](../.github/workflows/bootstrap-snapshot.yml) on Windows
x64 and Arm64, Linux x64 and Arm64, and macOS Arm64.

```sh
gh workflow run native-ci.yml --ref bootstrap-snapshot/CANDIDATE
```

To qualify the Python-free release kit on the two hosted native Arm64 runners,
set the `bootstrap_arm64` dispatch input. The workflow uses the same indexed
archive preparation and runs build, install, smoke and input-rejection checks
on Linux Arm64 and Windows Arm64. Linux runs the consumer commands in a network
namespace. Windows limits executable lookup to native build tools and system
utilities. The qualification logs and build receipts are uploaded as artifacts.

```sh
gh workflow run native-ci.yml --ref CANDIDATE --field bootstrap_arm64=true
```

For fixed-point replay, the preparation job downloads the earlier host I/O artifacts and the pinned
Std/Core release payloads. It verifies the published package archive digests
before extraction and reproduces each snapshot against both digests in the
[index](bootstrap-snapshot-v1.json). It uploads the snapshot archives and a
small replay kit with the verifier, index and shared corpus fixtures. Each
native job starts on a fresh runner with the replay kit and archives. Linux
runs the replay in a network namespace and macOS uses a process sandbox that
denies networking. The Windows replay uses the native MSVC and SDK tools with
the same restricted subprocess environment and local inputs. It can also be
run on a disconnected Windows machine.

To repeat preparation locally, place the downloaded artifacts under `BUNDLES`
as `bootstrap-host-io-HOST/h0/bundle`. Run from a checkout with the indexed
source revisions in its Git history. Omit `--package-cache` to download the
published payloads during preparation. Supply `--package-cache CACHE` to reuse
a hydrated cache that the packer will verify against the published lock.

```sh
python -E -B scripts/qualify-bootstrap-snapshot.py prepare --bundles BUNDLES --out target/prepared
```

Transfer the matching archive and the replay kit to the consumer. Run from
the kit or the project root with the system C toolchain, Python, CMake and
Ninja available. On Windows use the native MSVC developer shell or prefix the
command with `mise run toolchain --` when developing from the checkout. Use a
new short output path for each run.

```sh
python -E -B scripts/qualify-bootstrap-snapshot.py replay --bootstrap-only --archive ARCHIVE.tar --out replay
```

The replay checks the archive digest before unpacking and verifies the manifest
and every required file before running an archived script. A missing header,
native source or locked package file is reported by its relative path. Stage 0
builds the indexed C. Stage 0 emits the C used to link Stage 1 and Stage 1
emits the C used to link Stage 2. Stage 2 emits C once more to measure the
output of both rebuilt executables. Each build and the final emission use
separate verified source roots, private outputs and a package cache unpacked
from the archive. The runner checks the restricted executable search path for
Rust, Cargo, existing Zeo and Lean tools and invokes each predecessor directly.
The archived v1 builder uses `--stage0` for the predecessor argument in both
rebuilds. The top-level stage receipts show which executable each call used.

Each of the three emissions must reproduce the complete indexed C file set,
including the header. The verified snapshot manifest binds the support
sources, build recipe, locked packages, compiler sources and libuv archive.
The runner compares canonical `emission.json` records for all three emissions
and `build-inputs.json` for the Stage 1 and Stage 2 native builds. Those
records preserve actual emit, configure and build arguments with declared
root substitutions. The native build metadata includes CMake, Ninja and C
compiler digests, and the raw receipts record the matching SDK environment.
An altered header and altered metadata on a separate copy must both fail the
comparison. CI retains the C artifacts, metadata, executable digests,
executables and raw command receipts in `bootstrap-qualification-HOST`.

Stage 1 and Stage 2 each run the [shared compiler corpus](../benchmarks/compiler-differential.md)
with the development driver's output-directory syntax and explicit snapshot
runtime path. Each lane uses fresh fixtures, a fresh copy of the projected
package cache and private native build outputs. The bootstrap witnesses
require the valid check and C emission, the invalid fixture's structured
rejection, and compilation and execution of the valid fixture's emitted C
with the host C compiler and archived support
headers. The per-stage corpus receipts record all observed exits and oracle
failures. `evidence/corpus-comparison.json` compares the observations of both
stages by exit, normalized streams and output files. For linked native
outputs it compares their relative file sets and runs the existing program
oracles. It records each stage's broader oracle failures separately.
The indexed version 1 driver's unsupported test listing and proof export,
diagnostic and lowering differences, and Windows x64 native link interface
affect full CLI parity. The source-only Std projection also leaves the direct driver
link without libuv link inputs for the probe's native tests. The CMake snapshot
recipe builds and links libuv for all three compiler stages. The corpus records
these parity failures separately from failed qualification witnesses or
missing bootstrap inputs. Replay checks the complete fixture path list before
running the corpus. A missing fixture, a compiler timeout, or a compiler exit
outside the normal success and diagnostic codes fails qualification. Compiled
programs have separate exit expectations, including intentional traps.
The focused workflow passes `--bootstrap-only` to measure convergence while
reporting shared oracle failures. Omit the flag for release qualification.
By default any shared oracle failure prevents publication of the qualification
receipt. The runner checks tool digests before and after each build, including
Scoop shim targets, and compares version output for the two rebuilds.
`evidence/qualified.json` records `fixed_point` only after the bootstrap
witnesses and stage comparisons pass. `full_corpus_passed` requires every
shared corpus oracle to pass in both stages. Full corpus parity remains a
release gate even on a host that demonstrates the fixed point.

### Five-host fixed point

The [bootstrap-only replay](https://github.com/ctxshift/zeo/actions/runs/50805722473)
at `082824c9` reproduced all 54 indexed C files and headers from each of
Stage 0, Stage 1 and Stage 2 on all five hosts. Both rebuilds agreed on
deterministic metadata. Every host rejected the intentional header and
metadata changes. Stage 1 and Stage 2 executables were byte-identical on
Linux and macOS. On both Windows architectures only the PE file header
and debug directory timestamps differed.

Both rebuilt stages returned the same corpus results on each host. Each
stage failed 20 of 48 observations on Windows x64, 27 of 41 on Windows
Arm64 and 31 of 41 on each Unix host. All five receipts therefore report
`full_corpus_passed: false`. Release qualification remains open.

### Prior Stage 0 and Stage 1 results

The [five-host replay](https://github.com/ctxshift/zeo/actions/runs/50800452367)
at `066b1069` reproduced all 54 indexed C artifacts on each host. Each rebuilt
compiler passed locked checking and emitted a program that compiled and ran.
Stage 0 and Stage 1 binaries matched byte for byte on Linux and macOS. On
Windows only the PE file header and debug directory timestamps differed.
Windows used restricted tool paths and archive-only inputs without a network
sandbox.

The shared corpus recorded 20 differences in 48 observations on Windows x64,
27 in 41 on Windows Arm64, and 31 in 41 on each Unix host. These results
establish the earlier C bootstrap through Stage 1.

## Source tools on the Zeo frontend

`zeo-dev analyze FILE.zeo` checks a document without requiring an executable
entry point. For a package, pass `package.toml` with the resolver's target,
mode, lock and cache options. `--mode law` selects inline, paired and manifest
law roots through the existing resolver. The checker binds law parameters
and checks that the predicates are Boolean. Machine diagnostics carry the
frontend's byte spans. Package analysis uses physical paths so consumers can
locate the corresponding document, even when modules use the same filename.
Resolution reports malformed source and missing imported declarations at the
affected file and span, including syntax errors in closed files.
`zeo-dev index package.toml` adds physical source paths and reports visible
bindings using the resolver's ordinary visibility rules.

The compiled driver provides `fmt`, `fmt --check`, `lint`, `analyze` and
`graph` without Python. The formatter uses Zeo token spans and parsed blocks,
retains comments and literal spellings, and verifies the token stream before
writing. Package formatting validates the source root and rejects links before
changing files. Writing requires writable files with a single hard link.
Default lint checks every build target and its applicable tests before reporting
whitespace warnings. `--target` selects one target. Graph uses the same resolver
index as editor services.

The compiled driver also provides a stdio language server. Install a copy of
the compiled binary under the name `zeo-lsp` (`zeo-lsp.exe` on Windows), or run
`zeo-dev lsp`. The server uses the same compiler frontend and formatter as the
CLI. Versioned full and incremental changes use UTF-16 columns with LF, CRLF
and CR line endings. File analysis reads open buffers from memory and closed
siblings from disk. Superseded results are discarded, and cancelled requests
receive the JSON-RPC cancellation response.

The candidate supports document symbols, visible package definition sites,
semantic highlighting and formatting. Workspace errors without a source
location go to the server log. Relative manifest paths resolve from the editor
workspace root, including when the client supplies a single workspace folder
in place of a root URI. Virtual workspaces support loose and untitled analysis
and can select a manifest by its fully qualified filesystem path. On Windows,
this means a drive with a root separator or a UNC path with a server and share.
A relative package cache path resolves from the manifest directory.
`zeo.pointerBits` applies to native diagnostics. Select `zeo.target` explicitly
when a package has multiple executable targets. The default release and editor
package retain the Rust language server during cutover qualification,
including features such as hover, completion, references, rename and quick fixes.

Run from the repository root and replace `ZEO_DEV` and `ZEO_LSP` with paths to
the compiled driver and installed language server. The optional Python verifier
drives the installed executable with a restricted PATH. Omitting
`--native-server` runs the Python reference server.

```sh
ZEO_DEV fmt --check examples/verified-parity/package.toml
ZEO_DEV lint examples/verified-parity/package.toml --mode law
ZEO_LSP --mode law
python -B tools/self-hosted/verify.py --frontend ZEO_DEV --native-server ZEO_LSP --out target/native-source-tools --examples
```

In `editors/vscode`, run `npm run package -- --native-server ZEO_LSP` with an
absolute server path. This creates a separate `dist/zeo-native-PLATFORM.vsix`.
Run `npm run test:smoke -- --native` to install and test it in a disposable
editor profile.

The verifier exercises formatter idempotence, inline and paired laws,
package definition sites, same-basename files, incomplete syntax, diagnostic
recovery, incremental multi-file overlays, cancellation and the example
corpus. `--oracle RUST_ZEO` also records the pinned Rust formatter's result for
the focused input and, with `--examples`, compares layout across the corpus.
The example run fails if formatting stability fails. It records layout
differences and LSP diagnostics separately in `examples-summary.json`. On
Windows x64, all 27 examples formatted idempotently. The count rose to 31
with the optional `c-lz4` vendor sources, and all 31 formatted idempotently.
The stdio results were clean for 10 of 27 and 13 of 31. The other results
exposed missing frontend support, an integer typing disagreement, or a
package that requires an explicit target.

With the optional fixture present, the formatter matched the pinned Rust
layout on 14 of 31 files. The 18 unsuccessful language-server cases comprised
14 unsupported constructs, one integer typing disagreement and three files
requiring target selection. A separate Windows x64 check formatted a disposable
copy of all 83 compiler sources, verified that a second pass required no
changes and ran the rebuilt compiler's locked package check on that copy.

A separate Windows x64 comparison used the compiled Zeo commands and the
pinned Rust compiler. All 158 inputs were stable after one formatting pass.
The two formatters produced identical bytes for 34 inputs. Rust checking
returned the same exit status for both formatted versions in all 68 semantic
probes. In six lint comparisons, exit status, diagnostic codes, messages and
byte ranges agreed. Two of the six JSON reports matched in full. By default,
lint checks all build targets and their applicable tests. Use `--target` to
select one target.

Protocol framing, workspace snapshots and editor
packaging stay outside the bootstrap build. The packaged VS Code server and
the Rust CLI continue to have their existing release gates. Remaining
source-tool parity includes the Rust formatter's wrapping and layout rules,
diagnostic JSON field parity, the checked call
graph, editor configuration and watched files, selection of
different targets per document, local and foreign navigation, hover,
completion, rename and code actions. A malformed package can stop resolution
before semantic diagnostics are available. The server still reports syntax
diagnostics and recovered declarations for open documents. Unsaved package
analysis currently mirrors one package tree at a time. Linked sources and
editable dependencies outside that tree need a workspace-level overlay
adapter. The example corpus also records language and foreign-interface
coverage differences in the Zeo frontend.

## Scalar source verification on the Zeo frontend

The optional Python host at [tools/self-hosted/zeo_verify.py](../tools/self-hosted/zeo_verify.py)
runs `checked-proof` on an explicitly selected `zeo-dev`. The command uses
normal name resolution and type checking without requiring an executable entry
point. It exports resolved call and binding identities, checked operations,
law and contract predicates, source spans, and the digests of the source bytes
the frontend read. The host walks that checked closure, generates Lean models,
and replays the frontend and source digests before publishing successful
evidence. Ordinary compiler builds use the native toolchain and can run with
Lean absent from `PATH`.

Run from the repository root. `ZEO_DEV` is the self-built compiler and `LEAN`
is the executable from the pinned Lean 4.24.0 distribution. Export requires
Python 3.12 or newer. Suggest and check also use the pinned Lean distribution.

```sh
python -B tools/self-hosted/zeo_verify.py --frontend ZEO_DEV verify export verification/lean/tests/paired-laws/input.zeo -o target/paired-export
python -B tools/self-hosted/zeo_verify.py --frontend ZEO_DEV verify suggest verification/lean/tests/paired-laws/input.zeo --lean LEAN -o target/paired-suggest
python -B tools/self-hosted/zeo_verify.py --frontend ZEO_DEV verify check verification/lean/tests/paired-laws/input.zeo --proofs verification/lean/tests/paired-laws/proofs --lean LEAN -o target/paired-check
```

Package inputs select inline, paired and manifest law targets through the
resolver. Use `--target`, `--locked`, and `--package-cache` for explicit
package selections. A standalone paired input uses a private two-file
package and retains the standalone filenames in its selectors. `--laws`
selects scalar declarations from a schema 1 law file. `--contracts` exports
mathematical predicates, precondition witnesses and per-call obligations.
`--contracts --total` also requires the annotated function to return
successfully for every admissible input. Ordinary checking and C emission
validate contract scope and predicate sorts before erasing the clauses.
Integer predicates compare numeric values across widths and use mathematical
arithmetic. Function execution still uses checked machine arithmetic. The
foundation replay compares emitted C with a copy stripped of contracts and
law declarations. Generated function and binding names can shift because
their indices depend on the parsed declaration and binding order. The replay
canonicalizes only those identifiers before comparing the units.

The host compiles isolated proof
terms and checks theorem identity, type, module and axioms. Suggestions are
bounded and may cover only some obligations. The compiled verifier tries later
obligations after an unsuccessful scalar law search and audits each candidate
it publishes. Candidates carry a digest of the export they were checked against. Reusing a suggestion directory requires
the files to match the verifier's recorded ownership and content hashes.
Save hand-edited proof terms in a separate proof directory.

Source-law and contract audits appear in `theorem_axioms`. The separate
`translation_theorem_axioms` field records kernel-checked comparisons of
scalar definitions with the independent `Zeo.CheckedIR` interpreter. The
compiled verifier publishes the `EquivalenceProofs.lean` source it audits
during check. Translation validation's
coverage is limited to loop-free definitions with at most eight input bits,
192 serialized nodes per body and covered callees. The manifest records the
excluded definitions. Native compilation and execution exercise the emitted C
and toolchain. C translation certificates and restricted backend preservation
certificates remain Rust-side workflows, and their corresponding self-hosted
coverage is empty. The generated model proves selected program obligations
under the documented semantics and trust assumptions.

The compiled verifier records typed function signatures, source spans, resolved
project and source snapshot digests, and the exact proof artifacts in the
export manifest. The receipt includes the effective `debug`, `iteration` or
`shipping` profile and its manifest overrides. Verification requires runtime
checks. Use `--runtime-checks on` when the profile disables them. The pinned
differential compares that manifest and the export report and independently verifies each producer and raw manifest
digest. Package lockfiles and the Lean semantic modules are revalidated
before publication. Both self-hosted verification paths use the same output
lock as the Rust verifier. The Python adapter also locks an existing legacy
lock file. Each verifier checks the pinned Lean version and bundled library
root and records the live distribution's file hashes. Use the same export
and check host to replay generated candidates. Remaining proof parity
includes aggregates, matches, loans, sequences, loop and recursion
certificates, numeric intrinsics, the full suggestion search, and complete
check and suggestion report compatibility. Contract
verification stops when checked lowering cannot enumerate the callers in the
selected sources. This path does not qualify the compiler implementation.

Run the focused replay under the native C toolchain. The Rust executable is
used as a separate oracle for obligation and coverage comparisons.

```sh
mise run toolchain -- python -B tools/self-hosted/verify_proofs.py --frontend ZEO_DEV --oracle RUST_ZEO --lean LEAN --out target/self-hosted-proofs
```

## Release gates and trust

1. **Parity qualification.** Both compilers pass the shared positive, negative,
   runtime, interop, verification and source-tool corpus on applicable rows.
   Candidate editor and SDK consumer checks pass. Capture clean and warm
   self-build performance and resolve unexplained differences.
2. **C snapshot and source install.** Verify the versioned snapshot and source
   closure from a clean unpacked candidate archive on every declared host.
   Build Stage 0 and rebuild Stage 1 offline with Rust, Cargo, an existing Zeo
   executable and Lean unavailable. The package cache must be empty or seeded
   solely from the archive's recorded assets.
3. **Fixed-point qualification.** Stage 1 and Stage 2 pass the corpus and agree
   on compiler C artifacts and deterministic metadata under fixed inputs.
   Check deliberate mismatch detection. Record per-host commands, tool
   versions, file digests and corpus results for the same release source
   revision.
4. **Release cutover.** Rehearse install and rollback from clean archives.
   Record default compiler selection, Rust seed reconstruction, release
   gates in CI, and rollback to the known Rust compiler release path. Preserve
   the Rust implementation as an independent reference through acceptance,
   and preserve historical source and locked build inputs after any later
   retirement decision.

The trusted inputs include the Rust seed and its toolchain for initial
generation, the Zeo and support sources, generated C, C compiler/linker and
SDK, host build utilities, and the evidence process. Hashes establish artifact
identity and repeated stages establish agreement in that environment. A shared
bug or deliberately inherited behavior can survive both stages. Native binary
byte equality requires a separately controlled reproducible-link setup. For
example, the PE file header and debug directory can carry link timestamps even
when source, build inputs and behavior agree. Preserve raw binary digests and
linker and SDK identities to investigate differences. Independent trust claims
require independent evidence beyond this plan.
