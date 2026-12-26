# Zeo verification map

This directory is the maintained source for verifying the user-facing behavior of Zeo. Read this index before driving Zeo, then follow the matching feature file as the literal recipe.

## Baseline preconditions

- Launch an isolated run workspace with `node .agents/skills/verify-zeo/scripts/control-zeo.mjs launch --run <run-id>`.
- Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs doctor --run <run-id>` and require `"ok": true` (matching `zeo` and `zeo-lsp` SHA-256 digests, identical `manifest parser` IDs, working C toolchain, clean `CL`/`_CL_`).
- Operate only inside `build/verify-zeo/runs/<run-id>/workspace/`; never mutate tracked source files or committed fixture directories in the repository.
- Retain all proof artifacts in `artifacts/verify-zeo/evidence/<run-id>/`. Run `cleanup` at the end of verification.

## Driving conventions

- Treat every CLI flag, quoted path, and fixture path as literal.
- Route every compiler command through `control-zeo.mjs cli` so stdout, stderr, exit code, and timing are recorded in `evidence/<run-id>/`.
- Route every compiled program launch through `control-zeo.mjs exec` (or `zeo run` via `cli`).
- Route persistent cache checks through `control-zeo.mjs inspect-cache` and editor protocol checks through `control-zeo.mjs lsp`.
- Wait on concrete protocol events (`textDocument/publishDiagnostics` matching URI and buffer version) rather than fixed sleeps.

## Proof and skip reporting

- Proof requires both the user action and the observable end state (exit status, stdout/stderr, binary execution, emitted files, or LSP diagnostic notifications).
- Record `feature`, `entry`, and `step` on every invocation so artifacts trace back to a specific map entry point.
- Precondition-gated journeys (`zeo fetch` needing network/GitHub auth; WASI `zeo run` / `zeo serve` / `zeo component inspect` needing `zeo doctor wasm` to succeed) must fail or report skipped with the exact unmet precondition rather than substituting a weakened check.
- Never claim an untested CLI flag, target kind, or protocol method passed by extrapolating from another entry point.

## Feature entry contract

Each feature file starts with an H1 title and a one-paragraph user-visible description, followed by exactly four H2 sections in this order:

1. `Sub-features` lists short IDs with one line per observable behavior.
2. `How to get to it (user POV)` lists every supported user entry point.
3. `Driving it with control-zeo` starts with `Preconditions:` and pairs each user action with an exact command and observable result.
4. `Gotchas` lists pitfalls that invalidate a run or cause misleading results.

## Features

- [Build and run](./build-and-run.md) covers single-file and manifest builds, `zeo run`, `zeo emit-c`, profile/check flags, and execution output.
- [Incremental build cache](./incremental-cache.md) covers `--explain` cold/warm reuse, private body edit partial reuse, binary cache shard inspection, and eviction bounds.
- [Check, lint, and format](./check-lint-format.md) covers typechecking without C compilation, human/JSON diagnostics, lint warnings, and format verification.
- [Package testing](./package-testing.md) covers test discovery (`--list`), filtering, running unit/integration tests, and failure reporting.
- [Language server](./language-server.md) covers `zeo-lsp` initialization, live diagnostic overlays, symbol/hover/definition queries, disk preservation, and clean shutdown.
