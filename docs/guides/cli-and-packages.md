# CLI, targets, and packages

This guide covers Zeo's build commands, directory modules, persistent caching,
manifest targets, build profiles, locked source dependencies, and source diagnostics.

## Quick compile and run

From the repository root:

```powershell
mise run example -- examples/rectangle.zeo
mise run example -- "path with spaces/main.zeo" --profile iteration
```

The task refreshes the release build of the Zeo compiler, compiles the file to a temporary
executable, and runs it only if both builds succeed. The rectangle example returns zero. The task passes through the program's exit
code, including a nonzero result. `mise run example` defaults to the `debug`
profile; direct `zeo build`, `zeo run`, and `zeo serve` commands default to
`iteration` (including single-file builds), while `zeo emit-c` and `zeo test`
default to `debug`. `--profile iteration` or `--profile shipping` selects optimized
builds, and runtime checks stay enabled by default. On Windows the task loads an
installed x64 Visual Studio C++ toolchain automatically when needed; on Unix it
uses `CC` or the default `cc`. Each invocation owns its output directory and removes it
after the program exits.
Use `zeo build -o <path>` to keep an executable.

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

The CLI accepts `zeo build SOURCE -o OUTPUT` and `zeo emit-c SOURCE -o OUTPUT`.
`emit-c` exposes checked C without invoking a C compiler, for inspection or
independent compilation. Native builds create missing parent directories for the executable. Create the parent directory yourself before writing C with `emit-c -o`. Build staging
uses a temporary directory in the cache; the executable is published only after
successful C compilation. A failed build leaves an existing output untouched, so
callers must check the compiler's exit status before running it. Neither command
can overwrite its source file. CLI and compilation failures return status `1` and
diagnostics on stderr; source diagnostics use `path:line:column: error: message`.

The default build backend emits C. To use the experimental core Wasm emitter on
a `wasm32-freestanding` or `wasm64-freestanding` target, pass `--backend
direct-wasm` (add `--emit-object` to emit a relocatable Wasm `.o` object). See
the [supported subset and runnable example](../architecture/toolchain-internals.md#experimental-direct-wasm-backend).

## Command overview

| Command | Purpose | Default profile |
| --- | --- | --- |
| `zeo init [DIRECTORY]` | Scaffold a default executable project or WASI component (`--template wasi-command\|wasi-http-command`) | â€” |
| `zeo check` | Typecheck, check ownership/lifetimes, and validate modules | â€” |
| `zeo lint` / `zeo fmt` | Run lint checks or format `.zeo` source files | â€” |
| `zeo guide` / `zeo explain` | Browse the offline guide or look up diagnostic codes | — |
| `zeo map` / `zeo show` | List and inspect checked declarations | — |
| `zeo verify export` / `zeo verify check` / `zeo verify suggest` | Export source laws, check proofs, or [generate Lean proof candidates](source-verification.md#generate-proof-candidates-locally) | `iteration` |
| `zeo test` | Compile and run unit and integration tests | `debug` |
| `zeo build` | Compile to native binary, library, or WASI component | `iteration` |
| `zeo run` / `zeo serve` | Build and execute a binary or WASI HTTP component | `iteration` |
| `zeo emit-c` | Emit standalone C11 source without linking | `debug` |
| `zeo lock` / `zeo fetch` | Resolve and cache locked source package dependencies | â€” |
| `zeo setup wasm` / `zeo doctor wasm` | Install or inspect WASI 0.3 component tooling | â€” |
| `zeo component inspect` | Inspect a built WASI component's imports, exports, and worlds | â€” |
| `zeo env powershell` | Print PowerShell environment commands for the MSVC x64 toolchain | â€” |

## Self-documenting CLI

- `zeo guide` opens the offline overview. Use `zeo guide core` or `zeo guide std`
  for library references, and `zeo guide list` to find more topics.
- `zeo explain E0302` describes possible causes, safe fixes, and examples for a
  diagnostic. Use `zeo explain --list` to browse the catalog. Code lookup is
  case-insensitive.
- `zeo map --pub --sig` lists public declarations with their signatures. Use
  `--kind KIND` to filter by declaration kind. Repeat `--kind` or pass a
  comma-separated list to select several kinds.
- `zeo show SYMBOL --callers` shows where the checker resolved calls to a
  declaration. Use `--callees` for calls from it and `--body` for its source
  body. Use a qualified name such as `module.name` or `Type.member` to identify
  a declaration, or supply the name explicitly with `--symbol NAME` in place of
  the positional symbol.

`map` and `show` accept a source file, directory, or manifest as their first
positional argument. They default to `package.toml` in the current directory.
All four commands accept `--format=human|json` for the report on stdout.
See [source diagnostics](#source-diagnostics) for diagnostic output on stderr.

## Package commands and tests

To start a standalone package, run `zeo init DIRECTORY` (or `zeo init` in an
empty current directory). This creates `package.toml`, an `src/app` executable
with an imported `app.math` module and console output, a compatible versioned
`zeo-std` dependency, a `.gitignore`, and a short project README. Run
`zeo fetch package.toml` once to download `zeo-std` and `zeo-core` and write
`package.lock`; commit that lockfile and use `--locked` for reproducible builds.
The destination must be new or empty; initialization never overwrites existing
files. A C11 toolchain is still required for `zeo build`.

On Linux arm64 (`ubuntu-24.04-arm` / `aarch64`), install a C11 toolchain such as
GCC or Clang. The native template pins `zeo-std` 0.2.8 for its Linux arm64
libuv archive. On Apple Silicon macOS, install the Xcode Command Line Tools to
provide Apple Clang; the native template pins `zeo-std` 0.2.7 for its macOS
arm64 libuv archive. Fetch dependencies with `zeo fetch`. Windows and Linux x64
continue to use the published 0.2.6 pin. Native arm64 builds on these Linux and
macOS toolchains use [strict floating-point semantics](language-tour.md#floating-point-arithmetic)
by default.

On Windows Arm64, install the Arm64 MSVC C++ toolset and Windows SDK. The
compiler configures the native tools from an ordinary PowerShell session.

- `zeo check package.toml` typechecks every manifest target without a C compiler
  or an executable output (`--target NAME` checks one target).
  Opt in to reusing eligible function checks across commands with
  `--cache-dir DIR`. A normal check without this option uses a clean checker,
  and `--no-cache` selects the clean path explicitly. `--explain` reports
  resolution and checking time for each production or test view and
  validation counts for eligible functions. With JSON diagnostics, these
  records go to stdout and diagnostics go to stderr. If the compiler cannot
  verify its running image, it checks the program with reuse disabled.
  Add [`--emit-graph=json`](#inspect-module-and-call-boundaries) to inspect its
  checked source from CI.
- `zeo lint package.toml` adds warnings for trailing whitespace (`W0001`) and
  indentation tabs (`W0002`); `--deny-warnings` makes warnings fail CI. Both
  `check` and `lint` accept `--diagnostic-format=compact|json`. Packages with
  [host build steps](../reference/host-build-steps.md) still require a full build because
  their generated source must first be produced.
- `zeo fmt` formats the current package (`zeo fmt --check` is a read-only CI
  gate). It applies the [Zeo formatting style](../reference/formatting-style.md), including
  four-space indentation, block layout, and multiline lists, while preserving
  tokens (except safe trailing commas), comments, and literal text. Pass a source
  file or directory to format only that path; symlinks are not followed.
- `zeo test package.toml --list` shows discovered test cases; `--target NAME`
  selects a target, `--filter TEXT` selects matching case names, and `--profile
  iteration` selects optimized builds. Test executables and their cache live
  under `build/tests/`. A compile failure never runs an older test executable.
  See the [test layout guide](testing.md) and [test visibility model](../reference/testing-model.md).
- `zeo build` in a package directory selects its sole ordinary target (or sole
  executable alongside libraries), defaults to the `iteration` profile, and
  writes `build/TARGET` (or `.exe` on Windows, `.wasm` for components).
- `zeo run` uses the same defaults and launches the executable (`--` forwards
  remaining arguments to the program and returns its exit status).
- `zeo build --explain` reports checking, generated C, object compilation/reuse,
  and linking/reuse with artifact paths and input reasons. `--cache-dir DIR`
  moves the persistent `.zeo-cache` directory without moving the executable.

## Inspect module and call boundaries

`zeo check package.toml --target app --emit-graph=json` writes one JSON document
to stdout after all selected targets pass their usual checks. Omit `--target`
to inspect all manifest targets, omit the input to use the current directory's
`package.toml`, or pass a standalone source file or directory. Normal check
options still apply, including `--locked` and target platform options. On failure,
stdout is empty and diagnostics go to stderr. `--diagnostic-format=json` controls
the format of those diagnostics independently.

Graph inspection uses the same source loader, parser and semantic checker as
`check`. It emits no generated C, objects or executable and requires no native
code compilation. C and C++ header imports still require the normal header
inspection tooling. Host build steps have the same limitations as ordinary
`check`.

Version 1 has a top-level `schema_version` integer and a `targets` array, ordered
by target name. Each target is a separate graph with these fields.

| Field | Contents |
| --- | --- |
| `name`, `entry` | The manifest target name (null for standalone input) and the entry module ID. |
| `modules` | `id`, dotted module `path`, and sorted `files`. Use the opaque ID to join rows within a target. Package identities distinguish equally named modules in different packages. The standalone root has an empty path. Compiler and generated binding modules can have an empty file list. |
| `imports` | Importing `module`, `kind` (`zeo`, `c`, or `cpp`), written module path or decoded header `path`, effective `alias`, resolved module ID `target`, and `span`. The span covers the path and alias, including their intervening text. The loader can also contribute a namespace-qualified module edge at the first use of that path. |
| `symbols` | Source declaration `module`, `name`, `kind`, and name `span`. Kinds include functions, methods, records, enums, interfaces, tests, schemas, constants, statics, associated types and associated constants. `boundary` is `import` for `extern C`, `export` for `export C`, and null otherwise. `link_name` is the C symbol name for a C boundary and null otherwise. |
| `calls` | Calling `module`, containing declaration name span `caller`, written `callee`, call `span`, `target` and `candidates`. Simple dotted callee names omit whitespace, comments and generic arguments. Grouped and computed callees use source text before the argument list. A call span includes the full callee, including any leading grouping, and ends after the closing parenthesis. |

A span is `{file, line, column, end_line, end_column}`. Both endpoints use
one-based lines and UTF-8 byte columns, with an exclusive end. A tab counts as
one byte. Files are relative to the manifest directory or standalone source
directory when their resolved paths are inside it. External dependencies use
absolute paths. Windows paths use forward slashes and omit verbatim path
prefixes. Modules are sorted by ID and each source row array is sorted by file
and start/end position. Repeating a check on the same inputs produces the same
rows. The graph uses the source read by the current check, including after edits
that only move text.

A uniquely resolved direct call has a `target` with `module`, `name`, `span`,
`boundary` and `link_name`. These identify the original declaration through imports,
aliases, method selection and generic specialization. Calls into synthetic
bindings can name the target and boundary with a null declaration span.
If different checked instantiations select multiple declarations for the same
site, `target` is null and `candidates` contains those destinations. When the
checker yields no source declaration, `target` is null and `candidates` is empty.
Examples include indirect callback or dynamic dispatch, intrinsics, constructors,
uninstantiated templates, and unselected compile-time branches. The graph inventories source call
expressions, so it also includes calls that are folded at compile time. It does
not model runtime reachability, implicit calls introduced by lowering, or every
possible target of an indirect call.

For example, run this Python script from a package root. It confines foreign
declarations and header imports to `host.adapter`, keeps `domain.*` from
importing the adapter, and requires direct calls to the C function `spawn_raw`
to go through the adapter's `spawn_sanitized` wrapper. Set `adapter_file` to a
source file in the root package's trusted adapter. Its path identifies the
adapter even when a dependency uses the same dotted module path.

```python
import json
import subprocess
import sys

graph = json.loads(subprocess.check_output(["zeo", "check", "--emit-graph=json"]))
if graph["schema_version"] != 1:
    sys.exit("unsupported Zeo inspection schema")

adapter_file = "src/host/adapter/source.zeo"
failed = False
for target in graph["targets"]:
    modules = {module["id"]: module["path"] for module in target["modules"]}
    adapters = [module["id"] for module in target["modules"] if adapter_file in module["files"]]
    if len(adapters) > 1:
        sys.exit(f'{target["name"]}: ambiguous adapter source {adapter_file}')
    adapter_id = next(iter(adapters), None)
    wrappers = [
        symbol["span"] for symbol in target["symbols"]
        if symbol["module"] == adapter_id
        and symbol["kind"] == "function" and symbol["name"] == "spawn_sanitized"
    ]
    violations = []
    for edge in target["imports"]:
        owner = edge["module"]
        if edge["kind"] in {"c", "cpp"} and owner != adapter_id:
            violations.append((edge, "foreign header import outside host.adapter"))
        if (
            adapter_id is not None
            and edge["target"] == adapter_id
            and modules[owner].startswith("domain.")
        ):
            violations.append((edge, "domain module depends on host.adapter"))
    for symbol in target["symbols"]:
        if symbol["boundary"] and symbol["module"] != adapter_id:
            violations.append((symbol, "C declaration outside host.adapter"))
    for call in target["calls"]:
        destinations = [call["target"]] if call["target"] else call["candidates"]
        if any(dest["boundary"] == "import" and dest["link_name"] == "spawn_raw"
               for dest in destinations) and call["caller"] not in wrappers:
            violations.append((call, "call spawn_sanitized instead of spawn_raw"))
    for row, message in violations:
        span = row["span"]
        print(f'{span["file"]}:{span["line"]}:{span["column"]}: {message}', file=sys.stderr)
        failed = True
sys.exit(int(failed))
```

## Directory modules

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

## Persistent builds

Builds store separate per-file parsed ASTs (`parsed/`), sharded binary
semantic and checked-unit caches (`semantic-state/`, `semantic-units/`,
`checked/`, `checked-units/`), symbol-keyed C-generation metadata (`codegen/`),
generated C, object, and link artifacts in `.zeo-cache` beside the requested
executable. Use `--cache-dir DIR` to choose another cache and `--explain` to
report checking, C-content reuse, object compilation/reuse, and linking/reuse
with their input reasons:

```sh
zeo build app -o build/app.exe --cache-dir build/cache --explain
```

Successful checked results depend on source contents, module membership, and
the Zeo compiler executable. Source changes recheck the program; identical
generated caller C can still reuse caller objects after a private body edit.
Generated C is recomputed and compared, not assumed reusable merely because
checking was cached. Artifacts have SHA-256 integrity records; a missing or
damaged artifact is rebuilt. Link inputs are persisted separately. A cache lock
prevents concurrent writers and is released by the OS when the process exits;
a competing build waits, then reuses the published artifacts. Final output
publication is atomic and failed builds preserve an existing executable.

On Windows x64 the self-hosted compiler defaults to MSVC `cl.exe`. You can
[select clang-cl](../architecture/toolchain-internals.md#c-compiler-discovery-and-selection)
to compile the same generated C. An object hit can still require preprocessing
to verify the inputs. Switching drivers changes the native cache identity.

The Rust reference supports MSVC and depfile-capable Clang, `clang-cl`,
and GCC toolchains with controlled driver environments. Content
fingerprints cover compiler/tool binaries (including GCC `cc1` and `as`), probed
include search trees (including `#include_next` precedence chains), selected runtime
DLLs on MSVC, environment variables, driver implementation, and options. Tool inputs
are verified again before new artifacts are published. Ambient `CL`/`_CL_` flags
are rejected on MSVC-style Windows drivers. Unknown driver layouts and custom compiler
wrappers build normally with native reuse disabled; they still benefit from cached
successful checks and parallel compilation of dirty units. It validates object caches
across fresh compiler invocations using static C include-closure proofs on MSVC, static
local plus `-M`/`-MD -MF` depfile closures on GCC/Clang/`clang-cl`, and automatic
`/P` or `-E` preprocessor transcripts when a unit uses dynamic preprocessor constructs;
both validation passes check content digests. On Apple Silicon, Zeo validates the
toolchain probe in each build directory. Builds from different checkouts can share
artifacts when the resolved tools, SDK, environment, and search paths match.
Cached-object validation shares header digests within the build and checks a
file's identity, modification time, and change time before reusing its digest.
A fresh process reads the header contents again.

On Linux and macOS, the self-hosted driver compiles a private preprocessed
snapshot on a cacheable miss. It compares that snapshot with a live replay
and validates the corresponding dependency record, including system headers,
before saving the object. Zeo checks dependency contents again before output
publication. Ordinary generated units share static evidence for the runtime
include roots. External C and C++ inputs, package include directories, and
ambient include overrides such as `CPATH` can require a live transcript to
verify the selected headers. Adding, removing, or reordering package include
directories revalidates the affected C units. A volatile build can use a fresh
snapshot for the current output. The compiler's date and time values are held
constant during validation, and `__TIMESTAMP__` keeps its per-file value.

MSVC `cl.exe` and supported Apple Clang builds using Apple's system linker can reuse
linked executables and shared libraries. Apple linker reuse requires a complete
`-dependency_info` report, matching contents for the libraries it opened, and
continued absence of the paths where its searches failed. The next identical build
reports `link: reused` and `links: 0` with `--explain --timings`. Other linker
modes and incomplete reports conservatively relink. See [toolchain validation measurements](../../benchmarks/evidence/observations/toolchain-validation.md)
and [ADR-0038](../adrs/0038-parallel-depfile-native-object-caching.md) for dependency validation rules. After publishing new frontend or native artifacts, cached
entries outside active session locks and `observed/` state are automatically
pruned oldest-first once total managed cache size exceeds `512 MiB` or the
entry limit. The self-hosted compiler defaults to `32,768` entries and the Rust
reference defaults to `16,384`. Set `ZEO_CACHE_MAX_BYTES` and
`ZEO_CACHE_MAX_ENTRIES` to override these limits.

On Windows, the self-hosted compiler batches compatible generated C inputs
when using the detected MSVC toolchain. It compares each translation unit's
preprocessed bytes again after linking. The x64 MSVC driver can skip both
preprocessor calls for a cached native C object whose source and transitive
headers use ordinary quoted sibling includes. On capture, MSVC preprocesses
private copies made from the bytes used to compute the closure. The compiler
compares the candidate with a live replay and checks the file contents and
toolchain again before publishing the object or proof. The staging copy of
a reused object must match its cached digest. Missing records, angle or
macro includes, external header searches, long staging paths, C++ and
unsupported toolchains use replay.

On supported x64 MSVC builds, final replays for native sources can run in
parallel while their dependencies are pinned. Each source keeps its own
preprocessor output and object cache entry. `ZEO_NATIVE_JOBS=1` runs these
replays serially.

On Windows, when a full system link cache entry is valid, an executable or static library
already present at the requested build path can remain in place after final
validation if its digest matches. Missing or changed outputs are restored
from the verified cache image. Link reuse verifies the bytes of explicit
and package-provided libraries against the link inputs before publication.
MSVC reports these staged libraries by name. On reuse the compiler checks
that the same physical implicit library is still the first match in the
ordered search and has the same digest. With automatic MSVC selection,
executable link records for staged libraries require pre-link read-sharing
guards for the observed implicit libraries. The driver covers the standard
MSVC and hosted Windows runtime libraries with a bounded search. A link with
an uncovered implicit library still produces the executable. Staged shared
builds relink. An incremental build verifies the slot's object
contents before reuse and keeps the previous slot PDB until the output is
replaced. If publication of the new PDB fails, the compiler restores the
previous output. Cache pruning leaves published slot PDBs in place because a
debugger may still open an older image that refers to one by its absolute path.
Remove an abandoned slot PDB only after retiring all images that reference it.

When build caching is enabled on Windows, LLD stores native code generated
from Clang ThinLTO bitcode in `thinlto/` under the build cache. LLD can reuse
these entries across builds even when Zeo recompiles the bitcode objects.
`--no-cache` disables the ThinLTO cache.

Programs with generic specializations use one native object per function.
Equivalent type/value applications share a canonical specialization across
importing modules. Object reuse depends on the emitted body, referenced types
and selected function symbols, compiler identity, profile, and toolchain inputs.
Changes to defaults or implementations rebuild their changed objects and relink;
unchanged callers remain reusable. Lifetime names do not enter native type keys.
`--explain` reports specialization compilation and reuse separately.
Source-oriented `emit-c` output still groups functions by source file.

## Targets, profiles, and runtime checks

Build a manifest with `zeo build package.toml -o build/app.exe --target app
--profile iteration --explain`. Imports resolve from the package's source root;
the selected target identifies the module containing `main`. A sole target is
selected automatically. The manifest supports:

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

Declare verification-only suites under
[`[law-targets.NAME]`](source-verification.md#check-cross-module-properties-in-package-law-targets).
These suites use their own root modules and are selected by `zeo verify`.

| Profile | Optimization | Debug information | Cross-unit optimization |
| --- | --- | --- | --- |
| `debug` | `/Od` or `-O0` | On | Separate units, LTO off |
| `iteration` (default for `build`/`run`/`serve`) | `/O2` or `-O2` | On | Separate units, LTO off (supports `lto = "thin"`) |
| `shipping` | `/O2` or `-O3` | Off | `/GL` + `/LTCG`, or `-flto` |

Profile sections are optional and default to this table. Each supports
`debug-info`, `float-mode` (`"strict"` or `"fast"`), `linker` (`"auto"`,
`"system"`, `"lld"`, or `"mold"`), and (for `debug` / `iteration`)
`incremental-link`. `iteration` also supports `lto = "thin"`, and `shipping`
supports `lto = "off"`, `"thin"`, or `"auto"`.
CLI builds accept `--float-mode`, `--linker`, `--lto`, and `--incremental-link`;
changing only `linker` or `incremental-link` reuses previously compiled objects,
while changing `float-mode` invalidates affected native artifacts cleanly.
The optimization spellings are `none`, `speed`, and `maximum`, respectively;
cross-unit-inlining is `explicit` for debug/iteration (only functions and generic
implementations explicitly marked `inline fn` are inlined across C units,
recording their bodies in caller cache inputs) and `allowed` for shipping.
Unsupported keys, profile names, conflicting profile boundaries, and unknown
manifest versions fail explicitly. Manifests support `executable`,
`static-library`, `shared-library`, and `component` targets, `[dependencies]`,
`package.lock`, and `[build-steps]` (see [host build steps](../reference/host-build-steps.md));
arbitrary build scripts and freestanding machine targets remain future work.
`--profile` also works for direct source inputs (`zeo emit-c` and `zeo test`
default to `debug`; `zeo build`, `zeo run`, and `zeo serve` default to `iteration`).

On Windows, Linux, and macOS, the self-hosted compiler can compile independent
native C and C++ cache misses concurrently. `ZEO_NATIVE_JOBS` sets the maximum
number of concurrent native compile processes per invocation. Supply a decimal
integer from 1 through 32. Use `1` for serial compilation. By default Zeo uses
up to four jobs, capped by the available logical processors. The native compile
limit is separate from `zeo test --jobs`. A Zeo build launched by a native
compiler wrapper uses one job within the wrapper's existing slot. Changing
the limit preserves compatible cached objects and executable results.

During checked iteration builds with MSVC, Zeo refills available workers
within generated C batches. It reports C compiler diagnostics in source
order. A private edit still recompiles only the generated units whose
object inputs changed.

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

```sh
zeo build main.zeo -o app --profile shipping --runtime-checks off
zeo build package.toml -o app --profile debug --runtime-checks off
```

Checks default to **on**. With checks off, violating an implicit arithmetic
precondition (overflow, zero divisor, or invalid shift count) is undefined
behavior; neither wrapping nor a panic is guaranteed. Explicit `std.num.checked_*`,
`std.num.wrapping_*`, and `std.num.saturating_*` operations keep their contracts
and failure behavior. Type checking and literal-range diagnostics remain enabled.
The option does not change floating-point accuracy, error returns, or cleanup.
This option does not by itself provide microcontroller or freestanding target
support. `--explain` reports the effective setting; changing it invalidates
native output, and generated C preserves it for independent compilation.

Source diagnostics retain original locations. Generated C uses function-level
`#line` mappings, including for inlined functions. Editable sources within the
root package directory keep their workspace-relative paths under `workspace/`.
For an editable dependency outside that directory, Zeo uses `packages/<digest>/`
followed by the package-relative path. The digest is the part after
`@editable:` in the dependency's ID in `package.lock`.

Identical checkouts can reuse generated C and objects compiled from that C
with a shared `--cache-dir` and `--package-cache`, including when they use
`c import`. The `C` and `objects` counts in the `--explain` summary cover
those units. Handwritten C files listed in `common-sources`, `native-sources`,
or `[c].sources` use a separate cache. Zeo can reuse editable C objects across
checkouts when a static dependency proof establishes that compilation is
independent of physical paths. It checks the source, headers, and include
search results in the current checkout before reuse. Path-sensitive code such
as `__FILE__`, closures that require preprocessor replay, and LTO builds keep
their physical-path cache identities. Use `--timings` to see the handwritten
C counters `native_source_objects_reused` and `native_source_objects_compiled`.

Supported Apple Clang builds using the system linker can also reuse editable C
with debug information. Zeo maps each editable package's C debug paths under
`/__zeo/c/<digest>/`, where `<digest>` is the part after `@editable:` in that
package's ID in `package.lock`. Map this directory to the checkout containing
the package's manifest when debugging. For one package in LLDB, use
`settings set target.source-map /__zeo/c/<digest> /path/to/package`.
Retain the build cache so LLDB can load the object files referenced by the
linked image. If an object needs to be recreated, Zeo relinks when its
timestamp no longer matches the cached debug map. Other toolchains keep
physical-path cache identities when emitting handwritten C debug information.

On macOS, cached native builds with debug information and LTO off retain the
generated Zeo object files used by the executable's debug map. Keep the cache
and use `breakpoint set --file main.zeo --line 3` in LLDB. To display
source from an editable root package, map the `workspace/` directory under
the cache's `generated/` directory to the directory containing
`package.toml`. For example, if you built with `-o build/dbg_bin`, the
default cache is beside that executable. In LLDB, run
`settings set target.source-map /path/to/package/build/.zeo-cache/generated/workspace /path/to/package`.
Iteration optimizes the code and may inline calls or remove breakpoint
locations. Use file and line breakpoints for Zeo functions, whose compiled
symbols use generated names. On macOS, `--no-cache` discards the temporary
objects, and cache eviction can remove debug objects used by older builds.

In native debug builds, a panic from a source-level runtime check prints the
Zeo file and line of the failing operation after the panic message. This
includes integer arithmetic, asserted conversions, array and slice checks,
asserted allocation, and null callback calls. These panics exit with
status 101 in debug, iteration, and shipping. Iteration and shipping print
the panic message alone. Runtime failures without a source location print
their existing diagnostics in every profile.

MSVC records these editable source paths under the build cache's `generated/`
directory in the PDB. Map its `workspace/` subdirectory to the directory
containing the root `package.toml`. For each external editable dependency,
map `generated/packages/<digest>/` to that package's directory. In a
[VS Code Windows C++ debug configuration](https://code.visualstudio.com/docs/cpp/launch-json-reference#_sourcefilemap),
use this entry when the root package is open and the cache is at `C:\build\zeo-cache`.

```json
"sourceFileMap": {
    "C:\\build\\zeo-cache\\generated\\workspace": "${workspaceFolder}"
}
```

MSVC debug builds keep integrity-checked PDBs at the absolute cache paths
embedded in the executable. Retain the cache for debugging. GCC embeds debug
information in the executable. Full statement-level debugger stepping is not
yet implemented.

`--explain` identifies source membership/content, compiler, generated C,
toolchain, and profile changes separately. Changed inputs cause checking or
native work; an unchanged downstream C artifact can still preserve object reuse.
Profile changes affect object/link fingerprints without changing type checking.

### Native targets

The default native target uses the OS and architecture Zeo was built for.
Use `--native-target ARCH-OS` with `zeo check` or `zeo emit-c` to resolve
compile-time predicates for a different native target. For example, both of
these commands select 64-bit pointers and Linux, with AArch64 as the architecture.

```sh
zeo check package.toml --target app --native-target aarch64-linux
zeo emit-c package.toml -o build/app-c --target app --native-target aarch64-linux
```

`--target NAME` selects the named manifest entry. The native target syntax
accepts `linux`, `windows`, or `macos` for the OS and lowercase architecture
names such as `x86_64`, `aarch64`, and `riscv64`. The first two select
64-bit pointers and offer 32-bit atomics unless disabled. For other
architectures both architecture predicates are false, pointer width defaults
to Zeo's host width, and atomics default to off. Use `--target-pointer-bits`
and `--target-atomics` to describe those targets as needed. WebAssembly targets
use `--platform` or the selected manifest entry's platform.

`zeo build` uses the host toolchain by default. For a cross build, install Zig
and set `CC="zig cc"`. Zeo passes the selected target to Zig for generated C,
package C and linking. The supported targets are `x86_64-linux` and
`aarch64-linux` (GNU libc), and `aarch64-macos` (Mach-O with Zig's macOS
SDK support). Zig 0.15.2 is a tested toolchain for this matrix. An explicit
native tuple that matches the host keeps the driver's host configuration
and SDK selection. On Apple Silicon, when Zig's linker cannot resolve
symbols using the automatically selected SDK, Zeo can retry linking with
Zig's bundled macOS libraries at the minimum version recorded by the link
inputs. The default driver configuration honors `MACOSX_DEPLOYMENT_TARGET`
when the inputs support that version. If the native compiler produced
objects that require a newer macOS release, the build reports the conflict
before publishing an executable. An explicit SDK or fixed compiler flags
keep the supplied link configuration.

```sh
CC="zig cc" zeo build package.toml --target app --native-target x86_64-linux -o build/app-linux-x64
CC="zig cc" zeo build package.toml --target app --native-target aarch64-linux -o build/app-linux-arm64
CC="zig cc" zeo build package.toml --target app --native-target aarch64-macos -o build/app-macos-arm64
```

In PowerShell, set `$env:CC = 'zig cc'` before running the build commands.
Zeo first tries the entire `CC` value as an executable path. For a driver with
arguments, use whitespace to separate arguments and quote paths containing
spaces, as in `"/path with spaces/zig" cc`. On Windows, use double quotes for
paths containing spaces. An unquoted path such as `C:\Tools\zig.exe cc` keeps
its backslashes. Zeo passes these arguments directly to the executable.
Shell expansion, pipelines, and redirection are unavailable.

Cross builds select the matching `[c.<target>]` and `[native-assets.<target>]`
entries throughout the package graph. Supply target-compatible relocatable
objects or regular static archives for package assets and `--link-input`.
Use macOS objects for Mach-O link inputs, including archive members.
Use explicit C ABI declarations (`extern C`) to call handwritten C. Cross
builds reject package C++ sources and C and C++ header imports. Header imports
require host libclang, so the same restriction applies to `check` and `emit-c`.
Use the Zig driver's default linker with `--linker auto` or `--linker system`.
Incremental linking is unavailable for cross builds. Zig's Mach-O linker
uses ordinary optimized objects for shipping builds with `--lto auto`.

Cross builds store cache data under `targets/ARCH-OS` inside the normal
`.zeo-cache` or the supplied `--cache-dir`. Zig builds reuse checked source
and generated C where valid. They recompile and relink because Zeo lacks a
validated Zig compiler and linker dependency closure. `zeo run` accepts only
the host native target. Copy a cross-built executable to the corresponding
OS and CPU to run it. Set its executable bit on Unix if it was built on
Windows. For other cross targets, use `emit-c` with a matching toolchain.

Native builds and C emitted with `--native-target` check x86-64, AArch64,
and ARM64EC as distinct compiler targets. On `arm64ec-windows` both
architecture predicates are false. Generated C also checks Linux, Windows,
or macOS against the C compiler's target.
The native target participates in the checked cache identity, so switching
architecture rechecks the selected branches even when the OS and pointer
width stay the same.

## Locked source packages and native inputs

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
`support.answer()`. A qualified reference can discover an existing submodule.
Unresolved references are diagnosed during checking. Use an explicit import
such as `use codec_v1.read as reader;` to require the `read` submodule.
In a value expression, a visible local binding or static at the start of a
dotted path takes precedence over a package constant. Use a distinct import
alias to access the constant. The package alias remains available in type
positions.
The leading dependency alias selects the package and takes
precedence over a same-named local module. Only declared dependencies are
available, and imported declarations must be public. Package imports are
explicit in each source file; hosted `std` is not imported automatically.
Packages may declare `namespace = "core"` under `[package]` to import their
own public modules with `use core;`. This lets Core tests call
`core.testing.expect(...)` without depending on hosted `std`. Hosted packages
can likewise expose their own namespace, such as `use std;` and
`std.testing.expect(...)`.

For a hosted application, `zeo init` declares `zeo-std` under the alias `std`.
For a portable library, declare `zeo-core` directly to use its modules:

```toml
[dependencies]
core = { registry = "zeo", package = "zeo-core", version = "0.2.3" }
```

Run `zeo fetch` and import the modules you need, for example
`use core.ascii as ascii;` for `ascii.is_digit(...)`. Both first-party packages expose compiler
operations such as `core.mem.len(...)` and `std.mem.len(...)`.

Formatting uses package modules. With a dependency version that provides
`fmt`, call its functions through the package root (for example,
`core.fmt.write_text`) or import the module explicitly with
`use core.fmt as fmt;`. The former `intrinsic.fmt` family has been removed.

Standalone programs and compiler fixtures can access primitives directly with
`use intrinsic;` and `intrinsic.mem.len(...)`. A family can also be imported
with `use intrinsic.mem as mem;`. If an older standalone file used `use std;`
solely for primitives, change the import to `use intrinsic;` and qualify its
calls with `intrinsic.`. For library APIs such as `std.console.println`, keep
`use std;` and build through a manifest that declares the library.

Published packages live in a source store. Install payloads at
`STORE/REGISTRY/PACKAGE/VERSION/package.toml`, with the manifest's source root
beside it. Each dependency package has a `package.toml`; library packages may
omit targets. Source names and versions must match their requested coordinates.
Packages can declare `minimum-compiler-version = "0.2.0"` under `[package]`.
Zeo checks this version floor before loading package source, so the compiler
and library can release independently. The version floor cannot distinguish two
development builds with the same package version. An unknown manifest field may
mean a misspelling or a stale binary; the diagnostic points to `--build-info`
for that check.

Versions currently require exact `major.minor.patch` values; version ranges
are not yet implemented. `zeo fetch` downloads missing `.tar.gz` source archives
and writes the lockfile. The self-hosted CLI needs `curl` on PATH for downloads.
An already populated cache needs no network access. Fetch checks package identity,
archive contents and existing lock hashes before installing new packages.
First-party `zeo` packages come from `zeo-stdlib`
GitHub Releases: the `PACKAGE-vVERSION` tag contains `PACKAGE-VERSION.tar.gz`.
Archives have `package.toml` and the source root at their top level, with an
optional `wit/` tree. If the release repository is private, install a GitHub CLI
version that lists `--output` in `gh release download --help`,
run `gh auth login` with an account that has read access, then use `zeo fetch`.
Zeo tries the public URL first and uses `gh release download` for a private
asset. Use `--github-repo OWNER/REPO` when the library lives in another GitHub
repository. Other registries require `--registry-url HTTPS_BASE`, which serves
`REGISTRY/PACKAGE/VERSION.tar.gz`; an HTTP base is also accepted for local
development.

```sh
zeo fetch package.toml --package-cache STORE
zeo build package.toml -o build/app.exe --package-cache STORE --locked
```

The default store is `.zeo-packages` beside the root manifest. `zeo lock`
resolves sources already installed there without network access. Both commands
atomically write `package.lock`. When a lock already exists, `zeo fetch` verifies
its source bytes and does not update it. Builds never change resolution or
access the network; a missing lock, missing installed dependency, changed
alias/source relationship, or damaged published payload is an error. Every
manifest with dependencies requires a lock; `--locked` also requires one for
dependency-free manifests.

The TOML lock records package source/name/version, dependency-alias edges,
editable path relationships relative to the root package, and published payload
SHA-256 integrity. Integrity covers relative file/directory names and bytes in
`package.toml`, the complete source-root tree, and an optional `wit/` tree;
links and external payload paths are rejected. Loaded published module membership
and source bytes are checked against that snapshot before compilation. Published
packages cannot depend on editable paths. Dependency cycles are rejected even
before loading imports.

Packages can list C translation units under their source root:

```toml
common-sources = ["src/native/portable.c"]
native-sources = ["src/native/host-shim.c"]
wasi-sources = ["src/native/wasi-shim.c"]
```

Zeo compiles `common-sources` for either target with its selected C toolchain.
It adds `native-sources` for native targets or `wasi-sources` for Wasm targets.
`[c].sources` also selects native C files and supports package include directories,
macro definitions, and a C language standard. Use `[c.windows-x64]`,
`[c.windows-arm64]`, `[c.linux-x64]`, `[c.linux-arm64]`, or `[c.macos-arm64]` to add sources and
include directories or override macros for that native target.
See [Build a C-backed package](../reference/c-interop.md#build-a-c-backed-package).
`common-sources` and `native-sources` continue to use Zeo's strict C11 settings.
`wasi-sources` also accepts C++20 files with a `.cc`, `.cpp`, or `.cxx` extension.
For a freestanding mixed build, see
[incremental builds with C and C++ dependencies](../architecture/toolchain-internals.md#incremental-builds-with-c-and-c-dependencies).
Sources cannot appear in both the common
and target-specific lists. A package with host native code must declare a WASI
backend before a component can depend on it. Each source retains its original
directory for local C includes. On host builds, editable packages key each
`native-sources` or `[c].sources` object by the C file's content hash, compile
settings, validated header dependency closure, and package path set. Editing
unrelated `.zeo` files reuses compiled C objects. Published package payloads
and `wasi-sources` still hash the full source-root tree, and package locks
cover published files. When the native toolchain has a validated identity,
unchanged package inputs reuse compiled objects and their link. Other
toolchains recompile the C sources on each build.

### Native dependencies on freestanding Wasm

A freestanding module can declare `zeo-std` or `zeo-core` to use primitives
such as `std.num.wrapping_add` or pure Zeo functions. With no other native
requirements, Zeo includes the standard libraries' C sources only when the
built artifact can reach a foreign call or reference. Zeo resolves `comptime if`
branches and generic specializations before selecting those sources.

If the application supplies its own C shim, Zeo normally includes the native
sources of its dependencies too. A C file can call another package's C
functions without declaring them in Zeo. For a self-contained shim, set
`native-dependencies = []` on the freestanding target:

```toml
[targets.wasm32]
kind = "shared-library"
platform = "wasm32-freestanding"
root-module = "app"
native-dependencies = []
```

If the shim calls C from a dependency, list its manifest alias, for example
`native-dependencies = ["codec"]`. Zeo includes that package's native inputs
and their transitive dependencies. The application's own sources and packages
that own reachable C imports are included independently of this list. The
setting also applies to `wasm64-freestanding`.

### Prebuilt host assets

Prebuilt objects or static libraries can instead be selected for each supported
native target. Place the files under the package source root and declare their link
inputs in dependency order:

```toml
[native-assets.windows-x64]
link-inputs = ["src/native/windows/shim.lib"]
[native-assets.linux-x64]
link-inputs = ["src/native/linux/libshim.a"]
[native-assets.linux-arm64]
link-inputs = ["src/native/linux-arm64/libshim.a"]
[native-assets.macos-arm64]
link-inputs = ["src/native/macos-arm64/libshim.a"]
```

The selected inputs propagate through dependencies into ordinary `build`, `run`,
and `test` commands. Published package locks cover their exact bytes. Missing
target entries and changed assets fail before linking. The source archive can
include the recipes used to produce these assets.
Use `.obj` or `.lib` for Windows x64 and Arm64 and `.o` or `.a` for Linux x64,
Linux arm64, and macOS arm64. Apple Clang produces thin Mach-O relocatable objects for
`macos-arm64` link inputs.

Logical identities include the published source/name/version or the editable
package's name and relative source relationship. Content hashes remain separate:
ordinary editable source changes require no lock update and preserve declaration
identities and unobserving caller objects. Two published versions have different
symbol identities even when their declarations have the same names. Nominal user
types (`struct`, `resource struct`, `enum`, and `interface`) use these
package-qualified identities. Native symbols and artifact filenames use stable
SHA-256 encodings of logical declaration identities, independent of cache paths.

## Source diagnostics

Source diagnostics provide source highlights, actual/expected types, related
declarations, and repair guidance. For example, returning `true` from an `i32`
function highlights `true` and points back to the declared `i32` return type.
Argument mismatches point to the parameter declaration, including across files.
Duplicate and visibility errors retain their earlier declarations.

Diagnostics default to human-readable output. Use
`--diagnostic-format=compact` for one line per diagnostic, in the form
`path:line:column: severity[code]: message`. Diagnostics without a source
span omit the coordinates. `--diagnostic-format=json` writes a JSON object
with a `diagnostics` array to stderr. With JSON diagnostics, the build
`--explain` option writes build reasons to stdout so stderr remains valid JSON.

Set `ZEO_OUTPUT` to `human`, `compact`, or `json` to choose the default
for a process. Values are case-insensitive. The last explicit
`--diagnostic-format` option takes precedence where the command accepts it.

Look up any reported code with [`zeo explain`](#self-documenting-cli).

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
