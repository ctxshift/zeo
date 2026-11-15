# Zeo bootstrap

Zeo is a systems programming language. Its domain is [zeolang.com](https://zeolang.com),
and its repository is [ctxshift/zeo](https://github.com/ctxshift/zeo).

The bootstrap parses and checks Zeo sources, lowers checked code to C11,
and compiles and links host executables or static/shared libraries, following
[ADR 0012](docs/adr/0012-c-output-first.md) and
[ADR 0013](docs/adr/0013-multi-file-modules-with-separate-compilation.md).
The bootstrap supports numeric values, aggregates, variants, typed errors,
explicit cleanup, ownership, checked borrows, buffers, scoped arenas, constrained
generics, and bounded compile-time generation.
The [C interoperability guide](docs/c-interop.md) covers reviewed foreign calls,
explicit C layouts, packed values, exports, scalar callbacks, library builds,
and C++ exception translation.
The [direct C++ import guide](docs/cpp-interop.md) covers selected header imports,
optional libclang setup, opaque owners, and safe binding wrappers.
The [runtime interface guide](docs/runtime-interfaces.md) describes explicit
borrowed data/table views and explicit region-stored owners with bound associated
types and checked lifetimes. See [explicit closures](docs/closures.md) for capture,
invocation, and storage rules.
The [async guide](docs/async.md) covers caller-owned frames, cancellation, and scoped completion.
See [CPU workers](docs/cpu-executor.md) for explicit parallel execution,
[static storage](docs/static-storage.md) for tables and checked shared state, and
[host build steps](docs/host-build-steps.md) for controlled module generation.
The executable [resource-region example](examples/region_owners.zeo) combines
the ownership, lifetime, error, collection, and allocation rules; the integration
suite covers the remaining numeric and value cases and their rejected counterparts.
The [generics and comptime example](examples/generics_comptime.zeo) combines
schemas, generated records/functions, associated items and defaults, generic
methods/operators, and compile-time evaluation. It exits with code 42 in debug
and optimized builds, including with runtime checks disabled.

## VS Code

The [Zeo extension](editors/vscode/README.md) adds live compiler diagnostics,
completion, hover, navigation, references, guarded rename, compiler quick fixes,
semantic and syntax highlighting for `.zeo` files.
Windows x64 and Linux x64 packages bundle the language server and run without a separate
Rust, Node, C toolchain or Zeo installation. Its README covers local packaging,
trust settings, target selection and isolated editor tests.

The [language server design](docs/language-server.md) describes shared analysis.
See the extension's [support matrix](editors/vscode/README.md#supported-hosts-and-versions)
and the recorded [editor performance baseline](benchmarks/lsp.md).

## Toolchain

| Component | Bootstrap version |
| --- | --- |
| Implementation language | Rust, edition 2024; serialization and SHA-256 dependencies pinned in `Cargo.lock` |
| Rust compiler | `rustc 1.91.1 (ed61e7d7e 2025-11-07)` |
| Cargo | `1.91.1 (ea2d97820 2025-10-10)` |
| Validated C compilers | MSVC `19.44.35222` for x64; GCC `11.4.0` on Ubuntu x64 under WSL |
| C dialect / options | C11; MSVC `/std:c11 /TC`, GCC/Clang `-std=c11 -pedantic-errors`; optimization follows the selected profile |
| Validated hosts | Windows x86-64 and Ubuntu x86-64 under WSL |

`.mise.toml` pins Rust (including rustfmt and Clippy) and Bees; run `mise install`
to install them. `rust-toolchain.toml` keeps direct rustup/Cargo use on the same
Rust version and components; update both files together when upgrading Rust.
Use a C11-capable C toolchain. On Windows the Visual Studio C++ build
tools and Windows SDK can provide both the Rust host linker and the C compiler.
The `test`, `bench`, `run`, and `toolchain` mise tasks configure installed x64
MSVC tools automatically. Zeo also discovers installed x64 MSVC tools for native
builds started from an ordinary Windows shell. A prebuilt Zeo compiler does
not require a Rust installation to compile `.zeo` programs.

From an ordinary PowerShell session with Zeo on `PATH`:

```powershell
zeo run --profile iteration
```

When `CC` is unset and `cl` is absent from `PATH`, the first native build locates
Visual Studio C++ Build Tools and captures its compiler, linker, header, and SDK
paths. Zeo caches that setup at
`%LOCALAPPDATA%\Zeo\toolchains\msvc-x64.json`. Later invocations validate the
cached paths and reuse them without starting the Visual Studio setup script;
missing paths trigger rediscovery. Delete that file to select a newer installation
while the older one still exists. `ZEO_TOOLCHAIN_CACHE_DIR` can relocate this
cache; it is separate from a project's `--cache-dir` build artifacts. `zeo env
powershell` remains available when other tools in the current shell also need
the MSVC environment.
If discovery fails, install the Desktop development with C++ workload and
Windows SDK. On Unix, use the existing `CC` setting or `cc` on `PATH`.

### Selecting the C compiler

Set `CC` to one executable name or path. An explicit `CC` or a `cl` already on
`PATH` bypasses automatic discovery. On Unix the default is `cc`. The driver uses MSVC options for executables named
`cl` or `clang-cl` (including `.exe`); other names use GCC/Clang-style options.
An explicit `CC` is always honored; an empty value is an error. Paths with
spaces work without embedding quotes in the value. Shell command strings,
extra arguments in `CC`, and `CFLAGS` are not supported by this bootstrap.

```powershell
# Optional alternatives to the platform default:
$env:CC = 'clang'
$env:CC = 'C:\Program Files\LLVM\bin\clang.exe'
```

```sh
CC=gcc cargo test --locked
```

The project does not impose a particular C compiler version. The selected
compiler must compile and link the generated C11 and provide the host headers
and libraries. Generated C checks for a host with a C `int` that can represent
`i32`. MSVC and GCC have been exercised end to end; Clang and other targets
remain unvalidated.

Large native compiler, linker, and archiver invocations use temporary response
files to stay within host command-line limits. Argument order and profile flags
remain the same; response files support paths containing spaces and Unicode.
MSVC builds batch dirty C units through its built-in `/MP` scheduler, using up
to eight available logical processors. Single-unit edits and other C drivers
keep individual invocations. Linking waits for successful compilation, and
candidate objects are published only after toolchain validation.

## Rust development checks

### Source layout

- `src/arithmetic/`: integer and floating representations, exact literals, and
  explicit numeric conversions.
- `src/runtime/`: C helper templates embedded into generated translation units.
- `src/memory/`: byte capabilities and typed resource-slot definitions.
- `src/generics.rs` and `src/generics/`: interface contracts, abstract template
  checking, and concrete static specialization.
- `src/comptime.rs` and `src/comptime/`: bounded scalar evaluation and tracked inputs.
- `src/reflection.rs` and `src/reflection/`: typed schemas and record/function builders.
- `src/syntax.rs` and `src/aggregate.rs`: parsing and aggregate types.
- `src/check.rs` and `src/check/`: type checking, statement flow, initialization,
  and deferred cleanup.
- `src/c.rs` and `src/c/`: C lowering; `project.rs`, `packages.rs`, `config.rs`, `cache.rs`,
  and `toolchain.rs`: source discovery and native build orchestration.

### Precommit

Install the pinned tools with `mise install` and the editor development
dependencies with `npm --prefix editors/vscode ci`, then run:

```sh
mise run precommit
```

This checks formatting with `cargo fmt --all -- --check` and runs
`cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`.
It also typechecks and bundles the TypeScript editor client. All checks must
pass. Clippy covers the compiler and test code; warnings fail
the task. Rustfmt and Clippy are included in the pinned `rust-toolchain.toml`,
so contributors use the same versions and the default Rust formatting and lint
rules. The checks do not rewrite source files or update `Cargo.lock`.

Use `mise run fmt` to apply formatting, or `mise run fmt:check` and
`mise run clippy` to run either check individually. Run the tests separately:

```sh
mise run test
mise run test -- --test programs builds_and_runs_a_minimal_program
```

These work from an ordinary terminal with the C toolchain installed. For other
commands needing that environment, use `mise run toolchain -- COMMAND ...`.
See [benchmark instructions](benchmarks/README.md) for `mise run bench`.

## Build and run

`zeo --help` lists the available commands; `zeo COMMAND --help` shows command
options, and `zeo --version` identifies the compiler release. If two local
binaries report the same version but handle a manifest differently, run
`zeo --build-info` (or `zeo-lsp --build-info`) to compare their manifest parser
IDs and executable paths. Rebuild the local release binaries with
`cargo build --locked --release --bin zeo --bin zeo-lsp`; rebuild and reinstall
the VSIX for editor changes.

`zeo check package.toml` typechecks every manifest target without a C compiler
or an executable output. `--target NAME` checks one target. `zeo lint
package.toml` adds warnings for trailing whitespace and indentation tabs;
`--deny-warnings` makes warnings fail CI. Both commands accept
`--diagnostic-format=json`. Packages with host build steps still require a full
build because their generated source must first be produced.

`zeo fmt` formats the current package; `zeo fmt --check` is a read-only CI gate.
It applies the [Zeo formatting style](docs/formatting-style.md), including
four-space indentation, block layout, and multiline lists. It preserves Zeo
tokens except for safe trailing commas, and preserves comment and literal text.
Pass a source file or directory to format only that path. The formatter does not
follow symlinks.

To start a standalone package, run `zeo init DIRECTORY` (or `zeo init` in an
empty current directory). This creates `package.toml`, an `src/app` executable
with an imported `app.math` module and console output, a compatible versioned
`zeo-std` dependency, a `.gitignore`, and a short project README. Run
`zeo fetch package.toml` once to download `zeo-std` and `zeo-core` and write
`package.lock`; commit that lockfile and use `--locked` for reproducible builds.
The destination must be new or empty; initialization never overwrites existing
files. The generated README shows how to select the `app` target and where build
artifacts go. A C11 toolchain is still required for `zeo build`.

For short unit tests, add a named `test` declaration to the implementation file;
for a larger suite, use an exactly paired `<stem>_test.zeo` sibling. See the
[test layout guide](docs/testing.md) and its runnable fixture.
For integration tests, declare an executable target with
`integration-test = true` and a root module distinct from implementation
targets. Existing executable `test_*` targets remain supported. A target module may
contain named declarations such as `test "parses an empty path" { ... }` without
a `main` function. Each declaration runs independently and has an implicit
`Result<void, i32>` return: reaching its closing brace succeeds, while
`return Result.Err(code)` or `try` on an error fails. Deferred cleanup runs
before a propagated failure; the failing `try` site is reported. Test bodies
are excluded from ordinary builds. Use `use std; try std.testing.expect(...)`
in hosted projects. Bare `test.expect(condition)` is rejected; the fallible
helper runs deferred cleanup. `zeo check` and editor
diagnostics check named test bodies even when the target has no `main` function.
Legacy test targets with `fn main() -> i32` continue to run.
`zeo test package.toml --list` shows discovered cases; `--target NAME` selects
a target, `--filter TEXT` selects matching case names,
and `--profile iteration` selects optimized builds. Test executables and their
cache live under `build/tests/`. A compile failure never runs an older test
executable. Runtime failures point to the named declaration or legacy `main`;
compile errors retain their exact source spans.

`zeo build` in a package directory selects its sole ordinary target (or sole
executable alongside libraries), uses the `iteration` profile, and writes
`build/TARGET` (or `.exe` on Windows). `zeo run` uses the same defaults and
launches the executable. Use `--target NAME` when there are multiple apps,
`--profile debug` for an unoptimized build, or `--profile shipping` for a
shipping build. Arguments after `--` go to the
program; its exit status is returned. A failed build never runs an old output.

For `zeo build`, the executable is at `build/app.exe` on Windows for an `app`
target, and generated C, objects, link records, and reusable images are
under `build/.zeo-cache/`. `--cache-dir DIR` moves that persistent cache; it does
not move the executable. `zeo emit-c package.toml -o DIR` writes a separate C
output directory. `zeo test` uses `build/tests/` for test executables and its
cache. Run `zeo build --explain` to see a short reuse summary and paths,
followed by per-unit reasons.

For a quick compile-and-run from the repository root:

```powershell
mise run run tests/fixtures/minimal.zeo
mise run run "path with spaces/main.zeo" --profile iteration
```

The task refreshes the release build of the Zeo compiler, compiles the file to
`build/run/program.exe` (or `build/run/program` on Unix), and runs it only if both
builds succeed. It returns the program's exit code, so the minimal example returns
42 and mise reports that nonzero status. `mise run run` defaults to the `debug`
profile; direct `zeo build`, `zeo run`, and `zeo serve` commands default to
`iteration` (including single-file builds), while `zeo emit-c` and `zeo test`
default to `debug`. `--profile iteration` or `--profile shipping` selects optimized builds. Runtime
checks stay enabled. On Windows the task loads an installed x64 Visual Studio C++
toolchain automatically when needed; on Unix it uses `CC` or the default `cc`.
Run one invocation at a time because the task shares its output executable.

To configure the current **Nushell** session once and then invoke Zeo directly:

```nu
mise run env | from json | load-env
./target/release/zeo.exe build ./tmp/hello.zeo -o ./tmp/hello.exe --profile iteration --timings
```

The environment task exports the Windows C toolchain settings as JSON; `load-env`
applies them to the calling shell. Running `mise run env` alone only prints the
settings because a child process cannot modify its parent's environment. On Unix,
the task returns an empty record and keeps the existing compiler environment.
This setup does not build Zeo; build the release compiler first if needed. Direct
invocations avoid mise, PowerShell startup, and Cargo overhead on each compile.
`--timings` measures compilation phases, excluding the one-time shell setup.

From the repository root, in the configured toolchain environment:

```powershell
cargo build --locked
New-Item -ItemType Directory -Force build
cargo run --locked -- build tests/fixtures/control_flow.zeo -o build/program.exe
./build/program.exe
$LASTEXITCODE # 42
```

The CLI accepts `zeo build SOURCE -o OUTPUT` and
`zeo emit-c SOURCE -o OUTPUT`. `emit-c` exposes checked C without invoking a C
compiler, for inspection or independent compilation. Output directories must
already exist. Build staging uses a temporary directory in the cache;
the executable is published only after successful C compilation. A
failed build leaves an existing output untouched, so callers must check the
compiler's exit status before running it. Neither command can overwrite its
source file. CLI and compilation failures return status 1 and diagnostics on
stderr; source diagnostics use `path:line:column: error: message`.

### Directory modules

`zeo build path/to/app -o program.exe` builds a directory module. All `.zeo`
files directly in a module directory are members; subdirectories define other
modules. `use math;` loads `app/math`, and `use util.math as calc;` loads
`app/util/math` with the file-local alias `calc`. Import paths resolve from the
input source root, including imports in submodules. Calls use `math.answer()`
or `calc.answer()`. A bare call can refer to any module-visible function in the
same directory, independent of file or declaration order.

Functions default to module visibility. `pub fn` permits imported access;
`private fn` is visible only in its source file. File-private functions can
share names across files, and a file's private declaration shadows a shared
module declaration of the same name. Import cycles are rejected. The root
module must contain exactly one `main` function with the entry signature.

Each source file produces an independently compiled C/object unit. Symbols use
logical module/declaration names (and filenames for private declarations), and
each unit declares only its own functions and the functions it calls. A private
implementation edit does not change an unobserving caller's generated C.
`zeo emit-c path/to/app -o generated` writes these units to a new directory.
For an isolated single-file input, `emit-c` retains the single-output-file form;
if that file imports other modules, it also requires a new output directory.
The explicit single-file mode loads just that root file, for standalone examples.

### Persistent builds

Builds store separate checked-program, generated-C, object, and link artifacts
in `.zeo-cache` beside the requested executable. Use `--cache-dir DIR` to
choose another cache and `--explain` to report checking, C-content reuse, object
compilation/reuse, and linking/reuse with their input reasons. For example:

```text
zeo build app -o build/app.exe --cache-dir build/cache --explain
```

Successful checked results depend on source contents, module membership, and
the Zeo compiler executable. Source changes recheck the program; identical
generated caller C can still reuse caller objects after a private body edit.
Generated C is recomputed and compared, not assumed reusable merely because
checking was cached. Artifacts have SHA-256 integrity records; a missing or
damaged artifact is rebuilt. Link inputs are persisted separately. A cache lock
prevents concurrent writers and is released by the OS when the process exits;
a competing build waits, then reuses the published artifacts. Final output publication is
atomic and failed builds preserve an existing executable.

Native reuse is currently validated for the normal Windows MSVC installation
layout with explicit `INCLUDE` and `LIB` paths. Content fingerprints cover its
compiler/tool binaries, include and library search trees (including directory
membership), selected runtime DLLs, environment, driver implementation, and
options. Tool inputs are verified again before new artifacts are published.
Ambient `CL`/`_CL_` flags are rejected. Unknown driver layouts and other compiler
families build normally with native reuse disabled; they still benefit from
cached successful checks. These conservative toolchain scans are intentionally
broader than actual header/library reads. Each scan reuses directory enumeration
metadata and hashes file contents with up to eight workers, then combines results
in stable path order. Both validation passes retain full content checks; timestamps
are not used to skip hashing. See [toolchain validation measurements](benchmarks/toolchain-validation.md)
for measured latency and remaining corpus limitations. Persistent caches currently
have no automatic eviction policy.

Programs with generic specializations use one native object per function.
Equivalent type/value applications share a canonical specialization across
importing modules. Object reuse depends on the emitted body, referenced types
and selected function symbols, compiler identity, profile, and toolchain inputs.
Changes to defaults or implementations rebuild their changed objects and relink;
unchanged callers remain reusable. Lifetime names do not enter native type keys.
`--explain` reports specialization compilation and reuse separately.
Source-oriented `emit-c` output still groups functions by source file.

### Targets and profiles

Build a manifest with `zeo build package.toml -o build/app.exe --target app
--profile iteration --explain`. Imports resolve from the package's source root;
the selected target identifies the module containing `main`. A sole target is
selected automatically. The supported manifest subset is:

```toml
manifest-version = 1
[package]
name = "sample"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
[profiles.iteration]
optimization = "speed"
debug-info = true
cross-unit-inlining = "explicit"
lto = "off"
```

| Profile | Optimization | Debug information | Cross-unit optimization |
| --- | --- | --- | --- |
| `debug` | `/Od` or `-O0` | On | Separate units, LTO off |
| `iteration` (default for `build`/`run`/`serve`) | `/O2` or `-O2` | On | Separate units, LTO off |
| `shipping` | `/O2` or `-O3` | Off | `/GL` + `/LTCG`, or `-flto` |

Profile sections are optional and default to this table. Each supports
`debug-info`; shipping additionally supports `lto = "off"` instead of `"auto"`.
The optimization spellings are `none`, `speed`, and `maximum`, respectively;
cross-unit-inlining is `explicit` for debug/iteration and `allowed` for shipping.
Unsupported keys, profile names, conflicting profile boundaries, and unknown
manifest versions fail explicitly. Manifests support `executable`,
`static-library`, `shared-library`, and `component` targets, `[dependencies]`,
`package.lock`, and `[build-steps]` (`docs/host-build-steps.md`); arbitrary
build scripts and freestanding machine targets remain future work. `--profile`
also works for direct source inputs (`zeo emit-c` defaults to `debug`; `zeo build`
defaults to `iteration`).

WASI component targets have a distinct `component` kind, an inferred
`wasm32-wasip3` platform, and an exactly versioned WIT world. For example:

```toml
[targets.app]
kind = "component"
root-module = "app"
world = "wasi:cli/command@0.3.1"
```

`zeo init hello --template wasi-command` creates a `wasi:cli/command@0.3.1`
target with a pinned `zeo-std` 0.2.4 dependency, a console command, a named test,
and a README for setup, fetch, run, test, and shipping builds (`--template
wasi-http-command` creates an HTTP client command targeting
`zeo:http/command@0.3.1` with `zeo-std` 0.2.4 and `zeo-http` 0.2.5). The Core
and std archives are published as immutable private releases in
`ctxshift/zeo-stdlib`. Authenticate with `gh auth login` for that repository,
then `zeo fetch` downloads them without a registry override.

`zeo check` applies 32-bit pointer and no-shared-atomics target semantics.
Run `zeo setup wasm` once to download the pinned WASI SDK 34.0, Wasmtime
49.0.1, wasm-tools 1.259.0, and wit-bindgen 0.62.0 releases. The installer checks each archive's
size and SHA-256 before extraction and records the installed compiler, component
linker, runtime, validator, binding generator, and Preview 3 sysroot files. `zeo doctor wasm`
checks the receipt and installed files locally. Set `ZEO_WASM_TOOLCHAIN_DIR`
to choose a shared cache directory. For a preinstalled copy of the tested
releases, run `zeo setup wasm --sdk-dir DIR --runtime FILE --validator FILE --bindgen FILE`;
all four paths are required and their hashes are recorded. Build and run
commands never download tools implicitly.
Installing Zeo itself does not download these tools. The compiler embeds only
the two pinned WIT source archives (about 52 KiB total) so world resolution
works offline; it does not embed the SDK or runtime.

`zeo build --platform wasm32-wasip3` compiles a `wasi:cli/command@0.3.1`
target to `build/app.wasm` by default. Zeo checks the component encoding,
validates it with wasm-tools, and verifies the Preview 3 command export before
publishing the artifact. The current backend accepts a synchronous
`fn main() -> i32`. Its guest conformance tests cover
f32/f64 edge cases, wide integers, ownership and Result values, and checked
panics on Windows and WSL. Shared atomics and native threads are unavailable.
Raw C declarations in components require a C backend selected from the same
package's `common-sources` or `wasi-sources`. A dependency's C backend does not
authorize declarations in the application;
component imports and exports use WIT bindings. For 0.3.1 commands, Zeo uses a
verified, build-local patch to SDK 34's command startup object; see
[the patch record](docs/wasi-sdk-command-patch.md). The installed SDK is
unchanged, and 0.3.0 remains selectable.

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
inherited by default. The pinned Wasmtime CLI can inherit the whole network
with `--allow-net all`; it cannot enforce a per-domain grant, so Zeo rejects
domain values with an explanation. Build and check never grant host access.
Run `zeo doctor wasm` if the pinned runtime is missing or its receipt changed.
For an HTTP service target selecting `wasi:http/service@0.3.0` or `@0.3.1`, run `zeo serve`
to build and start it on `127.0.0.1:8080`. Use `--addr IP:PORT` to bind another
address; `--shutdown-addr IP:PORT` adds a graceful stop socket for tests and
local automation. If the built component imports `wasi:http/client`, `zeo serve`
requires `--allow-net all`. Components that do not use the client can serve
without an outbound grant; unused WIT imports are absent from the linked component.
After building, `zeo component inspect` validates `build/app.wasm` against the
manifest's selected WIT world and prints its SHA-256 identity, required host
imports, and exports. `zeo component inspect path/to/app.wasm --world
wasi:cli/command@0.3.1` inspects a standalone artifact. A mismatched world,
prerelease WIT version, or package without a WASI backend gets an actionable
error before deployment.

Project-owned WIT lives in `wit/*.wit`; dependent WIT packages can be placed
in `wit/deps/*.wit`, `wit/deps/NAME/*.wit`, or the `wit/` tree of a locked Zeo
dependency. `zeo check` and `zeo build` resolve the exact target world and its
referenced WIT packages before linking. Only selected WIT sources contribute
to the target identity, so an unrelated WIT package does not invalidate it.
The compiler carries the official [WASI 0.3.0 WIT release](https://github.com/WebAssembly/WASI/releases/tag/v0.3.0)
archive at SHA-256 `596182ecd79311c8d010389b78b0253d54bee596254002df504ea5cf0124b894`
and the [0.3.1 release](https://github.com/WebAssembly/WASI/releases/tag/v0.3.1)
archive at SHA-256 `319d0eacc2d7abb8d5ccc44ac0e5c0d1ea0ebd8098ec83569aced46dbf9eb3e8`.
Both versions resolve offline. The SDK 34 startup patch supplies the exact
0.3.1 command export while retaining the original 0.3.0 path.

Custom worlds currently support synchronous top-level and named interface
functions with scalars, records, variants, options, and results. Records can
contain records, and record values can appear in variant payloads and
options/results. WIT
`string` uses borrowed Zeo `Text` inputs and owned `OwnedString<'static>`
outputs; `list<u8>` uses borrowed `Slice<'a>` inputs and owned
`Buffer<'static>` outputs. Scalar and record lists, including records with
nested record fields, use `VectorStorage<T>` and explicitly copy elements at
the component boundary. The initial 0.3.1 map binding accepts
`map<u32, u32>` as `VectorStorage<wit.WitMapU32U32Entry>` and rejects duplicate
keys at the generated C boundary. Zeo and independent C components using this
map compose and run with independent C producer and consumer components on
Windows and WSL using the [pinned WAC map patch](docs/wac-map-tooling.md) and
Wasmtime's `component-model-map` feature. Other map key/value types remain
open. Unsupported combinations report their WIT source.
Plain-named interface imports and exports use their WIT labels as Zeo function
prefixes, so `import one: store` exposes `wit.one_get(...)`. The generated
component retains the interface's `implements` identity and any `@external-id`
annotation. Two distinct labels for the same interface compose and run with
independent C peers on Windows and WSL.
For `world hello { import add: func(a: s32, b: s32) ->
s32; export run: func(value: s32) -> s32; }`, write:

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
implements an exported `math` interface function. Generated variants map to
Zeo enums; options and results use Zeo's `Option` and `Result` types. The C
adapters convert cases explicitly and trap on invalid Zeo discriminants.
Nested lists, `list<char>`, lists of variants or resources, and arbitrary
async future/stream element types remain pending (while `future<u32>`,
`future<result<u32, u32>>`, and `stream<u8>` are supported). Owned and borrowed
WIT resource handles and scalar async WIT functions have independent C peer
coverage; see [remaining async work](docs/wasi-async-open-issues.md).

All profiles run the same compile-time semantic checks. Optimizations alone do
not disable runtime safety checks. Set `runtime-checks = false` in any profile,
including debug, to explicitly omit implicit dynamic guards:

```toml
[profiles.shipping]
runtime-checks = false

[profiles.debug]
runtime-checks = false
```

For either a source file or a manifest, `--runtime-checks on|off` overrides the
selected profile in both `build` and `emit-c`:

```text
zeo build main.zeo -o app --profile shipping --runtime-checks off
zeo build package.toml -o app --profile debug --runtime-checks off
```

Checks default to **on**. With checks off, violating an implicit arithmetic
precondition (overflow, zero divisor, or invalid shift count) is undefined
behavior; neither wrapping nor a panic is guaranteed. Explicit `std.num.checked_*`,
`std.num.wrapping_*`, and `std.num.saturating_*` operations keep their contracts and
failure behavior. Type checking and literal-range diagnostics remain enabled.
The option does not change floating-point accuracy, error returns, or cleanup.
Future implicit bounds and other dynamic safety guards will use the same
setting. This option does not by itself provide microcontroller or freestanding
target support. `--explain` reports the effective setting; changing it invalidates
native output, and generated C preserves it for independent compilation.

Current source diagnostics retain original locations;
generated C has function-level `#line` mappings. Full statement-level debugger
stepping is not yet implemented. MSVC debug builds keep integrity-checked PDBs
in the cache, with their absolute paths embedded in the executable; retain the
cache for debugging. GCC embeds debug information in the executable.

`--explain` identifies source membership/content, compiler, generated C,
toolchain, and profile changes separately. Changed inputs cause checking or
native work; an unchanged downstream C artifact can still preserve object reuse.
Profile changes affect object/link fingerprints without changing type checking.

### Locked source packages

Manifest dependencies use file-local import aliases:

```toml
[dependencies]
support = { path = "../support" }
codec_v1 = { registry = "team", package = "codec", version = "1.0.0" }
codec_v2 = { registry = "team", package = "codec", version = "2.0.0" }
```

`use support;` makes the dependency available as a package namespace:
`support.testing.expect(...)` resolves the public `expect` function in its
`testing` module. If the dependency has `.zeo` files directly in its source
root, the same import also exposes their public declarations as
`support.answer()`. `use codec_v1.read as reader;` imports only the `read`
submodule. The leading dependency alias selects the package and takes
precedence over a same-named local module. Only declared dependencies are
available, and imported declarations must be public. Package imports are
explicit in each source file; hosted `std` is not imported automatically.
Packages may declare `namespace = "core"` under `[package]` to import their
own public modules with `use core;`. This lets Core tests call
`core.testing.expect(...)` without depending on hosted `std`. Hosted packages
can likewise expose their own namespace, such as `use std;` and
`std.testing.expect(...)`.
Compiler operations also require a package namespace: write `use core;`
with `core.mem.len(...)` in Core, or `use std;` with `std.mem.len(...)` in
hosted code. This applies to `num`, `text`, storage, async, and other intrinsic
families. A bare call such as `mem.len(...)` is a compile error. An explicit
module alias is available: `use std.mem as mem; mem.len(...)`. The snippets
below that call `std.*` assume `use std;` at the top of the file. A standalone
source file can import the compiler's `std` intrinsic namespace; a manifest
project declares the `std` dependency to use its Zeo library modules.

Published packages live in a source store. Install payloads at
`STORE/REGISTRY/PACKAGE/VERSION/package.toml`, with the manifest's source root
beside it. Each dependency package has a `package.toml`; library packages may
omit targets. Source names and versions must match their requested coordinates.
Packages can declare `minimum-compiler-version = "0.2.0"` under `[package]`.
Zeo checks this version floor before loading package source, so the compiler
and library can release independently.
The version floor cannot distinguish two development builds with the same
package version. An unknown manifest field may mean a misspelling or a stale
binary; the diagnostic points to `--build-info` for that check.
Versions currently require exact `major.minor.patch` values; version ranges
are not yet implemented. `zeo fetch` downloads missing `.tar.gz` source archives
and writes the lockfile. First-party `zeo` packages come from `zeo-stdlib`
GitHub Releases: the `PACKAGE-vVERSION` tag contains
`PACKAGE-VERSION.tar.gz`. Archives have `package.toml` and the source root at
their top level, with an optional `wit/` tree. If the release repository is private, install GitHub CLI,
run `gh auth login` with an account that has read access, then use `zeo fetch`.
Zeo tries the public URL first and uses `gh release download` for a private
asset. Use `--github-repo OWNER/REPO` when the library lives in another GitHub
repository. Other registries require `--registry-url HTTPS_BASE`, which
serves `REGISTRY/PACKAGE/VERSION.tar.gz`; an HTTP base is also accepted for
local development.

The private `ctxshift/zeo-stdlib` 0.2.0 Core, std, and HTTP previews were
verified with fresh independent consumers on Windows x64 and WSL Linux x64.
Each consumer fetched locked release archives and passed its named tests and
iteration and shipping runs. The [preview release record](https://github.com/ctxshift/zeo-stdlib/blob/main/docs/releases/0.2.0-preview.md)
lists the release tags and archive hashes; access requires membership in the
private repository. With that access and `gh auth login`, repeat the proof
from the `zeo-stdlib` checkout with
`python scripts/smoke-preview.py --published` on each host.

```text
zeo fetch package.toml --package-cache STORE
zeo build package.toml -o build/app.exe --package-cache STORE --locked
```

The default store is `.zeo-packages` beside the root manifest. `zeo lock`
resolves sources already installed there without network access. Both commands atomically write
`package.lock`. When a lock already exists, `zeo fetch` verifies its source
bytes and does not update it. Builds never change resolution or access the network; a missing
lock, missing installed dependency, changed alias/source relationship, or damaged
published payload is an error. Every manifest with dependencies requires a lock;
`--locked` also requires one for dependency-free manifests.

The TOML lock records package source/name/version, dependency-alias edges,
editable path relationships relative to the root package, and published payload
SHA-256 integrity. Integrity covers relative file/directory names and bytes in
`package.toml`, the complete source-root tree, and an optional `wit/` tree; links and external payload paths
are rejected. Loaded published module membership and source bytes are checked
against that snapshot before compilation. Published packages cannot depend on
editable paths. Dependency cycles are rejected even before loading imports.

Packages can list C translation units under their source root:

```toml
common-sources = ["src/native/portable.c"]
native-sources = ["src/native/host-shim.c"]
wasi-sources = ["src/native/wasi-shim.c"]
```

Zeo compiles `common-sources` for either target with its selected C toolchain.
It adds `native-sources` for hosts or `wasi-sources` for components, excluding
host native archives from components. Sources cannot appear in both the common
and target-specific lists. A package with host native code must declare a WASI
backend before a component can depend on it.
Each source retains its
original directory for local C includes. The published payload hash covers its
source-root tree, including C files and adjacent headers. When the native
toolchain has a validated identity, unchanged package inputs reuse compiled
objects and their link. Other toolchains recompile the C sources on each build.
Prebuilt objects or static libraries can instead be selected for each supported
host. Place the files under the package source root and declare their link
inputs in dependency order:

```toml
[native-assets.windows-x64]
link-inputs = ["src/native/windows/shim.lib"]
[native-assets.linux-x64]
link-inputs = ["src/native/linux/libshim.a"]
```

The selected inputs propagate through dependencies into ordinary `build`,
`run`, and `test` commands. Published package locks cover their exact bytes;
missing host entries and changed assets fail before linking. The source archive
can include the recipes used to produce these assets.
The independent [stdlib preview smoke test](https://github.com/ctxshift/zeo-stdlib/blob/main/scripts/smoke-preview.py)
fetches and locks the hosted and HTTP packages, then exercises `run` and `test`
with their transitive native inputs on Windows x64 and WSL Linux x64.

Logical identities include the published source/name/version or the editable
package's name and relative source relationship. Content hashes remain separate:
ordinary editable source changes require no lock update and preserve declaration
identities and unobserving caller objects. Two published versions have different
symbol identities even when their declarations have the same names. Nominal user types (`struct`, `resource struct`, `enum`, and `interface`) use these package-qualified identities. Native symbols and artifact filenames use stable

SHA-256 encodings of logical declaration identities, independent of cache paths.

### Source diagnostics

Source diagnostics provide source highlights, actual/expected
types, related declarations, and repair guidance. For example, returning `true`
from an `i32` function highlights `true` and points back to the declared `i32`
return type. Argument mismatches point to the parameter declaration, including
across files. Duplicate and visibility errors retain their earlier declarations.

Use `--diagnostic-format=json` for one JSON object on stderr containing a
`diagnostics` array. Human-readable output is the default; both formats use the
same diagnostic records. With JSON diagnostics, `--explain` writes build reasons
to stdout so stderr remains valid JSON. Successful commands produce no diagnostic
object. Source syntax, resolution, and type errors use `E0001`, `E0201`–`E0203`,
and `E0301`–`E0302`; setup, filesystem, configuration, and foreign compiler errors
use `E9000` and retain their original details.

Each source range has a path, zero-based UTF-8 `byte_start`/`byte_end` (end
exclusive), one-based Unicode-scalar line/column positions, and rendered snippet
data. CRLF bytes remain part of offsets; terminal snippets expand tabs at four
columns and account for Unicode character width. Multiline highlights retain
their full range while showing at most four source lines. Empty EOF ranges render
as insertion carets. Qualified names preserve spans across whitespace/comments.

Suggestions include explicit applicability. An unambiguous missing semicolon
before `}` is `machine-applicable`; tests apply that edit and compile/run the
repaired program. Nearby-name replacements are `maybe-incorrect`, because the
compiler cannot know which declaration was intended. Compilation never applies
edits. Other repair notes are advice, including when mutable locals are needed.

Recovery stops at function boundaries, reports at most one semantic error per
body, and caps a report at 20 errors. Invalid signatures prevent dependent body
checking; malformed files prevent semantic checking of that module. Independent
functions and source files retain deterministic declaration order. Lexing stops
at its first error per file. These bounds suppress errors caused by guessed types
or invalid earlier bindings. Errors are never cached; snippets and explanations
are constructed from the current source snapshot when an error occurs.

## Implemented source subset

The [source grammar](docs/source-grammar.md) supplies the spellings. This
bootstrap supports:

- Ordinary named functions with explicit parameter and return types, direct
  calls, forward references, and recursion. Parameters are non-reassignable.
- `bool`, `i1` through `i128`, `u1` through `u128`, `isize`, `usize`, and `void` results;
  boolean and integer parameters and bindings.
- Initialized `const` and `var` locals, optional type annotations, assignment to
  mutable locals, and nested lexical scopes. Duplicate names in one scope fail;
  a nested scope can shadow an outer binding.
- Explicit `return`, `if` / `else if` / `else`, `while`, `break`, and `continue`.
- Boolean literals, `!`, short-circuit `&&` / `||`, and same-type equality.
  integers also support `<`, `<=`, `>`, and `>=`; comparisons cannot chain.
- Checked `+ - * / %`, runtime negation, `~ & | ^`, and `<< >>` on integers.
  Typed operands must agree, except that a shift count may have any integer type.
- Decimal, hexadecimal, octal, and binary integer literals, digit separators, and
  signed literal initialization including the signed minimum. Literal types
  follow annotations, returns, parameters, and typed operands; otherwise they
  default to `i32`. Typed values never convert implicitly. Out-of-range literals
  fail before code generation. `()` is the void value; assignment produces void.
- Byte character literals such as `b'/'`, `b'\n'`, and `b'\xFF'` have type `u8`.
  Each contains exactly one ASCII byte or an escape; Unicode characters require
  a text literal.
- UTF-8 files, an optional initial BOM, ASCII identifiers, comments, and trailing
  commas in parameter and argument lists.

The bootstrap entry convention is `fn main() -> i32`; its result becomes the
host process exit status (whose observable range is platform-dependent). This
is a bootstrap convention, not a completed application/runtime API. C lowering
sequences call arguments and non-short-circuit operands left to right using
local temporaries; logical right operands execute only when required.

This is a subset, not full 0.1 conformance. Several deferred design features
remain unimplemented. Non-void functions
need a structurally guaranteed return; the checker conservatively assumes a
loop may terminate. Floating-point and explicit numeric conversions are supported.
Language execution here uses stack locals and direct calls with
explicit heap allocation when a program requests it and no implicit cleanup. The hosted Rust compiler uses
its own standard-library allocations.

### Floating-point arithmetic

`f32` and `f64` support decimal/exponent literals, arithmetic, negation, and
comparisons. Context rounds a literal directly to its destination using
nearest/ties-even; unannotated floating literals default to `f64`. Finite literals
outside the destination range are rejected, even if rounding would produce the
largest finite value. Typed numeric values do not convert implicitly.

```text
fn main() -> i32 {
    const a: f32 = 1.00000011920928955078125;
    const b: f32 = 0.99999988079071044921875;
    if a * b - 1.0 == 0.0 && std.num.fma(a, b, -1.0) < 0.0 { return 42; }
    return 1;
}
```

Arithmetic preserves signed zeros, gradual underflow, infinities, and NaNs;
NaN payload identity is not promised. `std.num.fma(a, b, c)` explicitly requests a
single-rounding fused multiply-add. `std.num.is_nan`, `std.num.is_inf`, and `std.num.signbit`
classify values. Ordinary multiplication/addition does not implicitly fuse.

The current float backend validates hosted x86-64 and `wasm32-wasip3` with IEEE binary32/binary64, hardware subnormals, and no excess evaluation precision. Other targets fail explicitly; software floating point and embedded ports remain future work.

Functions that use floats establish nearest/even and disable flush-to-zero at
entry, rather than around each arithmetic operation. They replace the incoming
floating environment; foreign-call preservation/entry wrappers remain future
boundary work. There are no forced `volatile` arithmetic temporaries. Remaining
function-entry/helper costs have not been benchmarked.

`build` uses MSVC `/fp:strict`, or GCC-compatible
`-ffp-contract=off -frounding-math -fexcess-precision=standard` and links `-lm`.
Use these options when compiling float-containing `emit-c` output independently.
Fast-math, finite-math-only, and detected MSVC contraction modes are rejected.
Disabling integer runtime checks does not change these floating-point rules.

### Explicit numeric conversions

Conversions name the destination type and never silently narrow a typed value:

```text
const n: i64 = 300;
const checked = std.num.exact(u8, n);       // failed result
const fallback: u8 = std.num.value_or(checked, 0);
const low: u8 = std.num.truncate(u8, n);    // 44, low bits of the integer
const whole = std.num.round(i32, 2.5, std.num.nearest_even); // success: 2
```

| Primitive | Contract |
| --- | --- |
| `std.num.exact(T, value)` | Checked result; requires an exactly representable value |
| `std.num.assert_exact(T, value)` | Returns `T`; panics if exact conversion fails, even with runtime checks off |
| `std.num.truncate(T, value)` | Integer-to-integer only; keeps destination-width low bits, with two's-complement interpretation |
| `std.num.round(T, value, mode)` | Checked result after explicitly requested rounding; integer destinations still reject nonfinite or out-of-range results |

Rounding modes are `std.num.nearest_even`, `std.num.toward_zero`, `std.num.toward_positive`,
and `std.num.toward_negative`. Floating destinations permit directed overflow to
infinity or the largest finite value, gradual underflow, and rounded NaNs without
payload identity. Exact float conversions reject NaNs and inexact values;
infinities are preserved between float types. Floating zero sign is preserved.

`std.num.is_ok` and `std.num.value_or` work with both integer and float conversion results.
The fallback is evaluated eagerly, as with other primitive arguments. Checked numeric operations (`std.num.checked_*`, `std.num.exact`, `std.num.round`) return this inferred result alongside general `Result<T, E>` enums.

Conversion of a literal examines its original exact spelling:
`std.num.exact(f32, 0.1)` is a failed result, while `const x: f32 = 0.1;` constructs a
rounded value and `std.num.exact(f64, x)` succeeds. Integer literals in conversions
can exceed the ordinary default `i32` range. Explicit rounding can produce
infinity from a literal such as `1e100`; ordinary out-of-range `f32` initialization
still fails during compilation. Runtime conversions use bits and unsigned
magnitudes, avoiding double rounding through `f64` and invalid C numeric casts.

### Integer safety and explicit alternatives

Logical integer width controls the value range, overflow and shift checks,
independently of storage size. Widths through 64 use a suitable native C carrier;
65–128-bit values use two 64-bit limbs with portable helpers, including long
division. No C `__int128` extension is required. An `i7` is not implicitly packed into seven storage bits; layout attributes like `repr(C, packed)` and `repr(C, align(N))` control C ABI struct packing and alignment (see the [C interoperability guide](docs/c-interop.md)), while arbitrary packed bitfields remain later work.

`isize` and `usize` are distinct from fixed-width types. The current host build
supports the host's index width and validates it against C `uintptr_t` with a
static assertion. A different C target pointer width fails explicitly; selecting
and probing cross-compilation targets remains future work. Integer literals and
cached checked programs preserve the full 128-bit range without floating-point
serialization.

Ordinary overflow, division by zero, signed-minimum division by minus one,
and invalid shift counts panic in every profile with runtime checks enabled.
Explicit numeric alternatives preserve their own checks even in unchecked builds.
The hosted panic handler
writes a diagnostic to stderr and terminates with status 101 without unwinding
or running Zeo cleanup. Signed-minimum remainder by minus one is zero;
division truncates toward zero. Left shifts check representability (including
negative signed values); signed right shifts preserve the sign. Counts must be
nonnegative and less than the left operand's width, even for wrapping shifts.

The compiler-provided `num` family supports `checked_`, `wrapping_`, and
`saturating_` forms of `add`, `sub`, `mul`, `div`, `rem`, `neg`, `shl`, and `shr`.
Wrapping discards overflowing high bits; saturating clamps to the appropriate
bound. Both still panic on zero divisors and invalid shift counts. Checked
operations return an inferred copyable result, including for these errors:

```text
const result = std.num.checked_add(value, 1);
if std.num.is_ok(result) { return std.num.value_or(result, 0); }
return 0;
```

`std.num.value_or(result, fallback)` returns the value on success and the fallback
on failure; both arguments evaluate left to right, eagerly, like ordinary calls.
Checked-result types from `std.num.checked_*` cannot yet be named in signatures or compared; bind them with an inferred local type. A local binding or imported alias named `num` resolves only when explicitly imported as a module alias.

## Bounded compile-time execution

`std.comptime.eval(expression)` executes checked integer/boolean code and substitutes
its result before C emission. Eligible functions use scalar parameters, locals,
assignments, branches, loops, and calls to other eligible functions. Logical
integer widths, checked arithmetic, and short-circuit evaluation match runtime
semantics. Invalid arithmetic remains an error with runtime checks disabled.
Floats, aggregates, references, allocation, numeric library primitives, native
calls, and other effects are outside the initial evaluator subset. A comptime
expression cannot capture runtime locals.

`std.comptime.pointer_bits()` exposes the selected pointer width. The
`--target-pointer-bits 16|32|64` option controls `usize`/`isize` checking and defaults
to the bootstrap host width. Generated C using pointer-sized types asserts that
the C target agrees; this option alone does not configure a cross C toolchain.

Declare an integer or boolean input file with `--comptime-input NAME=FILE`, then
read its value with `std.comptime.input.NAME()`. Each file is limited to 4096 bytes.
The compiler snapshots declared file contents before checking; contents, target
width, and evaluator limits participate in checked-cache keys. Ambient file,
environment, and native-tool access are unavailable to evaluated code.

Limits apply across evaluations in a compilation:

- `--comptime-steps N`: statement/expression steps (default 100000).
- `--comptime-memory N`: conservative cumulative allocation charge in bytes
  (default 16777216; each evaluator step charges 1024 bytes, without refunds).
- `--comptime-ms N`: wall-clock time (default 1000 milliseconds).
- Calls have an additional fixed depth limit of 128.

A zero limit disables evaluation by making it fail immediately. Limit failures
produce a source diagnostic and publish no successful checked result or executable.

### Reflected schemas and record generation

A schema is a compile-time list of named, typed record fields. It carries no
runtime metadata. `reflect.fields(Type)` inspects a concrete record in the
schema declaration's scope; every reflected field must be visible there.
`reflect.select(schema, field)` selects a named field, and `reflect.record(schema)`
constructs a new nominal record declaration:

```text
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Generated = reflect.record(Shape);
```

Generated fields are public, retain their concrete types, and use ordinary
construction, layout, ownership, and field-access checks. Resource classification
is preserved, including when selecting a subset of fields. Forward dependencies
are resolved before checking; cyclic generators are errors.

A defining module may intentionally export a `pub schema` for selected private
fields. Consumers use that authorized schema through their import; direct
reflection of the original private fields is still rejected. These generators
operate on typed declarations, never source-text macros. Ordinary generic
functions still cannot inspect unknown fields of unconstrained parameters.
Reflection applies the configured step, allocation, and time budgets separately
to each top-level schema, record generator, or function builder. Nested schema
and type dependencies share that root's budget and dependency-depth limit;
adding independent generators does not consume another generator's allowance.
The allocation budget conservatively charges work within each root, rather than
measuring total compiler memory. Timing counters still report project-wide work.

### Typed function builders

A concrete function signature can receive a body from an authorized schema:

```text
comptime fn total(value: &Generated) -> i32 = reflect.sum(Shape);
comptime fn first(value: &Generated) -> i32 = reflect.project(Shape, x);
comptime fn view<'a>(value: &'a Generated) -> &'a i32 = reflect.borrow(Shape, x);
```

The initial builders accept one concrete record parameter (or a reference),
with at most 128 schema fields. `sum` adds nonempty numeric fields in schema
order using typed temporaries. `project` returns a selected field value, and
`borrow` returns its shared reference. Field names and types must agree with
the parameter, and normal field visibility still applies at the function's
own declaration. An exported schema does not grant access to private values.

Generated operations pass through ordinary signature, lifetime, ownership,
and arithmetic checks before C emission. Borrowing a temporary or copying a
resource remains invalid. Bodies contain no runtime reflection. Generated
functions use the same independently reusable native artifacts as generic
specializations; schema and builder changes recheck code and rebuild changed
outputs. Generic function builders and arbitrary statement-builder APIs remain
outside this initial contract.

## Constrained generic functions

Ordinary generic functions declare their required operations through interfaces.
Their bodies are checked even when never called. Explicit type arguments use
`function::<Type>(arguments)`; `comptime` value arguments specialize a function
on an integer or boolean literal, or a forwarded comptime parameter.

```text
interface Measure { fn measure(value: &Self) -> i32; }
impl Measure for i32 {
    fn measure(value: &Self) -> i32 { return *value; }
}
fn score<T: Measure, comptime Bonus: i32>(value: &T) -> i32 {
    return T.measure(value) + Bonus;
}
fn main() -> i32 {
    const value = 41;
    return score::<i32, comptime 1>(&value);
}
```

Implementations must match the interface's parameter, result, and lifetime
contracts. Their package must own either the interface or the implementing
type; overlapping implementations are errors. Calls select concrete functions
with static dispatch, without an interface allocation or runtime method table.
Nested generic calls retain the defining function's lookup and privacy context.

Unknown type parameters are conservatively treated as non-copy values: transfer
them with `move`, or borrow them using `&T` and `&mut T`. Their fields and numeric
operations are unavailable without an interface operation. Concrete type
arguments can be scalars, aggregates, or borrow-bearing `Slice`, `SliceMut`, and `Text` values, but cannot currently contain raw `&T`/`&mut T` fields or pending Results. Lifetime parameters on types, implementations, and functions are supported and inferred at calls.

The subset supports function templates, generic `struct` and `enum` types, and generic `impl` blocks. Interface bounds (`T: Measure`), `comptime` value parameters (`comptime N: usize`), and lifetime parameters (`'a`) are supported symmetrically on `fn`, `struct`, `enum`, and `impl` declarations. Generic interface methods, arbitrary comptime expressions, and value-dependent types remain outside this subset. Comptime parameters keep their declared types inside specialized bodies. Generic-parameter shadowing is rejected, and each compilation is limited to 256 concrete specializations.

Value declarations accept type, bound, comptime, and lifetime parameters: `struct Pair<T, U> { first: T, second: U }`, `struct Fixed<T, comptime N: usize>`, `struct RefBox<'a, T: Measure>`, and `enum Maybe<T> { None, Some(T) }`. Instantiate a record with `new Pair<i32, bool> { first: 42, second: true }`. Enum variants use the expected instantiated type, for example `const value: Maybe<i32> = Maybe.Some(42);`. Every specialization has its own layout, and a generic type without its arguments is an error.

### Methods and operators

A method whose first parameter is `Self` or a reference to `Self` also supports
receiver syntax: `value.method(arguments)`. The receiver must have the exact
parameter type; use `(&value).method()` when borrowing is required. Calls keep
ordinary move, borrow, lifetime, and argument evaluation rules.

Different types can provide methods with the same name. If a type implements
multiple visible interfaces with that name, qualify the call as
`Interface.method::<Type>(receiver, arguments)`. Inside a constrained generic
function, `T.Interface.method(receiver, arguments)` selects a declared bound.
Free functions allow only one signature per name in each scope.

The initial custom operator is `+`, using the explicit contract
`interface Add { fn add(left: Self, right: Self) -> Self; }`. A generic body
with `T: Add` binds `left + right` to that contract before specialization.
Ordinary concrete integer and float arithmetic retains its primitive semantics.
Operators do not search for conversions. Other custom operators and inherent
method declarations are outside the current subset.

### Associated items and defaults

Interfaces can declare associated types, integer or boolean constants, and
default methods. Implementations supply required items and can override defaults:

```text
interface Source {
    type Item = i32;
    const OFFSET: i32 = 1;
    fn get(value: &Self) -> Self.Item;
    fn consume(value: Self.Item) -> i32;
    fn score(value: &Self) -> i32 {
        return Self.consume(Self.get(value)) + Self.OFFSET;
    }
}
```

An implementation defines an associated type with `type Item = Type;` and a
constant with `const OFFSET: i32 = 2;`. A constrained function names the items
through its type parameter, such as `T.Item` or `T.OFFSET`. Associated types are
opaque while checking a generic body, including when the interface supplies a
default type. Default method bodies are checked independently of concrete uses.

Default methods and default associated types resolve names in the interface's
defining file and module. Overrides resolve names in their implementation's
defining file and module. Import order and caller declarations cannot change
that lookup. A package can implement a foreign interface for its own wrapper
around a foreign type; it cannot implement a foreign interface directly for a
foreign type. Two implementations of the same interface and type are rejected.

Associated type definitions currently require concrete types without embedded
borrows or pending Results; they cannot depend on another associated item.
Associated constants currently require integer or boolean literals.

## Structured values

Records, tuples, and fixed arrays are ordinary copyable values in this initial
non-resource subset. They can nest, pass to functions, and return by value:

```text
struct Point { x: i32, y: i32 }
fn main() -> i32 {
    var point: Point;
    point.x = 12;
    point.y = 30;
    const points = [point, new Point { x: 0, y: 0 }];
    const pair: (i32, bool) = (points[0].x + points[0].y, true);
    return pair.0;
}
```

Array types use `[T; N]`; `[value; N]` evaluates its value once and copies it to
each element. Lengths accept nonnegative integer literals and visible module
constants and local `const` values whose initializer can be evaluated at compile
time, such as `const CAPACITY: usize = 64;`. Module constants are evaluated at
compile time and inlined without native static storage. Empty
arrays need an element type from context. Records are nominal types; tuples and
arrays with equal element types and lengths are the same structural type.
Fields follow module/public/file-private visibility. Tuple fields use `.0`,
`.1`, and so on. C storage uses naturally aligned structs, including wrappers
for arrays so that copies and function boundaries preserve value semantics.
Empty records and arrays use a dummy byte. Native layout is compiler-controlled;
there is no C ABI, packing, or exact byte-size promise for these types.

Locals without initializers require an explicit type. The checker tracks nested
fields and constant array indices, merges initialization across continuing
branches, and rejects incomplete copies and reads. Dynamic-index reads require
the entire indexed array to be initialized; dynamic-index writes do not prove
which element was initialized. A loop body alone does not prove initialization
after the loop. `const` fields can be initialized once; repeated loop writes to
an outer uninitialized `const` are conservatively rejected. Storage is not
implicitly zeroed.

Local shared references use `const reference = &value` and `*reference`.
Borrowing requires the selected value to be fully initialized. A borrowed root
cannot be mutated while its shared borrow is live. See
[References and lifetime contracts](#references-and-lifetime-contracts) for
reference signatures, mutable borrows, and last-use lifetime analysis.

Statically out-of-range indices are errors in every build. Dynamic out-of-range
indices panic with status 101 when runtime checks are on. Unchecked builds omit
these guards, and the programmer must supply valid indices. Index values are
validated at their logical integer width before conversion to the C index type.

## Tagged variants and Option

Enums have unit, positional, or named payload variants. Construct only the
selected payload and inspect it through a match:

```text
enum Reading { Missing, Number(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    match value {
        Reading.Missing => { return 0; }
        Reading.Number(number) => { return number; }
        Reading.Point { x: a, y: b } => { return a + b; }
    }
}
```

Unit construction accepts `Reading.Missing` or `Reading.Missing()`; positional
construction uses `Reading.Number(42)` and named construction uses
`new Reading.Point { x: 12, y: 30 }`. Named payload fields obey field visibility.
Every constructed payload must be completely initialized. Payload fields cannot
be accessed directly on an enum; matches expose only the selected variant.

Pattern names bind immutable copies; `_` discards a copyable payload. Named
patterns may select a subset of fields. Arms run in source order, and an `if`
guard may reject an otherwise matching arm. Guarded arms do not establish
exhaustiveness: every variant needs an unguarded arm, or an unguarded `_`
fallback. Initialization after a match uses only arms that continue there.
`break`, `continue`, and `return` retain their enclosing targets inside arms.

The bootstrap provides `Option<T>` with `Option.Some(value)` and `Option.None()`.
`Some` can infer `T` from its argument; `None` requires context. Nested options,
record/array payloads, and copies through function boundaries are supported.
A visible declaration or module alias named `Option` shadows the bootstrap
name. `Option`, `struct`, `enum`, and tuples can hold borrow-bearing `Slice`, `SliceMut`, and `Text` values (raw `&T`/`&mut T` fields remain restricted);
resource payloads follow the explicit ownership rules below.

Lowering uses a tag and a C union with naturally aligned payloads. No native tag
encoding or C ABI is promised. Match selection remains ordinary program control
flow in both checked and unchecked builds.

## Typed errors and deferred cleanup

`Result<T, E>` has `Result.Ok(value)` and `Result.Err(error)` variants. The
surrounding binding, parameter, or return type supplies its two type arguments.
Use `Result.Ok()` for a `void` success value. Match a result locally, return it,
pass responsibility to another binding or function, or explicitly discard it
with `_ = result`. A Result binding or aggregate containing results cannot leave
scope unhandled or overwrite a pending result. Static field and index selections
track individual results; dynamic selection requires handling or explicitly
discarding the remaining aggregate. Borrowing alone does not handle a result.
Propagation cannot abandon an earlier Result-valued operand of a call or
constructor that has not yet completed; bind and handle that value explicitly.
The bootstrap conservatively requires newly stored results to be handled before
a loop repeats; an explicit `break` can carry a result to the code after the loop.

```text
fn read() -> Result<i32, i32> { return Result.Err(7); }
fn process() -> Result<i32, i32> {
    const value = try read();
    return Result.Ok(value + 1);
}
```

`try` extracts success or returns the error from the enclosing function, whose
error type must match exactly. `defer { ... }` runs on ordinary scope exits;
`errdefer { ... }` runs when an error leaves a Result-returning function. Both
run synchronously in reverse registration order across the scopes being left.
Expression forms such as `defer close();` are also accepted. Names resolve where
cleanup is registered; reads must be initialized at every exit that runs it.
Return values are evaluated and saved before cleanup executes.

Cleanup may match fallible operations and store both operation and cleanup
errors in an explicitly constructed result. It cannot use `try` to escape,
return from the enclosing function, break an enclosing loop, or suspend.
Loops inside cleanup may use their own break and continue. Panic invokes the
non-returning hosted handler with no cleanup unwinding. Result selection,
propagation, and explicit cleanup remain active with runtime safety checks off.

## Resource ownership and explicit moves

`resource struct` designates a non-copy owner. Records, tuples, arrays, enums,
Option, and Result containing owners inherit cleanup obligations. Every normal
exit, including a typed error return, must release, transfer, or explicitly leak
each initialized owner. The compiler inserts no destructor.

```text
resource struct Handle { id: i32 }
fn acquire() -> Handle { return new Handle { id: 1 }; }
fn transfer(handle: Handle) -> Handle { return move handle; }
fn use_handle() -> void {
    const handle = acquire();
    defer release(move handle);
    const id = handle.id;
}
```

Here `release` is an explicitly implemented function. Existing owners need
`move` when passed by value, returned, or placed into another aggregate. Fresh
values can transfer directly. Reads, borrows, and repeated transfers of moved
storage are rejected. Static fields of ordinary aggregates can move separately;
designated resources transfer whole. Replacing a live owner requires discharging
the previous obligation first. Arrays require static indices for owner transfers
and assignments, and repetition cannot duplicate or discard owners.

An unconditional deferred transfer reserves that place immediately, while its
move executes only during cleanup. `errdefer` permits success transfer and
releases on error; an error path that would read an already moved place is
rejected. Partial construction tracks only initialized fields. New owners must
be resolved before a loop repeats; a break may carry an owner out of the loop.
Moved outer storage must be reinitialized before another iteration. Loop
conditions cannot consume existing outer owners; express that decision inside
the body with an explicit break instead.

Consuming matches use `match move value` for existing owners, or match a fresh
value directly. Payload bindings receive ownership. Each variant must be handled
without guards or a discarding fallback; owning payloads cannot be omitted or
bound to `_`. Cleanup functions may return `Result<void, Error>` after consuming
an owner, or return it inside an error payload for retry. The caller must resolve
the returned owner's obligation.

The bootstrap exposes two explicit ownership operations:

- `std.ownership.leak(move value)` abandons cleanup intentionally. It performs no
  reclamation and does not waive borrowing or lifetime validity.
- `unsafe { std.ownership.assume_released(move value); }` is a trusted assertion for
  a release implementation, after it performs its actual resource-specific
  cleanup. The assertion itself performs no cleanup; auditing that contract is
  the unsafe block's responsibility. It is also useful for model resource tokens
  in conformance fixtures.

Unsafe blocks do not suppress ownership or borrowing checks.

## References and lifetime contracts

`&value` creates a shared reference; `&mut value` grants exclusive access to
mutable storage. Dereference with `*reference`. Shared references copy, while
exclusive references transfer with `move reference` or temporarily reborrow
with `&mut *reference`. A `const` reference binding may still mutate its pointee
when its type is `&mut T`.

```text
fn choose<'a>(left: &'a i32, right: &'a i32, take_left: bool) -> &'a i32 {
    if take_left { return left; }
    return right;
}
fn increment(value: &mut i32) -> void { *value = *value + 1; }
```

A returned reference must originate from an input permitted by the signature.
With one distinct input lifetime, the return lifetime can be omitted. Multiple
possible input lifetimes require named relationships. `where 'long: 'short`
allows a reference valid for `'long` to be shortened to `'short`. Functions are
checked independently; lifetime names are erased before C generation and do
not create extra function versions or runtime checks.

Local borrows end at their last use, including uses in deferred cleanup and
later loop iterations. Until then, conflicting reads, writes, and owner releases
are rejected. Static fields and array indices can be borrowed independently;
dynamic indices conservatively overlap the entire indexed storage. A parent
exclusive reference remains unavailable while a conflicting child is live.

This slice supports references in parameters, returns, and `const` or `var` locals (including rebinding `var` references and `Slice`/`SliceMut`/`Text` views across branches and loops with escape and conflict checks). `Option`, `struct`, `enum`, and tuples can store `Slice`, `SliceMut`, and `Text` borrows; storing raw `&T`/`&mut T` references inside aggregates and nested reference types remain unsupported. Assignment through a reference currently accepts plain values; replacing resource owners or pending Results requires a future explicit replacement operation.

## Explicit byte buffers

`std.mem.fixed(&mut bytes)` creates a `FixedAllocator` retaining
the exclusive borrow of a `[u8; N]` array. This first allocator supports one
outstanding allocation; release permits another allocation from its capacity.

```text
var storage: [u8; 64] = [0; 64];
var allocator = std.mem.fixed(&mut storage);
defer std.mem.end(move allocator);
var buffer = try std.mem.allocate(&mut allocator, 16, 0);
const bytes = std.mem.slice_mut(&mut buffer);
bytes[0] = 42;
std.mem.release(move buffer);
```

`std.mem.allocate(allocator, length, fill)` returns `Result<Buffer, AllocError>`;
`AllocError.OutOfMemory` represents unavailable capacity. The initialized bytes
have the requested fill value. `std.mem.allocate_or_panic` explicitly chooses panic
on failure, including when implicit runtime checks are off. Release consumes
the buffer and uses its retained allocator pointer; callers do not supply an
allocator again. `std.mem.end` consumes the allocator after dependent owners and
borrows end. Neither operation inserts resource destructors.

`std.mem.resize(&mut buffer, new_length, fill)` returns `Result<void, AllocError>`.
Growth fills new bytes; shrinkage changes the visible length. A capacity failure
leaves the buffer and its contents unchanged. A fixed allocator remains exclusive
to that buffer, so its resize never moves storage. Live slices prevent resize.

Hosted programs can opt into `std.mem.heap()` and `std.mem.allocate_heap(&heap, length,
fill)`. The latter returns `Result<Buffer, AllocError>`; the
`std.mem.allocate_heap_or_panic` variant chooses panic on failure. One heap
capability supports multiple live buffers. `std.mem.resize` may move a heap buffer,
so its slices must end first. `std.mem.release` frees its allocation; `std.mem.end`
consumes the heap capability after every dependent buffer is released. No
allocation or cleanup occurs implicitly.

Typed `VectorStorage<T>` gives a library implementation contiguous owner slots
without byte casts. `std.storage.fixed(&mut slots)` borrows an array of
`OwnerStorage<T>`; `std.storage.heap(T, &heap, capacity)` allocates slots and returns
`Result<VectorStorage<T>, AllocError>`. Generic code can use
`var slots: VectorStorage<T> = try std.storage.heap(&heap, capacity)` to infer the
element type from the annotation. The [Vec example](examples/vec_storage.zeo)
keeps its growth policy in Zeo. `std.storage.push` transfers `T` into the
next slot and returns it in `Result.Err` when full. `std.storage.pop` returns an
`Option<T>`, and `std.storage.get`/`get_mut` lend a checked reference. A heap store
can grow with `std.storage.grow`; a fixed store reports `AllocError.OutOfMemory`
when its capacity is exceeded. `std.storage.end` consumes an empty store and frees
heap slots. Stored values must be popped and released explicitly before end.
The slots accept plain values and resource owners without borrowed fields or
pending Results. A Zeo library can set its own growth policy around these
operations.

`std.mem.slice(&buffer)` produces a shared `Slice`; `std.mem.slice_mut(&mut buffer)`
produces an exclusive, non-copy `SliceMut`. Index with `usize`; `std.mem.len(slice)`
returns `usize`. Bounds checks follow `--runtime-checks`. An unchecked out-of-range
access violates the programmer's preconditions. A slice keeps its buffer live,
and a buffer keeps its allocator live even after its last ordinary read.
An exclusive slice can be passed to helpers through sequential `&mut SliceMut`
reborrows, including from a `const` slice binding. The checker rejects
overlapping mutable reborrows and mutation through a shared `&SliceMut`.
Helpers can express these relationships as `Buffer<'a>` and `Slice<'a>`:

```text
fn allocate<'a>(allocator: &'a mut FixedAllocator)
    -> Result<Buffer<'a>, AllocError> {
    return std.mem.allocate(&mut *allocator, 16, 0);
}
```

`std.mem.allocate_uninit` and `std.mem.allocate_uninit_or_panic` return `UninitBuffer`
owners. They provide no safe initialized slice. `std.mem.raw(&mut buffer)` exposes
a `RawPointer`; `std.mem.raw_read(pointer, index)` and
`std.mem.raw_write(pointer, index, byte)` require `unsafe`, valid live storage, and
an in-range address. Reads additionally require initialized bytes.
`unsafe { std.mem.assume_init(move buffer) }` asserts that every byte is initialized
and returns a `Buffer`. The assertion performs no initialization or validation.
Raw pointers carry no checked lifetime; auditing raw accesses remains the
caller's responsibility. These unsafe requirements remain with checks off.

Current limits: byte storage only, initialized bindings for memory capabilities, and no raw `&T`/`&mut T` fields inside aggregates. Local `var` rebinding of `Slice`, `SliceMut`, and `Text` views is supported, and `Option`, `struct`, `enum`, and tuples can store `Slice`, `SliceMut`, and `Text` values. Compound memory types at function boundaries use one common lifetime. Buffers contain
allocator/data pointers and a length; slices
contain a data pointer and length, without per-allocation headers. On MSVC the
allocation helper remains out of line to avoid an observed MSVC 19.44 `/O2`
miscompilation covered by the runtime-input tests. Other compilers may inline it.

### Scoped byte arenas

`std.arena.init(&mut backing)` borrows a caller-owned `[u8; N]` array. Start one
session with `std.arena.begin(&mut arena)`, then allocate multiple disjoint views:

```zeo
var backing: [u8; 64] = [0; 64];
var arena = std.arena.init(&mut backing);
defer std.arena.end(move arena);
var session = std.arena.begin(&mut arena);
defer std.region.end(move session);
const first = try std.region.allocate(&session, 16, 0);
const second = try std.region.allocate(&session, 16, 0);
first[0] = 40;
second[0] = 2;
const answer = first[0] + second[0];
std.region.reset(&mut session); // Both views have reached their last use.
```

`std.region.allocate(&session, length, fill)` returns
`Result<SliceMut, AllocError>`. Allocation advances a byte offset; exhaustion
returns `AllocError.OutOfMemory` without changing it. Zero-length allocations
are allowed. There is no heap allocation or per-allocation header. Each view
holds a pointer and length; the compiler tracks its session dependency and
disjointness. Slice views and Results containing exclusive views require
explicit moves. Such Results may cross function boundaries but cannot be
embedded in user aggregates in this slice.

Reset and end require all dependent views to have reached their last use.
`std.region.end(move session)` consumes the session and resets its arena;
`std.arena.end(move arena)` then releases the backing-array borrow. Both operations
leave the byte contents alone. Reset does not perform resource cleanup.
Allocation exhaustion remains a typed error with runtime checks disabled;
only slice bounds checks follow the runtime-check setting.

`Arena<'a>`, `Region<'a>`, and `SliceMut<'a>` use the existing lifetime contracts.
A helper returning a view from a session is conservatively treated as borrowing
that session; its signature does not promise a fresh disjoint allocation.
Arbitrary typed arena objects and unrestricted region relationships are not
part of the byte-allocation interface.

### Resources in typed regions

Resource storage uses a separate typed slot array so generated C preserves
object alignment and type rules. The slots contain no initialized resource
until `std.region.place` transfers one into a successful reservation:

```zeo
var backing = [std.region.storage(File); 4];
var arena = std.arena.owners(&mut backing);
defer std.arena.end(move arena);
var session = std.arena.begin(&mut arena);
defer std.region.end(move session);
const slot = try std.region.reserve_owner(&session);
const file = new File { id: 42 };
const stored = std.region.place(move slot, move file);
const view = std.region.borrow(&stored);
const id = (*view).id;
close(std.region.take(move stored));
std.region.reset(&mut session);
```

`std.region.storage(T)` creates vacant `OwnerStorage<T>`. `std.arena.owners` borrows
an array of these slots as `OwnerArena<T>`; `std.arena.begin` creates its exclusive
`OwnerRegion<T>` session. `std.region.reserve_owner` returns
`Result<VacantSlot<T>, AllocError>`. Reservation failure changes no slot.
`std.region.place` consumes the reservation and resource, cannot fail, and returns
`RegionOwner<T>`. `std.region.borrow` returns a shared checked reference. `std.region.take`
consumes the handle, vacates its slot, and transfers the resource back to the
caller for explicit release. `std.region.cancel` consumes an unused reservation.

Both reservations and initialized owner handles must be resolved before reset
or end, including when they have no further reads. Borrowing a stored resource
prevents taking its handle until the borrow ends. Reset never releases external
resources. Fallible construction should use `errdefer std.region.cancel(move slot)`
before acquiring the resource, as shown in
[`examples/region_owners.zeo`](examples/region_owners.zeo).

That executable example also provides a concrete two-entry owning collection:
`insert` returns the collection on success, or both the collection and the
uninserted owner on failure; `drain` explicitly takes and closes each owner.
Its ordinary tuple/Option implementation requires no special collection
operation in the compiler. General generic `struct`, `enum`, and `impl`
collections with interface bounds, `comptime` parameters, and lifetimes are
supported.

Typed slots use a reservation flag and an aligned C union. Reservation scans
for a vacant slot; take/cancel vacate one slot; reset/end scan the array.
No operation allocates from a heap or invokes implicit resource cleanup.
Currently stored resource types cannot themselves contain checked lifetime
dependencies or pending Results. Capability lifetime arguments, for example
`RegionOwner<'a, File>`, follow the same signature-based rules as byte regions.

## UTF-8 text and owned strings

`std.text.validate` creates a borrowed `Text` view from bytes with a typed validation
error. `std.text.copy` and `std.text.c_string` explicitly use caller-supplied allocator
storage for `OwnedString` and zero-terminated `CString` owners. Owners require
explicit release, and borrowed views keep their storage alive. Validation and
allocation failures remain active with runtime checks off.

See [text operations and lifetime contracts](docs/text.md) and the runnable
[`examples/text.zeo`](examples/text.zeo) example.

## Future self-hosting

Zeo is intended eventually to compile a compiler written in Zeo. The Rust
implementation remains the bootstrap and reference while the required language
and host-library facilities mature. Self-hosting remains deferred until those
prerequisites and bootstrap verification are ready.

The proposed source-bootstrap route uses a **generated C bootstrap snapshot**:
a versioned C representation of the Zeo-written compiler, including required
headers, runtime/support sources, and build metadata. A release archive would
include this snapshot alongside the corresponding Zeo sources. A supported
C toolchain could build the snapshot into a seed Zeo compiler, which then
rebuilds the compiler from Zeo source. The C backend supplies this route
without requiring a separately maintained handwritten implementation in C.

During migration, the Rust implementation supplies the first working compiler
and an independent behavioral reference. Before retiring it, require shared
conformance tests and staged rebuild verification: the seed builds the compiler,
that compiler rebuilds itself, and the rebuilt stages produce matching generated
C artifacts under fixed inputs. Native binary reproducibility needs additional
control over the C compiler and linker. Bootstrap archives must record source
revision, generator provenance, hashes, and the complete required build inputs.
This is a planned direction; no self-hosted compiler or C snapshot exists yet.

## Validation

For reproducible compiler performance measurements, see the
[benchmark runner](benchmarks/README.md). `zeo build --timings` reports optional
JSON phase measurements; the ordinary CLI source and output arguments are still
required.

```text
cargo check --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Tests exercise the compiler CLI and actual generated executables. They cover
positive programs, malformed and incorrectly typed counterparts with exact
locations, scope and mutability checks, return checking, literal boundaries,
short-circuit evaluation, and build failures. Negative semantic cases run with
an empty `PATH` to verify rejection occurs before the C toolchain is invoked.
Tests use the same `CC` selection as the compiler; the C toolchain is required
for executable tests. They also compile emitted C independently in C17 mode.
Restart tests verify persisted checks, caller-object reuse after a private body
edit, corruption recovery, and invalidation after an observed C header changes
on MSVC. GCC exercises conservative native rebuilding and executable publication.
These checks do not establish the optimized-iteration performance target.
