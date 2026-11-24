# Build and run

Build and run lets a user compile a standalone `.zeo` file or `package.toml` target into a native executable or standalone C source tree and verify the executed program exit status and output.

## Sub-features

- `build-single-file` compiles `rectangle.zeo` with `zeo build -o <exe>` and runs the output binary to exit code `0`.
- `run-single-file` builds and executes `rectangle.zeo` in one `zeo run` command.
- `build-manifest` builds `test_layout/package.toml` selecting the default ordinary executable target `app`.
- `emit-c-single` emits standalone C11 source with `zeo emit-c` without writing a binary or invoking the C linker.
- `atomic-output-preservation` preserves an existing output executable when a subsequent build fails compilation.

## How to get to it (user POV)

- Run `zeo build SOURCE -o OUTPUT` on a standalone `.zeo` file or `package.toml` manifest.
- Run `zeo run SOURCE` on a standalone file or `package.toml` manifest (with optional `-- PROGRAM_ARGS...`).
- Run `zeo emit-c SOURCE -o OUTPUT` to write standalone C without running the native C toolchain.

## Driving it with control-zeo

Preconditions:

- `control-zeo.mjs launch --run <run-id>` and `control-zeo.mjs doctor --run <run-id>` succeeded.
- `rectangle.zeo` and `test_layout/package.toml` exist cleanly under `workspace/`.
- No stale `out/rectangle.exe` exists before starting.

- **Build single file.** Compile `rectangle.zeo` with explicit output path and `--explain`. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature build-and-run --entry build-single-file --step compile-rect --expect-exit 0 -- build rectangle.zeo -o ../out/rectangle.exe --explain`. Exit code is `0` and stdout includes `summary: check checked;` and `artifacts: output`.
- **Run built executable.** Launch the produced binary directly. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs exec --run <run-id> --feature build-and-run --entry build-single-file --step exec-rect --expect-exit 0 -- ../out/rectangle.exe`. Exit code is `0`.
- **Run in one step.** Exercise `zeo run` on `rectangle.zeo` using an isolated output path. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature build-and-run --entry run-single-file --step zeo-run-rect --expect-exit 0 -- run rectangle.zeo --cache-dir ../cache/run-rect`. Wait for exit code `0`.
- **Build manifest default target.** Compile `test_layout/package.toml` with default executable selection. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature build-and-run --entry build-manifest --step build-pkg --expect-exit 0 -- build test_layout/package.toml -o test_layout/build/app.exe --explain`. Exit code is `0`; run `exec` on `test_layout/build/app.exe` and observe exit code `0`.
- **Emit standalone C.** Run `zeo emit-c` into a new output path. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature build-and-run --entry emit-c-single --step emit-rect-c --expect-exit 0 -- emit-c rectangle.zeo -o ../out/rectangle.c`. Exit code is `0` and `../out/rectangle.c` exists on disk.
- **Verify failed build preserves prior output.** Compile `incorrect_type.zeo` against the existing valid output `../out/rectangle.exe`. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature build-and-run --entry atomic-output-preservation --step fail-preserve --expect-exit 1 -- build incorrect_type.zeo -o ../out/rectangle.exe --diagnostic-format=json`. Exit code is `1` with JSON error on stderr; re-run `exec` on `../out/rectangle.exe` and observe it still returns exit code `0`.
- **Hosted/WASI precondition check.** If testing `zeo init` + `zeo fetch` or WASI targets (`--template wasi-command` / `wasi-http-command` / `zeo serve`), verify `doctor` reported `wasiReady: true` and network access is enabled; otherwise report the unmet precondition instead of skipping assertions.

## Gotchas

- Output parent directories must already exist before `zeo build -o <path>`; missing parent directories fail compilation.
- On Windows, omit `.exe` on `--target` outputs only for `zeo run` defaults; explicit `-o` paths should end with `.exe` for executables and `.dll` for shared libraries.
- With `--diagnostic-format=json`, `--explain` summary lines are redirected to stdout so stderr stays valid JSON.
- `zeo run rectangle.zeo` (when passed a standalone file rather than a manifest) places its default output beside the source unless `-o` isn't available; note `zeo run` accepts `--cache-dir`, whereas output goes beside `rectangle.zeo` or `build/` for manifests.
