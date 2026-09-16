# Zeo for VS Code

Live compiler diagnostics, completion, hover, navigation, guarded rename, quick
fixes, semantic and syntax highlighting, comment toggling, bracket
matching, automatic bracket closing, and brace folding for `.zeo` source files.

The grammar covers declarations, constrained generics, lifetimes, schemas,
compile-time generation, C boundaries, runtime views, explicit closures, builtin types, numeric literals, and comments. Colors
come from your VS Code theme. Windows x64 packages include the native language
server; no Rust, Node, C compiler or activation-time download is required.

The [language server plan](../../docs/language-server.md) describes a bundled Rust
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
```

The native Windows package is written to `dist/zeo-win32-x64.vsix`. Packaging
builds `zeo-lsp` with Rust, statically links the Windows C runtime, checks its
version and includes the bundled client. Development dependencies are excluded.
Smoke tests download VS Code 1.90.0 (the minimum supported version), install the
VSIX into isolated profiles and remove development tools from the test host's
PATH. The harness compiles an incompatible-server fixture before isolating that
environment. Logs remain under `dist/smoke-*`. Grammar tests use VS Code's
TextMate and Oniguruma engines against the repository examples.

## Language analysis

Native analysis starts only in trusted workspaces. Restricted mode keeps syntax
highlighting. `zeo.server.enabled` disables analysis; **Zeo: Restart Language
Server** restarts it manually and **Zeo: Show Language Server Output** opens logs.
Each workspace folder has its own server, with a separate server for loose and
untitled files. Crashes trigger at most two automatic restarts per server session.

Use **Zeo: Select Target** or `zeo.target` when a manifest has multiple targets.
`zeo.manifest` explicitly selects a manifest; otherwise the nearest `package.toml`
is used. `zeo.comptimeInputs` maps names to files beside the manifest, and the
`zeo.comptime*` limits bound evaluation. The server reads available locked
dependencies; it never fetches packages or executes host build steps.

`zeo.server.path` is a user-only override for a matching native binary. Workspace
overrides are ignored. Its `--version` must match `zeoServerVersion` in this
extension's manifest; missing or incompatible binaries produce an output-log
message and leave highlighting available. Other platforms remain unsupported
until their native package and editor tests pass.

To preview changes without installing, run from the repository root:

```sh
code --extensionDevelopmentPath=editors/vscode examples/generics_comptime.zeo
```

The grammar intentionally treats apostrophes as lifetime prefixes and follows
the compiler's non-nested block comments. Strings and character literals are
not part of the current lexer. Keep the grammar in sync with `src/syntax.rs`
when adding language syntax.
