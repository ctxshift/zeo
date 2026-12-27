---
name: verify-zeo
description: "Verify Zeo end-to-end as a user does through the `zeo` CLI, compiled native executables, and `zeo-lsp` stdio server using isolated scratch workspaces and durable proof artifacts."
disable-model-invocation: true
---

# Verify Zeo

Drive the real `zeo` compiler CLI, compiled native binaries, and `zeo-lsp` language server inside disposable run workspaces while preserving durable proof artifacts under `artifacts/verify-zeo/evidence/<run-id>/`.

## Surfaces & Isolation

- **Primary surface:** `zeo` CLI (`target/release/zeo` / `zeo.exe`) plus the native binaries it compiles and runs.
- **Secondary surfaces:** `zeo-lsp` stdio JSON-RPC 2.0 server (`target/release/zeo-lsp` / `zeo-lsp.exe`), and optional WASI components (`zeo run` / `zeo serve`) when the pinned WASI toolchain is installed.
- **Isolation:** Each run owns `build/verify-zeo/runs/<run-id>/` (`workspace/`, `cache/`, `out/`, `state.json`) and a separate `artifacts/verify-zeo/evidence/<run-id>/` tree (both ignored by Git). Avoid parallel `launch` builds sharing Cargo's `target/` lock; once launched, different `--run <id>` workspaces and cache directories run independently. Pass `--skip-build` to reuse freshly built release binaries without waiting on Cargo. For `zeo serve`, bind explicit distinct `--addr` / `--shutdown-addr` ports per run.

For ordinary compiler work, start with `mise run test -- --compiler PATH` and
build any additional verification around the affected features. The root task
takes an existing self-hosted compiler. The controller's default `launch` below
builds and exercises the Rust reference. See the [test suite guide](../../../docs/development/test-suites.md).

## Launch

Run one command from the repository root to build release binaries (`zeo` and `zeo-lsp`), capture the native C toolchain environment (`node scripts/dev.ts env` on Windows MSVC, `CC` on Unix), create isolated directories, and seed offline fixtures (`rectangle.zeo`, `incorrect_type.zeo`, and `test_layout/`):

```sh
node .agents/skills/verify-zeo/scripts/control-zeo.mjs launch --run <run-id>
```

Ready state is confirmed when exit status is `0` and stdout prints `"ok": true` along with `runId`, `zeoSha256`, `lspSha256`, and `workspaceDir`. Omit `--run <run-id>` to auto-generate a timestamped ID. Run `cleanup` (below) after finishing or after any failed run.

## Doctor

Run this read-only health check before driving features or whenever results look suspicious:

```sh
node .agents/skills/verify-zeo/scripts/control-zeo.mjs doctor --run <run-id>
```

Exits `0` only if all required checks pass:

1. `isolated_dirs`: `workspace/`, `cache/`, and `evidence/` exist and evidence lives outside `runs/<run-id>/`.
2. `binaries`: `zeo` and `zeo-lsp` SHA-256 digests match `state.json` and both report identical `manifest parser` IDs via `--build-info`.
3. `seeded_fixtures`: `rectangle.zeo`, `incorrect_type.zeo`, and `test_layout/package.toml` exist cleanly in the run workspace.
4. `c_toolchain`: the host C compiler (`cl.exe` on Windows or `cc` / `$CC` on Unix) resolves under the captured environment and neither `CL` nor `_CL_` is set in the calling Windows environment.
5. `info.wasiReady`: informational probe of `zeo doctor wasm` (does not fail native runs).

## Drive

Read [the verification feature map](features/README.md) first, then follow the recipe for the target feature using `control-zeo.mjs`:

- **Drive CLI commands** (records command, exit code, duration, stdout, stderr):

  ```sh
  node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature <feature> --entry <entry-point> --step <step> [--cwd <dir>] [--expect-exit <N>] -- <zeo-args...>
  ```

- **Run compiled outputs** (proves the built binary runs with expected output and exit code):

  ```sh
  node .agents/skills/verify-zeo/scripts/control-zeo.mjs exec --run <run-id> --feature <feature> --entry <entry-point> --step <step> [--cwd <dir>] [--expect-exit <N>] -- <program> [args...]
  ```

- **Inspect persistent cache side effects** (counts binary shards, objects, and links without modifying state):

  ```sh
  node .agents/skills/verify-zeo/scripts/control-zeo.mjs inspect-cache --run <run-id> --feature <feature> --entry <entry-point> --step <step> --cache-dir <dir>
  ```

- **Drive `zeo-lsp` over stdio** (initializes workspace, opens buffer, queries symbols/hover/definition, applies an invalid overlay, restores clean overlay, asserts disk bytes and `.zeo-cache` remain untouched, and shuts down cleanly):

  ```sh
  node .agents/skills/verify-zeo/scripts/control-zeo.mjs lsp --run <run-id> --feature <feature> --entry <entry-point> --step <step> --workspace <dir> --file <rel-path> [--symbols] [--hover <L:C>] [--definition <L:C>] [--break-text <zeo-src>]
  ```

## Evidence

All proof artifacts are written to `artifacts/verify-zeo/evidence/<run-id>/<feature>/`:

- CLI and executable steps write `<step>.json`, `<step>.stdout.txt`, and `<step>.stderr.txt`.
- `inspect-cache` and `lsp` steps write `<step>.json` containing cache bucket counts or the full JSON-RPC request/notification transcript.

Proof standards:

- Exercise real user entry points (`zeo build`, `zeo run`, `zeo check`, `zeo lint`, `zeo fmt`, `zeo test`, `zeo-lsp`); never substitute internal test hooks or unit tests for CLI/LSP verification.
- Capture both the action and resulting observable state (compiler exit code + stdout/stderr + compiled binary execution + filesystem side effects such as `.zeo-cache` shards or emitted C).
- For `zeo fmt --check`, verify before/after file hashes or `dry` formatting behavior directly; never trust flag names alone.
- Network-dependent (`zeo init` + `zeo fetch`) and WASI-dependent (`zeo setup wasm` / `zeo serve`) journeys require live network/GitHub access or installed WASI tooling; if a precondition is unmet, fail explicitly and record the missing precondition rather than weakening assertions.

## Cleanup

Tear down only what this run created without touching durable evidence:

```sh
node .agents/skills/verify-zeo/scripts/control-zeo.mjs cleanup --run <run-id>
```

`cleanup` terminates only child PIDs recorded in `build/verify-zeo/runs/<run-id>/state.json`, deletes `build/verify-zeo/runs/<run-id>/`, verifies the scratch directory is removed, and preserves everything under `artifacts/verify-zeo/evidence/<run-id>/`. Never kill processes by name (`taskkill /IM`, `pkill`, etc.).

## Helpers

- [.agents/skills/verify-zeo/scripts/control-zeo.mjs](scripts/control-zeo.mjs) is a self-contained Node ESM script (zero npm dependencies). Every relative `--cwd`, `--cache-dir`, and `--workspace` resolves from `build/verify-zeo/runs/<run-id>/workspace/` unless absolute. Pass `--env K=V` (repeatable) to `cli` or `exec` when testing cache-limit overrides (`ZEO_CACHE_MAX_BYTES`, `ZEO_CACHE_MAX_ENTRIES`) or `CC`.
