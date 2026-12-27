# Zeo for VS Code

Live compiler diagnostics, completion, hover, call signature help, navigation, guarded rename, quick
fixes, semantic and syntax highlighting, comment toggling, bracket
matching, automatic bracket closing, and brace folding for `.zeo` source files.

The grammar covers declarations, constrained generics, lifetimes, schemas,
compile-time generation, C boundaries, runtime views, explicit closures, builtin types, numeric literals, and comments. Colors
come from your VS Code theme. Windows x64 and Linux x64 packages include the native language
server; no Rust, Node, C compiler or activation-time download is required.

The [language server plan](../../docs/architecture/language-server.md) describes a bundled Rust
server sharing the compiler's analysis. Unsaved buffers receive syntax, type and
ownership diagnostics. Semantic colors follow your theme and supplement the
TextMate grammar, which remains available when analysis is disabled or unavailable.
Compiler quick fixes require selection: tentative spelling suggestions are labeled
**Review**, while machine-applicable syntax fixes are preferred. Edits carry the
analyzed document version; stale results are rejected. Rename declines incomplete,
ambiguous, generated or read-only changes and unindexed consumers. Associated
contracts and implicit import aliases currently require a manual change.

## Install

Build the VSIX using the commands below, then run:

```sh
code --install-extension dist/zeo-win32-x64.vsix
```

Alternatively, use **Extensions: Install from VSIX…** in VS Code. Open a `.zeo`
file and check that the language mode in the status bar says **Zeo**. If another
extension owns `.zeo`, select **Change Language Mode → Configure File Association
for '.zeo' → Zeo**. No Node or compiler installation is needed to use the VSIX.

## Develop

From `editors/vscode`, install the Node version pinned in `.mise.toml` with
`mise install`, then run:

```sh
npm ci
npm test
npm run package
npm run test:smoke
npm run test:smoke -- --untrusted
npm run test:smoke -- --nested
npm run test:smoke -- --multi-root
```

Native packages are written to `dist/zeo-win32-x64.vsix` on Windows and
`dist/zeo-linux-x64.vsix` on Linux. Build on the destination OS and architecture.
On headless Linux, prefix each smoke command with `xvfb-run -a` (install Xvfb and
the usual VS Code desktop libraries on the test machine first). Packaging
builds `zeo-lsp` with Rust, statically links the Windows C runtime, checks its
version and includes the bundled client. Development dependencies are excluded.
Smoke tests download VS Code 1.90.0 (the minimum supported version), install the
VSIX into isolated profiles and remove development tools from the test host's
PATH. The harness compiles an incompatible-server fixture before isolating that
environment. Logs remain under `dist/smoke-*`. Grammar tests use VS Code's
TextMate and Oniguruma engines against the repository examples.

## Supported hosts and versions

The 0.2.0 release was validated with VS Code 1.90.0, the minimum supported
version, using installed VSIX packages in isolated profiles:

| Extension host | Package | Native validation |
| --- | --- | --- |
| Windows x64 | `zeo-win32-x64.vsix` | Windows 11, static C runtime |
| Linux x64, glibc | `zeo-linux-x64.vsix` | Ubuntu 22.04.5, glibc 2.35, WSL2; real Linux VS Code under Xvfb |
| macOS, ARM64, musl Linux, web | None | Not validated; native analysis not advertised |

The Linux binary uses system `libc`, `libm` and `libgcc_s`; its highest required
glibc symbol version is 2.34. Older glibc and Alpine/musl are unsupported. Other
glibc distributions have not received native smoke validation.

The extension declares `extensionKind: workspace`: in WSL, SSH and container
sessions the server belongs on the remote extension host. Install the package
for that host through **Install from VSIX…** in the remote Extensions view, not
the package for the desktop UI's OS. The Linux payload and editor host were
tested natively inside WSL; SSH/container transports and a Windows-to-WSL remote
UI connection were not part of this validation. They do not change binary
selection, but are not claimed as independently tested configurations.

All four smoke scenarios pass on both validated hosts: Unicode/CRLF unsaved
diagnostics and editor features; crash limits, manual restart, missing/mismatched
binaries and shutdown; restricted workspaces; nested input watches; and multi-root
target settings with one owning feature provider. The native analysis and stdio
protocol suites additionally cover cancellation, stale results, read-only sources
and compiler parity. Test hosts have Rust, Node and C tools removed from PATH
before editor activation; the extension makes no activation-time downloads.

Version the Cargo package, VSIX package and `zeoServerVersion` together, including
patch releases, and refresh both lockfiles. A custom server must report exactly
the same version; there is no cross-version protocol compatibility promise yet.
Build each platform natively with pinned Rust/Node and `npm ci`, run every smoke
scenario, and ship only the tested platform artifacts. Adding a platform to the
manifest requires its native validation before release; cross-compiling alone
is insufficient. Unsupported hosts keep the grammar and a clear analysis status
when using the development extension; platform VSIX installation itself is
restricted by VS Code. See [performance measurements](../../benchmarks/evidence/observations/lsp.md)
for the release baseline and repeatable measurement command.

## Language analysis

Native analysis starts only in trusted workspaces. Restricted mode keeps syntax
highlighting. `zeo.server.enabled` disables analysis; **Zeo: Restart Language
Server** restarts it manually and **Zeo: Show Language Server Output** opens logs.
Each workspace folder has its own server, with a separate server for loose and
untitled files. Crashes trigger at most two automatic restarts per server session.

When a manifest has multiple targets, the server selects the target whose root
module contains the open source file. Use **Zeo: Select Target** or `zeo.target`
when a file is shared or the target is ambiguous.
`zeo.manifest` explicitly selects a manifest; otherwise the nearest `package.toml`
is used. `zeo.comptimeInputs` maps names to files beside the manifest, and the
`zeo.comptime*` limits bound evaluation. The server reads available locked
dependencies; it never fetches packages or executes host build steps.

`zeo.server.path` is a user-only override for a matching native binary. Workspace
overrides are ignored. Its `--version` must match `zeoServerVersion` in this
extension's manifest; missing or incompatible binaries produce an output-log
message and leave highlighting available. Other platforms remain unsupported
until their native package and editor tests pass.
If the editor inherits an unrelated `LIBCLANG_PATH`, set the user-level
`zeo.libclangPath` to the libclang library or its directory. This overrides the
path for Zeo's language server only; the CLI and other tools keep their own
environment. Run **Zeo: Restart Language Server** after changing it.
The server logs its `--build-info` in **Zeo: Show Language Server Output**.
Compare the `manifest parser` and `language surface` fingerprints with the
output of `zeo --build-info` when diagnosing same-version builds. In a compiler
checkout, the extension warns when the server entry point, main LSP module,
workspace or namespace code, shared analysis, frontend lexer, parser,
expression or intrinsic code, memory or text API assets, or a local debug or
release server build is newer than the bundle. Run `mise run editor:install`
from the repository root and use **Zeo: Restart Language Server** to reload it.

`mise run precommit -- editor` builds the client and tests the package and TextMate grammar,
including all repository examples outside vendor and build directories. The Rust
LSP suite checks compiler vocabulary parity and opens the examples over stdio.

To preview changes without installing, run from the repository root:

```sh
code --extensionDevelopmentPath=editors/vscode examples/generics_comptime.zeo
```

The grammar intentionally treats apostrophes as lifetime prefixes and follows
the compiler's non-nested block comments. Text (`"..."`), byte-string (`b"..."`), and byte-character (`b'...'`) literals are supported in `src/frontend/syntax/`. Keep the grammar in sync with `src/frontend/syntax/` when adding language syntax.
