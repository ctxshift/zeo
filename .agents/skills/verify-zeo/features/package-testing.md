# Package testing

Package testing discovers named `test "..."` blocks (both inline in module files and in paired `*_test.zeo` sidecars) alongside `integration-test = true` manifest targets, filters cases, builds isolated test harnesses, and reports `PASS` / summary counts.

## Sub-features

- `test-list` lists discovered named unit and integration test cases without building binaries.
- `test-run-all` compiles and executes every test case in `test_layout/package.toml` and prints the `PASS` summary.
- `test-filter` runs only cases matching `--filter TEXT`.
- `test-failure-reporting` prints `FAIL`, source line pointer, and exit code `1` when a `try testing.expect(...)` assertion fails.

## How to get to it (user POV)

- Run `zeo test [MANIFEST] [--list] [--target NAME] [--filter TEXT] [--profile debug|iteration|shipping]`.

## Driving it with control-zeo

Preconditions:

- `control-zeo.mjs launch --run <run-id>` and `control-zeo.mjs doctor --run <run-id>` succeeded.
- `workspace/test_layout/` contains unedited fixture files (`counter.zeo`, `counter_test.zeo`, `src/tests/api/main.zeo`).

- **List discovered tests.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature package-testing --entry test-list --step list-tests --expect-exit 0 -- test test_layout/package.toml --list`. Exit code is `0` and stdout lists all three test cases (`short private case`, `paired private case`, `public package API`) with `file:line:column`.
- **Run full package test suite.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature package-testing --entry test-run-all --step run-all --expect-exit 0 -- test test_layout/package.toml`. Exit code is `0` and stdout shows `PASS` lines ending with `3 passed; 0 failed`.
- **Filter tests by substring.** Run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature package-testing --entry test-filter --step filter-paired --expect-exit 0 -- test test_layout/package.toml --filter "paired private"`. Exit code is `0` and stdout ends with `1 passed; 0 failed`.
- **Observe failing test report.** Edit `workspace/test_layout/src/app/counter_test.zeo` temporarily inside the run workspace so `expect(twice(21) == 43)`, then run `node .agents/skills/verify-zeo/scripts/control-zeo.mjs cli --run <run-id> --feature package-testing --entry test-failure-reporting --step fail-test --expect-exit 1 -- test test_layout/package.toml --filter "paired private"`. Exit code is `1` and stdout reports `FAIL`, `counter_test.zeo`, and `0 passed; 1 failed`. Restore `counter_test.zeo` afterward if reusing the workspace.

## Gotchas

- `zeo test` builds test executables and cache into `<manifest-dir>/build/tests/`. Do not inspect or rely on tracked repo fixtures' `build/` directories.
- A `*_test.zeo` file without a matching `<name>.zeo` in the same module directory fails discovery with a sidecar error before running any tests.
- Matching `--filter` with zero matches exits nonzero (`no tests matched filter '...'`).
