# Check, lint, and format

Check, lint, and format let a user typecheck modules without invoking a C compiler, inspect structured compiler diagnostics and style warnings, and check or normalize source formatting safely.

## Sub-features

- `check-clean-package` typechecks all targets in `test_layout/package.toml` with zero C compiler invocations.
- `check-json-error` rejects `incorrect_type.zeo` with structured `--diagnostic-format=json` output on stderr.
- `lint-warnings` detects trailing whitespace (`W0001`) and enforces failure under `--deny-warnings`.
- `fmt-check-dryrun` detects unformatted `.zeo` files under `--check` without modifying file contents on disk, then `zeo fmt` repairs whitespace while preserving tokens.

## How to get to it (user POV)

- Run `zeo check [SOURCE_OR_MANIFEST] [--target NAME] [--diagnostic-format=json]`.
- Run `zeo lint [SOURCE_OR_MANIFEST] [--deny-warnings] [--diagnostic-format=json]`.
- Run `zeo fmt [SOURCE_OR_MANIFEST] [--check]`.

## Driving it with control-zeo

Preconditions:

- `control-zeo.mjs launch --run <run-id>` and `control-zeo.mjs doctor --run <run-id>` succeeded.
- `workspace/incorrect_type.zeo` and `workspace/test_layout/package.toml` are unmodified.

- **Typecheck package without C toolchain.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature check-lint-format --entry check-clean-package --step check-pkg --expect-exit 0 -- check test_layout/package.toml`. Exit code is `0` with no native build output.
- **Inspect JSON error diagnostics.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature check-lint-format --entry check-json-error --step check-bad-json --expect-exit 1 -- check incorrect_type.zeo --diagnostic-format=json`. Exit code is `1` and stderr is a single valid JSON object with a non-empty `diagnostics` array referencing `incorrect_type.zeo`.
- **Lint trailing whitespace warning.** Create a scratch file `workspace/lint_sample.zeo` containing `fn main() -> i32 { return 0; }   \n` (trailing spaces on line 1), then run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature check-lint-format --entry lint-warnings --step lint-warn --expect-exit 0 -- lint lint_sample.zeo`. Exit code is `0` and stderr reports `W0001`. Then run `--deny-warnings`: `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature check-lint-format --entry lint-warnings --step lint-deny --expect-exit 1 -- lint lint_sample.zeo --deny-warnings`; exit code is `1`.
- **Format `--check` dry-run honesty.** Create `workspace/fmt_sample.zeo` containing `fn main()->i32{return 0;}` and record its byte content; run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature check-lint-format --entry fmt-check-dryrun --step fmt-check --expect-exit 1 -- fmt fmt_sample.zeo --check`. Exit code is `1`, stdout names `fmt_sample.zeo`, and the file bytes on disk remain unchanged.
- **Apply formatting and re-check.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature check-lint-format --entry fmt-check-dryrun --step fmt-apply --expect-exit 0 -- fmt fmt_sample.zeo`, then re-run `fmt fmt_sample.zeo --check` (`--step fmt-recheck --expect-exit 0`). Re-check exits `0`.

## Gotchas

- Running `zeo fmt` on a malformed `.zeo` file rejects formatting cleanly without overwriting the file; do not pass `incorrect_type.zeo` expecting it to fail syntax formatting unless testing syntax errors separately.
- `zeo lint` without `--deny-warnings` prints warnings to stderr and still exits `0`.
- `zeo check` checks paired unit tests as well as main targets, except on freestanding Wasm targets.
