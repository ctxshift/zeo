# WASI component developer experience (proposal)

Status: completed / archived proposal (2026-09-25) — see [WASI components](../reference/wasi-components.md) for the current implemented guide. This historical document captured the approved product and implementation direction alongside the [WASI 0.3 research note](../research/wasi-03-landscape.md).
Compiler, component tooling, and developer-loop work is tracked in this
repository; target-aware Core, std, and HTTP backends are tracked in the
companion `zeo-stdlib` repository.

## Product boundary

Make a **WebAssembly component** the ordinary Zeo output for a WASI project.
Target `wasm32-wasip3`, not an ambiguous `wasm` mode or a Preview 1 core module.
Support both released WASI 0.3.0 and 0.3.1 with an exact WIT world/version pin.
Offer 0.3.1 as the default only after Zeo's producer and its tested runtime
support `map<K,V>`, `implements`, and `external-id`, not merely a Preview 3
Clang target. Keep browser WebAssembly and legacy WASI 0.1/0.2 adapters as
separate, explicitly named targets.

Two starting experiences matter:

1. **Command:** a CLI tool that reads arguments, prints output, uses granted
   directories, and can make outbound requests when the host permits them.
2. **HTTP service:** a request handler exported through the WASI 0.3 HTTP
   `service` world. Its host handles listening and request delivery; the Zeo
   component handles requests, responses, and async body streams. A separate
   template can use the `middleware` world when both incoming and outgoing
   HTTP are needed. Do not reuse the 0.2 `proxy` world as a 0.3 label.

Custom WIT components are a first-class third path, not a manual C escape hatch.

## The intended developer loop

The exact manifest spelling is proposed; the behavior is the contract.

```text
zeo init hello --template wasi-command
cd hello
zeo setup wasm                 # one-time, pinned SDK/runtime installation
zeo fetch                      # resolve and lock source/WIT packages
zeo run                        # build component, run under tested Wasmtime
zeo test                       # run named tests inside the WASI target
zeo build --profile shipping   # build/wasm32-wasip3/shipping/hello.wasm
zeo component inspect          # world, imports, exports, WIT/WASI versions
```

`zeo build`, `run`, and `test` select the sole ordinary target as they do for
native projects. `--target` continues to mean **manifest target name**; a
separate `--platform` override, when needed, names the compilation platform.
There should be no user-visible `clang`, sysroot, `wasm-component-ld`,
`wit-bindgen`, or componentization command in this ordinary path. Missing
toolchain or host permissions yield one actionable diagnostic. Builds remain
offline: setup and fetch are the explicit network operations, consistent with
the current locked package model.

An illustrative target is:

```toml
[targets.app]
kind = "component"
root-module = "app"
world = "wasi:cli/command@0.3.1"
```

The command template includes an app module, a local named test, a short README
showing permission grants, and a pinned WIT/WASI version; `zeo fetch` writes
the lockfile. Its first `zeo run` prints a line without editing toolchain
paths or writing a C shim.
An HTTP template selects the 0.3 `wasi:http/service` world and supplies a
working local request example. `zeo run` for a service starts a development
server; its help and diagnostic output clearly say which address is listening.
Production hosting remains the chosen WASI host's responsibility.

Host permissions are explicit at run time, not inferred from an import or
silently granted by a build. Provide compact Zeo flags for common cases,
such as `zeo run --allow-dir ./data --allow-net api.example.com`; translate
them to the selected host's real capability model and report unsupported
grants. `zeo test` defaults to isolated fixtures, with test-specific grants
declared or passed explicitly. `zeo component inspect` shows required imports
so a deployment host can be configured before execution.

Diagnostics must distinguish a missing SDK, an unsupported target-specific
dependency, a WIT version mismatch, and a host capability denial. Each should
name the selected world and the command or manifest field that fixes it.

## Source and interface model

- **WIT is the boundary source of truth.** A target selects one world. `wit/`
  holds project-owned interfaces; versioned external WIT packages are resolved
  and locked like source dependencies. Generated Zeo bindings live in the
  build cache, remain navigable in the editor, and carry source locations back
  to WIT. A mismatched world/version is diagnosed before native linking.
- **Zeo ownership crosses the canonical ABI.** Owned WIT resources map to
  owned Zeo values; borrowed handles cannot escape their call/scope. Strings,
  lists, variants, results, and 0.3.1 maps get explicit lowering/lifting and
  checked bounds. No raw integer handles appear in public APIs. Imported and
  exported async functions, futures, and streams use Zeo's task model.
- **Completion is observable.** A 0.3 byte stream may have a separate terminal
  future carrying the final result. The API must surface read/write failure,
  cancellation, and resource release even after partial data transfer. The
  component is not allowed to drop a terminal outcome silently.
- **The host parks async work.** An async WIT export returns a Component Model
  `WAIT(waitable-set)` callback code when its Zeo task is pending. The host
  invokes the generated callback when a joined waitable completes; Zeo then
  resumes the affected task frames. Applications use `await` and structured
  scopes without writing `task.poll`/`reactor.wait` loops. The guest needs a
  small event-to-task adapter, but must not spin or run an application-owned
  pump. A direct C fixture compiled with the pinned wasi-sdk 34 and
  wit-bindgen 0.62.0, then invoked under Wasmtime 49.0.1, returned from a
  one-shot clock using this `WAIT`/callback path on Windows.
- **The portable library is genuinely portable.** Core algorithms should
  compile for wasm32 after validating their native C helpers. Hosted `std`
  and `http` need WASI-specific backends and availability checks. Their current
  Windows/Linux libuv and libcurl assets must never be linked into a WASI
  component. Preserve source-level `std` APIs where WASI semantics fit; report
  missing capabilities at compile time, or make host-dependent operations
  explicitly fallible. A WASI HTTP service uses host HTTP imports rather than
  opening a native libuv listener.

## Compiler and toolchain work

The current compiler has only Windows/Linux native assets, host-based pointer
and atomic defaults, a native `main`/executable path, and C/link orchestration
for host binaries. Its strict floating-point C runtime explicitly rejects
non-x86-64 targets and uses x86 control-register instructions. These require
target-aware changes; passing `--target-pointer-bits 32` cannot establish a
working cross target.

Use a pinned, integrity-checked WASI SDK (initial candidate: wasi-sdk 34) on
Windows x64 and Linux x64. Drive `wasm32-wasip3` explicitly, with a validated
sysroot and component linker. Keep toolchain identity, WIT resolution, world,
target features, profile, generated adapters, and host-selected native assets
in build/cache fingerprints. Check the final binary's component structure and
world imports/exports. A `.wasm` filename alone is insufficient.

Retain Zeo's checked semantics across targets. Build a wasm-specific floating
point conformance suite before enabling `f32`/`f64`; use a target-specific
implementation where the x86 floating environment is unavailable. Reject
unsupported atomics, threads, FFI, and native package assets with clear target
diagnostics instead of introducing implicit emulation. Default shipping builds
should optimize for compact components while retaining runtime checks; provide
an explicit speed tuning option after measurements justify it.

Tool versions and asset hashes should be recorded in a reproducible toolchain
selection (exact lockfile schema to settle during implementation). `zeo setup
wasm` installs them into a shared cache and `zeo doctor wasm` diagnoses drift.
An explicitly selected compatible system installation is acceptable, but it
must be identified in build metadata. Never silently fall back to the SDK's
default `wasm32-wasip1` target.

## Staged delivery and gates

| Stage | Developer-visible result | Proof |
| --- | --- | --- |
| 1. Cross-target core | `zeo build` produces a minimal component on both hosts | Component validation, world extraction, integer/ownership/error tests, float and target-capability checks |
| 2. Command loop | `init`, `setup`, `fetch`, `run`, `test`, and shipping build work without manual C steps | Fresh Windows/WSL projects, stdin/stdout, args/env, preopened files, timers, secure random, offline rebuild, actionable denial errors |
| 3. WIT interop | Custom imports/exports and owned/borrowed resources work | Zeo-to-Rust or C component integration, both directions, malformed WIT, version mismatch, cancellation and stream terminal errors |
| 4. 0.3.1 claim | Exact 0.3.1 selection passes in tested hosts | A custom fixture exercises `map<K,V>`, `implements`, and `external-id` through producer, validator, and runtime on Windows/WSL |
| 5. HTTP service | Template handles concurrent requests and streaming bodies | Local service and outbound HTTP where granted, timeouts, cleanup, load and memory tests; inspectable world imports |

Each stage records the exact Zeo, SDK, WIT, Wasmtime, and host versions. Measure
cold/warm/edit builds, component size, startup time, peak memory, and service
throughput against a frozen equivalent C or Rust component. Set numeric budgets
from that baseline; do not call the abstraction cost-free from C output alone.
Run project tests in the guest, plus separate host-only tests for portable Core.

## Approved delivery defaults

1. Default new projects to exact WASI 0.3.1 after Stage 4 passes; offer 0.3.0
   as an explicit compatibility selection. Before Stage 4, default to the
   verified 0.3.0 combination and label 0.3.1 experimental.
2. Treat managed Wasmtime as the supported `zeo run`/`test` host. Allow an
   explicitly configured other runtime only after it passes the same world and
   feature fixtures. Browser deployment is a different target.
3. Keep one public `core`/`std`/`http` API where semantics align, with separate
   target backends and explicit unsupported-capability errors. Do not promise
   that native TCP listeners, arbitrary host paths, or raw subprocesses exist
   in a restricted WASI host.
4. Use explicit one-time toolchain setup and explicit run grants. Builds stay
   offline and locked; no surprise downloads or ambient host access.
