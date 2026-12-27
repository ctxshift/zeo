# WASI 0.3 components and WIT bindings

Zeo supports building, running, serving, and inspecting WebAssembly Component
Model targets (`wasm32-wasip3`) alongside host binaries. Commands written as
`zeo …` below use the released Rust CLI. With a source distribution, use the
[installed candidate path](#self-hosted-compiler).

## Component targets and project templates

WASI component targets have a distinct `component` kind, an inferred
`wasm32-wasip3` platform, and an exactly versioned WIT world:

```toml
[targets.app]
kind = "component"
root-module = "app"
world = "wasi:cli/command@0.3.1"
```

`zeo init hello --template wasi-command` creates a `wasi:cli/command@0.3.1`
target with a pinned `zeo-std` `0.2.4` dependency, a console command, a named
test, and a README for setup, fetch, run, test, and shipping builds.
`zeo init hello --template wasi-http-command` creates an HTTP client command
targeting `zeo:http/command@0.3.1` with `zeo-std` `0.2.4`, `zeo-http` `0.2.5`,
and a separate guest test manifest. The Core and std archives are published as
immutable private releases in `ctxshift/zeo-stdlib`. Authenticate with
`gh auth login` for that repository, then `zeo fetch` downloads them without a
registry override.

## Toolchain setup

`zeo check` applies 32-bit pointer and no-shared-atomics target semantics.
The toolchain supports Windows and Linux on x64 and Arm64, and macOS on Arm64.
Run `zeo setup wasm` once to download the pinned WASI SDK 34.0, Wasmtime 49.0.1,
wasm-tools 1.259.0, and wit-bindgen 0.62.0 releases. The installer checks each
archive's size and SHA-256 before extraction and records the installed compiler,
component linker, runtime, validator, binding generator, and Preview 3 sysroot
files. `zeo doctor wasm` checks the receipt and installed files locally. Set
`ZEO_WASM_TOOLCHAIN_DIR` to choose a shared cache directory.

On Windows Arm64, WASI SDK 34 ships x64 compiler and component linker
executables, which run through Windows emulation. Wasmtime, wasm-tools, and
wit-bindgen run natively on Arm64.

For a preinstalled copy of the tested releases, run:

```sh
zeo setup wasm --sdk-dir DIR --runtime FILE --validator FILE --bindgen FILE
```

All four paths are required and their hashes are recorded. Build and run
commands never download tools implicitly, and installing Zeo itself does not
download these tools. The compiler ships the two pinned WIT source archives for offline world
resolution. The SDK and runtime are managed separately.

### Self-hosted compiler

Follow the [candidate identity check](../guides/self-hosted-cli.md#select-and-identify-the-candidate)
first. Use that installation's `bin/zeo-dev` for candidate commands. The
following POSIX examples reuse the verified `zeo_candidate` variable. On
Windows, invoke the verified `.exe` as `& $zeoCandidate`.

```sh
"$zeo_candidate" setup wasm || exit $?
"$zeo_candidate" doctor wasm || exit $?
"$zeo_candidate" init hello-wasi --template wasi-command
```

From the project directory, make the pinned packages available in
`.zeo-packages` first. The released Rust compiler can fetch missing published
packages. The installed candidate's `fetch` uses the local cache to write or
validate the lockfile. Use the same candidate to check, build, and run the
component.

```sh
"$zeo_candidate" fetch package.toml || exit $?
"$zeo_candidate" check package.toml --locked || exit $?
"$zeo_candidate" build package.toml --locked || exit $?
"$zeo_candidate" component inspect package.toml || exit $?
"$zeo_candidate" run build/app.wasm
```

For repository validation, `mise run test:rust -- --test integration wasi_` and
`mise run test:rust -- --test wasi_wit_async` exercise the Rust reference. Use the
[compiler comparison](../development/compiler-differential.md) to replay the
applicable suites with both binaries.

## Building, running, serving, and inspecting

`zeo build --platform wasm32-wasip3` compiles a `wasi:cli/command@0.3.1` target
to `build/app.wasm` by default. Zeo checks the component encoding, validates it
with wasm-tools, and verifies the Preview 3 command export before publishing the
artifact. The current backend accepts a synchronous `fn main() -> i32`. Its
guest conformance tests cover `f32`/`f64` edge cases, wide integers, ownership
and `Result` values, and checked panics on Windows and WSL. Shared atomics and
native threads are unavailable.

Raw C declarations in components require a C backend selected from the same
package's `common-sources` or `wasi-sources`. A dependency's C backend does not
authorize declarations in the application; component imports and exports use WIT
bindings. For 0.3.1 commands, Zeo uses a verified, build-local patch to SDK 34's
command startup object; see
[the SDK 34 patch record](../architecture/toolchain-internals.md#wasi-031-command-startup-with-wasi-sdk-34).
The installed SDK is unchanged, and 0.3.0 remains selectable.

For a component world whose types are not yet supported by Zeo's generated
bindings, set `wit-bindings = "native"` on its target and supply the WIT adapter
through `wasi-sources`. Zeo resolves the selected world, runs the pinned
`wit-bindgen c`, adds its generated header to the C include path, and links its
component metadata. The adapter can call Zeo `export C fn` entry points. This
mode leaves the WIT resource and async callback rules to the adapter author.

`zeo run` builds a command target and launches it with the pinned Wasmtime
runtime. It also accepts an already built `.wasm` component. Host access is
explicit at run time:

```text
zeo run --allow-dir ./data --allow-env APP_MODE=dev
zeo run --allow-dir ./assets::/input --allow-net all -- arg1
```

`--allow-dir ./data` exposes that host directory as `/data` in the guest;
`HOST::/GUEST` chooses another guest path. Repeat the flag for multiple
directories. No host directories, environment variables, or network access are
inherited by default. The pinned Wasmtime CLI can inherit the whole network with
`--allow-net all`; it cannot enforce a per-domain grant, so Zeo rejects domain
values with an explanation. Build and check never grant host access. Run
`zeo doctor wasm` if the pinned runtime is missing or its receipt changed.

For an HTTP service target selecting `wasi:http/service@0.3.0` or `@0.3.1`, run
`zeo serve` to build and start it on `127.0.0.1:8080`. Use `--addr IP:PORT` to
bind another address; `--shutdown-addr IP:PORT` adds a graceful stop socket for
tests and local automation. If the built component imports `wasi:http/client`,
`zeo serve` requires `--allow-net all`. Components that do not use the client
can serve without an outbound grant; unused WIT imports are absent from the
linked component.

After building, `zeo component inspect` validates `build/app.wasm` against the
manifest's selected WIT world and prints its SHA-256 identity, required host
imports, and exports. `zeo component inspect path/to/app.wasm --world
wasi:cli/command@0.3.1` inspects a standalone artifact. A mismatched world,
prerelease WIT version, or package without a WASI backend gets an actionable
error before deployment.

## WIT worlds and generated bindings

Project-owned WIT lives in `wit/*.wit`; dependent WIT packages can be placed in
`wit/deps/*.wit`, `wit/deps/NAME/*.wit`, or the `wit/` tree of a locked Zeo
dependency. `zeo check` and `zeo build` resolve the exact target world and its
referenced WIT packages before linking. Only selected WIT sources contribute to
the target identity, so an unrelated WIT package does not invalidate it. The
compiler carries the official
[WASI 0.3.0 WIT release](https://github.com/WebAssembly/WASI/releases/tag/v0.3.0)
archive at SHA-256
`596182ecd79311c8d010389b78b0253d54bee596254002df504ea5cf0124b894` and the
[0.3.1 release](https://github.com/WebAssembly/WASI/releases/tag/v0.3.1)
archive at SHA-256
`319d0eacc2d7abb8d5ccc44ac0e5c0d1ea0ebd8098ec83569aced46dbf9eb3e8`. Both
versions resolve offline. The SDK 34 startup patch supplies the exact 0.3.1
command export while retaining the original 0.3.0 path.

Custom worlds currently support synchronous top-level and named interface
functions with scalars, records, variants, options, and results. Records can
contain records, and record values can appear in variant payloads and
options/results. WIT `string` uses borrowed Zeo `Text` inputs and owned
`OwnedString<'static>` outputs; `list<u8>` uses borrowed `Slice<'a>` inputs and
owned `Buffer<'static>` outputs. Scalar and record lists, including records with
nested record fields, use `VectorStorage<T>` and explicitly copy elements at
the component boundary. The initial 0.3.1 map binding accepts `map<u32, u32>` as
`VectorStorage<wit.WitMapU32U32Entry>` and rejects duplicate keys at the
generated C boundary. Zeo and independent C components using this map compose
and run with independent C producer and consumer components on Windows and WSL
using the
[pinned WAC map patch](../architecture/toolchain-internals.md#component-map-composition-tool)
and Wasmtime's `component-model-map` feature. Other map key/value types remain
open. Unsupported combinations report their WIT source.

Plain-named interface imports and exports use their WIT labels as Zeo function
prefixes, so `import one: store` exposes `wit.one_get(...)`. The generated
component retains the interface's `implements` identity and any `@external-id`
annotation. Two distinct labels for the same interface compose and run with
independent C peers on Windows and WSL.

For `world hello { import add: func(a: s32, b: s32) -> s32; export run: func(value: s32) -> s32; }`,
write:

```zeo
use wit;
pub fn run(value: i32) -> i32 { return wit.add(value, 1); }
```

Zeo generates the `wit` module under `build/.zeo-wit/`, and editor navigation
opens its generated Zeo declarations. The selected WIT files determine those
declarations and the generated C adapter; neither is checked into the project.
`zeo check` reports malformed WIT and mismatched export signatures with source
locations. An imported `math` interface with `record pair` generates
`wit.MathPair` and `wit.math_add`; a public `math_add` in the root module
implements an exported `math` interface function. Generated variants map to Zeo
enums; options and results use Zeo's `Option` and `Result` types. The C adapters
convert cases explicitly and trap on invalid Zeo discriminants.

Nested lists, `list<char>`, lists of variants or resources, and arbitrary async
`future`/`stream` element types remain pending (while `future<u32>`,
`future<result<u32, u32>>`, and `stream<u8>` are supported). Owned and borrowed
WIT resource handles and scalar async WIT functions have independent C peer
coverage; see [remaining async work](wasi-async.md).
