# Language server

The Zeo language server (`zeo-lsp`) runs over stdio JSON-RPC 2.0 using the shared compiler analysis session, providing live unsaved-buffer diagnostics, document symbols, hover, definitions, and cancellation without mutating disk files or writing build caches.

## Sub-features

- `lsp-init-and-symbols` initializes over stdio, opens a `.zeo` document, receives zero diagnostics for valid code, and returns editable `textDocument/documentSymbol` items.
- `lsp-hover-and-definition` resolves type/signature hover and jump-to-definition across module declarations.
- `lsp-live-overlay-recovery` reports diagnostics immediately on an invalid in-memory `didChange` buffer and clears them when restored, leaving disk files and `.zeo-cache` untouched.

## How to get to it (user POV)

- Spawn `zeo-lsp` over stdio from an editor or client (such as VS Code or `control-zeo.mjs lsp`) pointing at a workspace containing `package.toml` or `.zeo` files.

## Driving it with control-zeo

Preconditions:

- `control-zeo.mjs launch --run <run-id>` and `control-zeo.mjs doctor --run <run-id>` succeeded.
- `workspace/test_layout/src/app/counter.zeo` is intact (`private fn twice(value: i32) -> i32 { return value + value; }` on line 0, `pub fn answer() -> i32 { return twice(21); }` on line 2).

- **Drive full LSP lifecycle on `counter.zeo`.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs lsp --run <run-id> --feature language-server --entry lsp-init-and-symbols --step lifecycle --workspace test_layout --file src/app/counter.zeo --symbols --hover 2:33 --definition 2:33 --break-text "pub fn answer() -> i32 { return true; }"`. Wait for exit code `0`.
- **Confirm clean initial open and symbol extraction.** Inspect the JSON output and `<evidence>/language-server/lifecycle.json`: `serverInfo.name` is `"zeo-lsp"`, `openDiagnosticsCount` is `0`, `documentSymbolsCount` is `>= 2` (`twice`, `answer`).
- **Confirm hover and definition resolution.** Verify `hoverFound` is `true` and `definitionFound` is `true` (jumping from the `twice(21)` call on 0-based `2:33` back to `private fn twice`).
- **Confirm live overlay diagnostics and side-effect isolation.** Verify `brokenDiagnosticsCount >= 1` for version 2, `restoredDiagnosticsCount === 0` for version 3, `diskPreserved === true` (disk bytes of `counter.zeo` never changed), `createdLspCache === false`, and `exitCode === 0` after `shutdown` + `exit`.

## Gotchas

- `zeo-lsp` debounces document updates by 30 ms and returns `-32801` (`analysis is pending for the current document version`) if a feature request arrives before analysis finishes; wait for matching-version `publishDiagnostics` or retry `-32801` as `control-zeo.mjs lsp` does.
- LSP `--hover` and `--definition` take 0-based `LINE:COLUMN` coordinates (UTF-16 offsets).
- `workspace/.zeo-cache` must not exist before running an LSP isolation check, otherwise `createdLspCache` checks must account for prior CLI builds in the same directory.
