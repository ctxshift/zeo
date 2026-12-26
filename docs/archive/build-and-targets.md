# Proposed build and target contract

## Status

This is the historical TOML/CLI proposal under Q78. Q60/Q67/Q75–Q77 supply the accepted build, identity, cache, and target policies. The sections below retain proposed capabilities and spellings; consult the [README](../../README.md) and [C interoperability guide](../reference/c-interop.md) for the implemented build driver and library artifacts. Host build steps and device ports remain planned.

Use the placeholder executable name `compiler` in these proposal examples. The
language is now named Zeo and uses `.zeo` source files. The proposed `package.toml`
and `package.lock` spellings below remain draft choices.

## Manifest schema

```toml
manifest-version = 1

[package]
name = "sample"
version = "0.1.0"
source-root = "src"

[dependencies]
support = { path = "../support" }
# Published source dependencies use an explicit source and version requirement:
# codec = { registry = "team", package = "codec", version = "1.2.3" }

[targets.app]
kind = "executable"
root-module = "app"

[targets.api]
kind = "static-library"
root-module = "api"

[profiles.debug]
optimization = "none"
debug-info = true
cross-unit-inlining = "explicit"
lto = "off"

[profiles.iteration]
optimization = "speed"
debug-info = true
cross-unit-inlining = "explicit"
lto = "off"

[profiles.shipping]
optimization = "maximum"
debug-info = false
cross-unit-inlining = "allowed"
lto = "auto"

[comptime]
max-steps = 1000000
max-memory-bytes = 67108864
inputs = ["schema/messages.json"]

[[build.steps]]
name = "generate_protocol"
entry = "build.generate_protocol"
cache = true
inputs = ["schema/messages.json"]
tools = ["protocol-generator"]
environment = ["PROTOCOL_VARIANT"]
outputs = ["generated/protocol/protocol.zeo"]

[generated-modules]
protocol = "generated/protocol"

[tools.protocol-generator]
program = "protocol-generator"
```

The comptime limits shown are illustrative configuration values, not measured defaults. The compiler should give the limiting query, instantiation chain, and observed consumption when a limit is reached. Raising a limit must not change a completed evaluation's meaning; incomplete evaluations are never successful cached results.

| Field | Proposed rule |
| --- | --- |
| `manifest-version` | Required supported integer; unknown schema versions fail explicitly |
| `package` | Required name/version/source root; paths resolve relative to this manifest |
| `dependencies` | Each alias chooses a path source or explicit published source/version requirement; ambiguous source combinations fail |
| `targets` | Named executable/static-library/shared-library artifacts; root module must resolve |
| `profiles` | Named configuration; runtime checks default on, with explicit `runtime-checks = false` independent of optimization (ADR-0035) |
| `comptime.inputs` | Read-only declared data available to target-semantic evaluation; contents and relevant paths are dependencies |
| `build.steps` | Unique names, language entry points, declared tools/inputs/environment/outputs, explicit cache policy |
| `generated-modules` | Logical module-to-generated-directory mapping; no generated/source declaration collisions |
| `tools` | Logical tool binding; resolve to a concrete executable and tracked toolchain closure before execution |

Unknown keys, duplicate target/step names, overlapping output ownership, cyclic step dependencies, and a generated directory overlapping checked-in source are errors. A step consuming another step's output acquires a dependency edge. Failed steps publish no reusable partial success. Generated output publication is atomic as a set, or represented as an equivalent committed manifest so consumers cannot observe mixed generations.

## Source membership and configuration

Ordinary modules comprise all `.zeo` files directly in their directory; subdirectories are separate modules. Files cannot depend on declaration order. Adding/removing/renaming a member file changes the module membership input. Public imports use declared dependency aliases, never an accidental filesystem search path.

The build entry `build.generate_protocol` resolves from a separate host build root, proposed as `build/`; it is compiled for the host and is not part of the target application merely because it is in the same package. Its imports must not depend on outputs it is responsible for creating.

Target selection and explicit package configuration values are semantic inputs. Propose a `[config]` table of typed scalar/list values, read through a compiler-provided comptime configuration API. A value does not change meaning based on ambient environment. Feature unification across the dependency graph is not silently enabled: two distinct resolved configurations are distinct build instances, and crossing their native type identities requires an explicit compatible boundary. The exact reusable public feature schema is deferred; ordinary TOML fields do not imply Cargo-style features.

Generated modules have stable logical identities. Content changes affect fingerprints, not their names. Removed outputs cannot remain silently available from a previous cache entry. Default output/cache locations are tool configuration rather than package identity; moving the cache should not change semantic symbols.

## Lockfile and package identity

Proposed illustrative entry:

```toml
lock-version = 1

[[packages]]
id = "codec@1.2.3:team"
name = "codec"
version = "1.2.3"
source = "registry:team"
content-hash = "sha256:<archive-content-digest>"
dependencies = []
```

The example digest is a placeholder, not a valid resolved lockfile. A real lockfile records exact source identity, resolved version/revision, content integrity, dependency edges, and dependency-alias resolution. The display `id` is not the sole canonical compiler identity.

Editable path dependencies record their resolved source relationship and keep logical identity stable across ordinary edits. Their current contents are fingerprinted when building; the lockfile must not pretend a previous digest pins uncommitted editable contents. Two published versions remain distinct type identities even if their declarations look the same. Distributing source does not require serializing generic code into a compiler-independent binary format.

Proposed commands separate dependency resolution from compilation:

```text
compiler fetch --locked
compiler build --target app --profile iteration --locked
compiler build --target app --profile shipping --machine board-m4 --locked
compiler explain --target app --profile iteration
compiler check --target app --locked
compiler test --profile debug --locked
compiler emit-c --target api --output generated-c --locked
```

`fetch --locked` downloads only the resolution already pinned. A separate explicit update command changes dependency resolution. A locked build with missing dependencies reports what must be fetched rather than unexpectedly contacting the network. `check` runs relevant semantic/comptime work but does not promise full backend validation. `emit-c` preserves separate source-file/specialization units and emits the required build metadata and headers; it is not an amalgamation command. Executable test-framework details remain library/tooling work.

## Controlled build execution

For cacheable steps, give the step read access to declared source inputs, tracked tool/runtime inputs, a controlled environment, and its output/scratch directories. Deny undeclared network, source writes, and ambient nondeterministic inputs, or report that the selected host cannot enforce the requested mode. Time, randomness, absolute host paths, and process-global settings are inputs when exposed; an untracked clock value is not a safe cached dependency.

The tool closure includes loaded compiler/runtime components and SDKs that can change results; recording only a version string or executable filename is insufficient. Read-only mounts alone do not identify all dependencies. Track file contents, existence tests, relevant directory membership, and discovered headers. Depfiles must be validated on reuse, including header removal and changed include search paths.

An unsupported isolation mechanism is not permission to label a step hermetic. The user can explicitly set `cache = false` for a step requiring uncontrolled host access. That step runs on each relevant build; downstream compilation may reuse identical output contents after it completes. Permission to execute a build step is distinct from a cache-validity claim.

## Cache and explanation contract

Each query records its stable key, actual observed inputs, output fingerprint, and dependency edges. Frontend query results, generated C, objects, and links are separate artifacts. Concurrency must coordinate publication so two equivalent specializations produce one committed cache result, not race to corrupt it. Compiler identity/schema changes invalidate incompatible compiler-internal artifacts.

| Change | Required response |
| --- | --- |
| Private body in one source file | Recheck affected body and regenerate its unit if needed; compile that C unit; reuse ordinary callers that did not observe the body |
| Recheck yields same generated C | Preserve object when its complete C/toolchain/header/debug inputs are unchanged |
| Generic body or selected impl changes | Recheck affected specializations; propagate only changed observed results |
| Public layout changes | Invalidate users of that layout, including callers allocating async frames |
| Async sharing permission changes, frame unchanged | Recheck permission-dependent uses; reject newly invalid calls even if no new object is needed |
| Reflected field or external comptime input changes | Reevaluate dependent queries and only propagate changed results |
| Toolchain/header/link script changes | Invalidate objects/links that observe them |
| Unrelated source or tool input changes | Demonstrate reuse with a recorded dependency reason |

Proposed explanation output has reason chains, for example `object codec/read: reused; generated C and toolchain inputs unchanged` and `check net/start: rerun; awaited task's transfer permission changed`. Report rechecking, C generation, object compilation, and linking separately. Avoid the misleading single word “recompiled” for all four.

Shipping optimization may widen dependencies through cross-unit inlining or LTO. Iteration mode preserves its explicit boundaries. This is a controllable tradeoff; shipping cannot be promised identical reuse after an optimizer has observed more bodies.

## Target capabilities and evidence

Every report identifies architecture, CPU/features, ABI, endianness, pointer width, SDK/sysroot, C compiler, linker, and relevant options. Suggested evidence labels are:

| Label | Minimum evidence |
| --- | --- |
| Planned | Requirements recorded; no support claim |
| Code generation validated | Representative semantic fixtures compile to objects with the selected C toolchain |
| Executable validated | Layout/link/startup fixtures run with recorded hardware or emulator details; successful linking alone is reported separately |
| Device validated | The specified firmware and conformance subset run on the named physical device |

Current status is **planned for every target**. Initial validation families remain Cortex-M and RV32; Xtensa stays in the plan. Do not imply that all STM32 or ESP32 devices share one CPU or ABI. Device/SDK details must be selected and verified before claiming a port.

Report hardware floating-point support and strict software fallback separately. Report each supported atomic width/order and whether operations are lock-free. If a core atomic primitive is unsupported, reject it rather than injecting a global lock. An explicit platform library may offer interrupt-masked critical sections or another documented alternative.

TLS, OS threads, interrupt entry conventions, volatile/MMIO access, linker scripts, startup code, stack configuration, and vendor SDK integration are explicit capabilities or integration responsibilities. C output still needs those contracts. No OS, heap, scheduler, exception runtime, or collector becomes mandatory merely because a backend helper is used.

## Validation gate

Validate manifest parsing, lock resolution, controlled steps, stable C output, stale-cache rejection, separate object reuse, and target ABI behavior before performance claims. [The benchmark plan](../core-values.md#3-fast-sound-incremental-compilation) retains its provisional two-second/5% goals; this document adds no measured result or clean-build budget.

The implemented host generator subset is described in [Host build steps](../reference/host-build-steps.md).
