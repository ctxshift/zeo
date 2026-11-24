# Incremental build cache

Incremental build cache persists parsed ASTs, sharded semantic/checked binary units, scoped C units, and validated native object/link artifacts across compiler invocations so unchanged builds skip work and private edits only recheck and recompile affected units.

## Sub-features

- `cache-cold-populate` populates per-file binary shards (`parsed/`, `semantic-state/`, `semantic-units/`, `checked/`, `checked-units/`, `codegen/`, `generated/`, `objects/`, `links/`) on first build.
- `cache-warm-reuse` reuses checked state, C units, objects, and final link with zero recompilations when inputs are unchanged.
- `cache-private-edit` invalidates only the edited unit after a private function body change while reusing unobserving module units.
- `cache-inspect-bounds` confirms cache pruning honors `ZEO_CACHE_MAX_ENTRIES` without deleting active session artifacts.

## How to get to it (user POV)

- Pass `--cache-dir DIR --explain` to `zeo build` across consecutive invocations.
- Inspect the summary line on stderr (or stdout with `--diagnostic-format=json`) and inspect the generated `.zeo-cache` directory layout.

## Driving it with control-zeo

Preconditions:

- `control-zeo.mjs launch --run <run-id>` and `control-zeo.mjs doctor --run <run-id>` succeeded.
- `workspace/test_layout/` contains unedited `package.toml`, `src/app/main.zeo`, `src/app/counter.zeo`, `src/app/counter_test.zeo`, `src/testing/testing.zeo`, and `src/tests/api/main.zeo`.
- Cache directory `../cache/inc` is empty before step 1.

- **Cold build.** Compile `test_layout/package.toml` with `--cache-dir ../cache/inc --explain`. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature incremental-cache --entry cache-cold-populate --step cold-build --expect-exit 0 -- build test_layout/package.toml -o ../out/inc_app.exe --cache-dir ../cache/inc --explain`. Exit code is `0` and stderr contains `check: checked;`, `objects 0 reused,`, and `link linked (cold cache)`.
- **Execute cold output.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs exec --run <run-id> --feature incremental-cache --entry cache-cold-populate --step cold-exec --expect-exit 0 -- ../out/inc_app.exe`. Exit code is `0`.
- **Inspect populated cache shards.** Inspect `../cache/inc` on disk. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs inspect-cache --run <run-id> --feature incremental-cache --entry cache-cold-populate --step inspect-cold --cache-dir ../cache/inc`. Exit code is `0`; JSON confirms non-empty `parsed` (`.bin`), `checked` (`.bin`), `checked-units` (`.bin`), `semantic-state` (`.bin`), `semantic-units` (`.bin`), `codegen` (`.bin`), `objects`, and `links` buckets.
- **Warm rebuild.** Rebuild without editing any file. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature incremental-cache --entry cache-warm-reuse --step warm-build --expect-exit 0 -- build test_layout/package.toml -o ../out/inc_app.exe --cache-dir ../cache/inc --explain`. Exit code is `0` and stderr contains `check: reused;`, `0 generated;`, `0 compiled;`, and `link reused`.
- **Private body edit.** Update `workspace/test_layout/src/app/counter.zeo` line 1 inside the run workspace from `private fn twice(value: i32) -> i32 { return value + value; }` to `private fn twice(value: i32) -> i32 { return value * 2; }`. Then rebuild: run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature incremental-cache --entry cache-private-edit --step private-edit-build --expect-exit 0 -- build test_layout/package.toml -o ../out/inc_app.exe --cache-dir ../cache/inc --explain`. Exit code is `0` and `--explain` summary shows partial reuse (`reused` > 0 alongside compiled unit).
- **Verify rebuilt binary.** Execute the updated binary. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs exec --run <run-id> --feature incremental-cache --entry cache-private-edit --step private-edit-exec --expect-exit 0 -- ../out/inc_app.exe`. Exit code is `0`.
- **Verify cache entry pruning limit.** Rebuild with tight `--env ZEO_CACHE_MAX_ENTRIES=8` into a fresh cache dir `../cache/prune`, then run `inspect-cache` on `../cache/prune`. Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature incremental-cache --entry cache-inspect-bounds --step prune-build --expect-exit 0 --env ZEO_CACHE_MAX_ENTRIES=8 -- build test_layout/package.toml -o ../out/prune_app.exe --cache-dir ../cache/prune --explain` followed by `node .agents/skills/verify-zeo/scripts/control-zeo.mjs inspect-cache --run <run-id> --feature incremental-cache --entry cache-inspect-bounds --step inspect-prune --cache-dir ../cache/prune`. Active pinned artifacts survive while unpinned old entries are bounded cleanly.

## Gotchas

- Never reuse the source repo's `tests/fixtures/test_layout/build/` cache; `launch` seeds only `package.toml` and `src/` into the run workspace.
- `--explain` writes to stderr by default; passing `--diagnostic-format=json` moves `--explain` lines to stdout so stderr stays machine-parseable JSON.
- Cache pruning skips `lock`, `observed/`, and `incremental-links/`, and pins artifacts touched or reused by the active build, so a tiny `ZEO_CACHE_MAX_ENTRIES` never deletes files needed to complete the current build.
