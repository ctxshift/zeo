# Language server plan

## Status and scope

The shared Rust compiler analysis library and the `zeo-lsp` stdio diagnostics
server are implemented. The Windows x64 extension bundles and launches the native
server with trust gating, version checks and bounded recovery. This document describes
the implementation direction; Bees holds the work breakdown and dependencies.

The server provides diagnostics, hover, definitions and document/workspace symbol
search, completion, call signature help, references, guarded rename, compiler quick fixes and semantic
highlighting for analyzed `.zeo` files. Keep the
existing grammar available while analysis starts, fails, or is disabled.

## Architecture

Ship a native Rust executable named `zeo-lsp` with the extension. A small
TypeScript client uses `vscode-languageclient` to start it over standard input
and output. Use standard Language Server Protocol messages so other editors
can use the same server. This follows VS Code's documented
[client/server extension architecture](https://code.visualstudio.com/api/language-extensions/language-server-extension-guide).

Both the CLI and server use one Rust compiler library. Keep protocol handling
outside the parser, type checker, ownership checker, and comptime evaluator.
The analysis API accepts a source snapshot and explicit project/target settings,
and returns diagnostics and available semantic information. It must not require
C emission, native compilation, or linking. Do not duplicate language rules in
TypeScript or launch a full build on every keystroke.

The server is a separate binary so its lifecycle and protocol can evolve without
changing the compiler CLI. Initially use one server per workspace folder, with
analysis sessions keyed by package, selected target, and configuration. A loose
file uses its directory for import resolution, matching current CLI behavior.
The server uses pinned `lsp-server` for message framing and initialization, with
the repository's Rust toolchain. Protocol conversion stays outside the compiler.

## Running the diagnostics server

Build with `cargo build --locked --bin zeo-lsp`. Run `zeo-lsp` with an LSP client
over stdin/stdout; only protocol traffic goes to stdout. `zeo-lsp --version`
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
public API. The [test layout guide](testing.md) shows both contexts.
Editor evaluation limits are capped at 100,000 steps, 16 MiB of cumulative
allocation charges, and 1,000 ms per evaluation. They can be lowered.

Clients forward watched changes for `.zeo` files, manifests and lockfiles. For
clients supporting dynamic registration, the server registers watches for the
resolved comptime-input directories, including automatically discovered nested
packages. Other clients must forward declared-input changes themselves.
Closing a document restores disk contents; workspace
removal clears its diagnostics. Untitled documents have isolated virtual paths
and receive local analysis without writing temporary source files. Unsupported
URI schemes are ignored. Run protocol tests with
`mise run test -- --test lsp` and library tests with `--test analysis`.
The protocol suite checks compiler vocabulary and intrinsic signature coverage
against the editor and opens the example corpus over stdio. Fetch optional
vendor sources with `node ../../scripts/dev.ts examples package fetch` from each example
package directory to include its foreign-header analysis.

## Shared analysis API

The CLI now uses the same Rust library that exposes `zeo::analysis`. The public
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
mise run test -- --test analysis
```

## Compiler preparation and remaining work

Current interfaces provide a useful starting point:

- `src/workspace/project/` (and `src/workspace/project.rs`) loads modules through a shared source provider. The analysis
  layer combines disk content with versioned editor buffers without saving them.
- `src/semantic/check/` (and `src/semantic/check.rs`) shares checking between the CLI and analysis. Optional signature
  collection retains partial semantic information; an optional reference index
  records the checker's resolved identities for editor navigation.
- `src/diagnostics.rs` already records byte ranges, related locations, codes,
  notes, and suggested edits. Map those byte ranges from the exact analyzed
  snapshot to LSP positions; terminal display columns are not protocol positions.
- `src/semantic/comptime/config.rs` defines owned settings. Project snapshots carry their
  own settings and each evaluation creates its own bounded state.

Start with debounced project analysis and immutable snapshots. Add dependency
tracking and incremental reuse where measurements justify them. Unsaved results
must not populate the CLI's persistent build cache. Preserve compiler diagnostics
for saved files under the same configuration, subject to documented editor
resource limits and unavailable dependencies.

## Document and workspace behavior

Use LSP initialization, shutdown, document synchronization, and capability
negotiation. Begin with full document synchronization and push diagnostics;
incremental synchronization can follow. Negotiate position encoding with UTF-16
as the baseline. See the [LSP specification](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/).

Track document versions and dependency revisions. Cancel superseded work and
discard results if any analyzed input changed. Clear obsolete diagnostics on
fixes, file deletion, project removal, and ownership changes. Closing a buffer
restores disk content and triggers dependent analysis. Watch `.zeo` membership,
manifests, lockfiles, and declared comptime inputs. Handle URI escaping, Windows
paths, CRLF, non-ASCII text, and unsaved/untitled documents explicitly; untitled
files receive local analysis until they have a resolvable project location.

Expose project/target selection instead of guessing when several manifest targets
exist. Resolve locally available locked dependencies without fetching packages or
modifying the lockfile. Report missing dependencies as project diagnostics.
Apply configured comptime step, memory, and time limits, with cancellation checks;
do not execute host build steps or native programs during background analysis.

In an untrusted workspace, retain lexical highlighting and disable native server
startup until trust is granted. Treat an optional custom server path as a trusted
user setting, not something a repository can silently use to launch a program.

## Delivery slices

| Slice | Deliverable and acceptance |
| --- | --- |
| Shared analysis | Library used by CLI and server; source overlays; session-local configuration; saved-source diagnostic parity; two sessions with different targets remain isolated. |
| Live diagnostics | LSP lifecycle and versioned documents; syntax/type/ownership errors, related ranges and clearing; stale results never replace newer ones; no C toolchain or output files required. |
| VS Code integration | Bundle and launch the matching server; diagnostics work immediately after VSIX installation; bounded restart handling, output log, enable/disable setting, trust handling, and grammar fallback. |
| Navigation | Hover types/signatures, definition, document/workspace symbols; use resolved symbol identity and visibility across modules, aliases, generics and generated declarations. |
| Completion and rename | Context-aware completion, references, and versioned rename edits; respect lexical scope and visibility; reject ambiguous or incomplete rename results and protect read-only dependencies. |
| Fixes and semantic tokens | Offer validated compiler suggestions as code actions; require user choice for tentative fixes; semantic tokens supplement grammar scopes; generated code points to its source schema/builder when no editable source exists. |
| Release validation | Test native packages on supported hosts, remote extension hosts, lifecycle recovery, Unicode, cancellation, and responsiveness; publish a support matrix and reproducible packaging commands. |

The first usable milestone is the first three slices. The full editor milestone
includes all slices. Generated/specialized declarations need origin mapping;
never return a nonexistent generated file or a misleading source edit.

## Packaging and verification

Begin with Windows x64, the current desktop development host. Add Linux x64
(including WSL/remote extension hosts) and macOS binaries only after their native
builds and extension smoke tests pass. Select the binary for the extension host's
OS/architecture, which may differ from the UI machine. For each supported host,
ship a matching platform VSIX containing the server and bundled client code;
unsupported hosts retain highlighting with a clear status message.

Installing a supported VSIX must not require Rust, Cargo, Node, a C compiler,
or an activation-time download. VS Code supplies the client's JavaScript runtime.
Developers keep Rust/Node and added tools pinned through mise and lockfiles.
Version client and server together and diagnose incompatible custom binaries.

Required checks include compiler-library parity, protocol transcript tests,
multi-file unsaved edits, multi-root isolation, stale-result races, Unicode/CRLF
ranges, rename collisions, quick-fix version checks, and clean-host VSIX tests.
Use the repository examples plus intentionally incomplete editing fixtures.
Run `mise run precommit` to check the editor bundle and tokenize the example
corpus. From the repository root, `mise run editor:install` builds and installs
the host VSIX. Use **Zeo: Restart Language Server** to reload it.

A Zeo-written server can replace the Rust implementation after the self-hosting
compiler library is ready. The editor-facing protocol and source contracts should
remain stable through that transition.
