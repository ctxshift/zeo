# Language server architecture

The Rust reference and self-hosted compiler each provide a native `zeo-lsp`
stdio server. The editor client starts the matching server for its extension
host. It keeps lexical grammar highlighting available during startup and
when the server is disabled or unavailable.

## Architecture

A TypeScript client uses `vscode-languageclient` to start the packaged
`zeo-lsp` over standard input and output. Use standard Language Server Protocol messages so other editors
can use the same server. This follows VS Code's documented
[client/server extension architecture](https://code.visualstudio.com/api/language-extensions/language-server-extension-guide).

Each server uses its compiler's frontend and keeps protocol handling outside
the parser, type checker, ownership checker, and comptime evaluator. The
[self-hosted server](../../compiler/src/lsp/) and
[Rust server](../../src/bin/zeo-lsp.rs) have independent implementations.
The analysis API accepts a source snapshot and explicit project/target settings,
and returns diagnostics and available semantic information. It must not require
C emission, native compilation, or linking. Do not duplicate language rules in
TypeScript or launch a full build on every keystroke.

The server is a separate binary so its lifecycle and protocol can evolve without
changing the compiler CLI. Analysis sessions account for the workspace folder, package, selected target,
and configuration. A loose
file uses its directory for import resolution, matching current CLI behavior.
The Rust reference uses pinned `lsp-server` for message framing and initialization, with
the repository's Rust toolchain. Protocol conversion stays outside the compiler.

## Rust reference protocol and settings

Run `zeo-lsp` with an LSP client over stdin/stdout. Only protocol traffic
goes to stdout. The self-hosted source distribution installs its own language
server. Use the [editor guide](../../editors/vscode/README.md) for setup. `zeo-lsp --version`
prints the matching compiler version without starting a protocol connection.
The compiler and server both report a `language surface` fingerprint in
`--build-info`. It identifies the parser and editor-facing intrinsic reference
and vocabulary shipped with the binary.

The server advertises full document synchronization and UTF-16 positions. It
debounces edits for 30 ms and runs at most one analysis worker. Edits, watched
file changes, configuration and workspace changes invalidate the whole pending
revision; superseded results cannot replace current diagnostics. Comptime and
reflection check cancellation during evaluation, with compiler-stage checks
between reflection, specialization and checking. Parsing and ordinary checking
currently finish their active stage before cancellation takes effect.

Initialization options (or `workspace/didChangeConfiguration.settings.zeo`)
accept `manifest`, `target`, `packageCache`, `pointerBits`, `comptimeInputs`
(name-to-file-path map), `comptimeSteps`, `comptimeMemory` and
`comptimeMilliseconds`. Relative manifests resolve from the workspace root;
other paths resolve beside the selected manifest or loose file. A `projects`
map keyed by workspace-folder URI supplies separate options per root. Without
an explicit manifest the nearest `package.toml` inside the workspace is used;
ambiguous targets produce a diagnostic rather than selecting one silently.
Select the implementation target to check same-file and paired sibling unit
tests, or select an integration target to check imports against the package's
public API. The [test layout guide](../guides/testing.md) shows both contexts.
Editor evaluation limits are capped at 100,000 steps, 16 MiB of cumulative
allocation charges, and 1,000 ms per evaluation. They can be lowered.

Clients forward watched changes for `.zeo` files, manifests and lockfiles. For
clients supporting dynamic registration, the server registers watches for the
resolved comptime-input directories, including automatically discovered nested
packages. Other clients must forward declared-input changes themselves.
Closing a document restores disk contents; workspace
removal clears its diagnostics. Untitled documents have isolated virtual paths
and receive local analysis without writing temporary source files. Unsupported
URI schemes are ignored. Run the [editor protocol suite](../development/test-suites.md#editor-protocol-checks)
with prebuilt executables. Run the Rust reference protocol and library suites
with `mise run test:rust -- --test lsp` and `mise run test:rust -- --test analysis`.
The protocol suite checks compiler vocabulary and intrinsic signature coverage
against the editor and opens the example corpus over stdio. Fetch optional
vendor sources with `node ../../scripts/dev.ts examples package fetch` from each example
package directory to include its foreign-header analysis.

## Rust reference analysis API

The Rust CLI uses the same library that exposes `zeo::analysis`. The public
entry point is `Session::capture(input, overlays)`, followed by
`Snapshot::analyze()`. Capturing freezes loaded source text, editor versions,
selected target, declared comptime inputs and evaluation settings; analysis
consumes those captured inputs without rereading source files. Settings belong
to the project/session and are passed explicitly through the compiler. There is
no process-global comptime configuration.

`Overlays::set(path, version, text)` replaces disk text or adds an unsaved source
file. `remove(path)` restores disk behavior on the next capture. Directory
membership combines disk files and unsaved buffers, including imported sibling
modules and editable path dependencies. Existing path ancestors are canonicalized
so manifest paths and editor paths identify the same buffers on Windows.

Analysis returns the compiler's structured diagnostics, captured documents, and
available declarations. Successfully resolved function signatures remain available
after body errors. A declaration's `checked` flag is true only after the complete
project passes checking. Syntax recovery retains successfully parsed declarations;
unavailable signatures remain `None`. The optional semantic index records compiler
resolutions for names, fields, imports and generic operations. Hover and definitions
use that index; operations with several resolved generic targets return each target.
Generated fields navigate to the actual record builder declaration. Symbol searches
cover captured projects and imports, including retained declarations in invalid files.
Requests during a pending revision return `ContentModified` rather than stale ranges.
Rename emits versioned document edits and rejects incomplete or ambiguous analysis,
generated references, read-only package sources, changed disk inputs and name collisions.
Associated contracts and implicit import aliases currently require an explicit manual
change; the server declines those renames instead of emitting incomplete edits.
Ordinary CLI compilation skips index collection.

For generated WIT definitions, the server publishes a temporary Zeo source
outside the workspace. It reuses a location only while the file and any open
editor buffer match the generated text. When the input changes, earlier
locations remain readable until the server closes.

Completion can reuse resolved enum variants at a checked match site, including
while typing a single incomplete arm. The server revalidates the project inputs
before returning those candidates. Other completions use an isolated analysis
with a temporary identifier at the cursor. The checker supplies visible locals,
imports, functions, types and receiver members. The probe preserves editor
buffers and runs without publishing diagnostics or writing files. One completion
worker may run alongside the diagnostics worker. New requests replace queued
completion work, and edits or cancellation discard superseded responses.

Quick fixes use compiler suggestions with captured byte ranges converted to UTF-16.
They return versioned edits only; the server never applies them. Machine-applicable
fixes are preferred, and tentative suggestions carry a `Review` label. Requests
for unrelated action kinds return no actions. Read-only or changed disk sources
and invalid ranges cannot produce edits.

Semantic tokens classify resolved declarations and references. Generated members
retain their real builder origin and carry a `generated` modifier. Unresolved or
conflicting classifications are omitted so the grammar can continue highlighting.
The extension maps standard token types to Zeo TextMate scopes following VS Code's
[semantic token mapping](https://code.visualstudio.com/api/language-extensions/semantic-highlight-guide).

Manifest targets use the existing explicit selection rules. Locked dependencies
must already be available locally. Analysis never fetches packages, updates a
lockfile, opens a persistent build cache, emits C, invokes native tools or executes
build steps. Projects declaring build steps currently receive an unavailable
generated-dependency diagnostic. Manifest/lockfile contents are read from disk;
editor overlays currently apply to Zeo source files only. Target discovery reads
Zeo sources and follows module imports. C++ header inspections are reused within
the server process and revalidated against the importer and header contents,
including transitive headers.

The snapshot is immutable once captured; capture itself is not an atomic
filesystem transaction. The protocol layer must track input revisions and discard
superseded results. Comptime/reflection budgets apply per analysis; the protocol
layer owns cancellation and document lifecycle handling.

Integration tests compare CLI and library diagnostics (including Unicode/CRLF,
syntax and ownership failures), freeze unsaved versions across later changes,
retain partial declarations/signatures, isolate concurrent target/input settings,
and verify read-only dependency handling. Run them with:

```sh
mise run test:rust -- --test analysis
```

## Revisions and workspace boundaries

Capture the content and version of each analyzed document and dependency.
Keep revision-local results out of the CLI's persistent build cache. Cancel
superseded work and discard results whose source version no longer matches.
Map byte ranges from the captured snapshot to LSP positions. Preserve
explicit project and target selection, including for unsaved documents and
read-only packages. Resolve local inputs without running host steps,
launching native programs, or fetching dependencies during analysis.

The editor gates native server startup on workspace trust and uses the binary
for the extension host's OS and architecture. See
[repository test suites](../development/test-suites.md) and
[compiler comparison](../development/compiler-differential.md) for Rust
library and protocol checks and self-hosted CLI/LSP replay.
