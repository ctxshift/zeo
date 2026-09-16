# Zeo for VS Code

Syntax highlighting, comment toggling, bracket matching, automatic bracket
closing, and brace folding for Zeo's current `.zeo` source files.

The grammar covers declarations, constrained generics, lifetimes, schemas,
compile-time generation, C boundaries, runtime views, explicit closures, builtin types, numeric literals, and comments. Colors
come from your VS Code theme. This extension provides lexical highlighting;
compiler diagnostics, completion, and navigation need a future language server.

The [language server plan](../../docs/language-server.md) describes a bundled Rust
server sharing the compiler's analysis, starting with diagnostics for unsaved
files. This is planned support; the current extension provides highlighting only.

## Install

Build the VSIX using the commands below, then run:

```sh
code --install-extension dist/zeo.vsix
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
```

The package is written to `dist/zeo.vsix`. Tests use VS Code's TextMate and
Oniguruma engines and tokenize the repository examples. The extension ships
only declarative language files; development dependencies are excluded.

To preview changes without installing, run from the repository root:

```sh
code --extensionDevelopmentPath=editors/vscode examples/generics_comptime.zeo
```

The grammar intentionally treats apostrophes as lifetime prefixes and follows
the compiler's non-nested block comments. Strings and character literals are
not part of the current lexer. Keep the grammar in sync with `src/syntax.rs`
when adding language syntax.
