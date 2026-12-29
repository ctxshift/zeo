# Release notes

Write checked-in release notes and GitHub Release descriptions as changelogs.
List the features, fixes, breaking changes, and platform or compatibility
changes that shipped in that version. Keep installation commands, project
quickstarts, CLI walkthroughs, and build or verification procedures in the
README, user guides, or contributor docs.

# Implementation language

Write project-owned compiled code in Zeo, including the compiler, runtime,
libraries and tools. Apply [Core Value 6](docs/core-values.md#6-pragmatic-honest-interoperability)
and [ADR 0012](docs/adrs/0012-c-output-first.md). Keep handwritten C to the
smallest necessary compatibility boundary, missing capability or measured
performance requirement. Explain the need in review. Existing C in a subsystem
does not justify adding more.

# Native toolchain and verification

Treat the self-hosted compiler as the implementation under development. Keep
the Rust reference and Cargo-backed checks available through cutover. Identify
which compiler each check exercises before claiming coverage.

Pin required tools in the root `.mise.toml` tools section or install them
through reproducible mise dependency tasks. Keep optional tools opt-in.
Document and check platform SDK prerequisites. Expose recurring checks through
root mise tasks so a fresh checkout needs no personal paths or shell setup.

Start with focused tests and passing controls. Run the applicable completion
checks on the final changes. Account for Windows, Linux (including WSL2) and
macOS separately. Report missing coverage. For long checks, retain output,
show progress by suite, use measured budgets where available and set a
deadline. Diagnose stalls before retrying.

Every failing test, compiler error or failed required check blocks closure
unless the user explicitly waives it, even if it predates the change. Reproduce
and repair the failure or track a blocking dependency and leave the issue open.
Expected rejection tests must satisfy their assertions. Zero matches, timeouts,
skips and incomplete differential parity cannot establish a passing gate.

For ordinary compiler work, use `mise run test -- --compiler PATH` with an
already built self-hosted compiler, plus the checks that exercise the affected
subsystem. Use `mise run test -- --list` to discover focused cases. Run the
Cargo and end-to-end suite with `mise run test:rust` for Rust changes and
reference qualification. Append Cargo arguments after `--` to select tests.
For reference compiler vocabulary parity and the stdio example corpus, use
`mise run test:rust -- --test lsp`.

Choose the applicable `precommit` scopes. Run `mise run precommit -- self-hosted
--compiler PATH` for the default self-hosted suite, `mise run precommit -- rust`
for Rust formatting and Clippy, and `mise run precommit -- editor` for the VS Code
client build and tests. Refresh the bundled VS Code server with `mise run editor:install`.
Use the [test suite catalog and guide](docs/development/test-suites.md) for
coverage and platform-specific gates.

Use `mise run bench -- ...` for compilation measurements. The
[benchmark index](benchmarks/README.md) links to each suite's arguments and method.
For other commands that invoke the native C compiler, use
`mise run toolchain -- COMMAND ...`.

These tasks configure installed x64 MSVC tools on Windows before launching the
command. Start from an ordinary shell; a previously initialized developer shell
is not required. Unix uses the existing `CC` or `cc` environment. For repeated
direct Zeo invocations without task startup overhead, follow the current-shell
setup in [the CLI guide](docs/guides/cli-and-packages.md#quick-compile-and-run). Keep environment setup and building
the Rust compiler outside Zeo compilation measurements. C and C++ interop tests
require `libclang`; on Windows, set `LIBCLANG_PATH` to a standard LLVM `bin`
directory such as `C:\Program Files\LLVM\bin` if another `clang` is on `PATH`.

# Development workflow

## Documentation impact

Use [zeo-docs](.agents/skills/zeo-docs/SKILL.md) for documentation work
and before closing a change to behavior, tooling or architecture. Identify
the affected topics in [the docs index](docs/README.md). Update their
canonical pages and verify examples in the same change, or record why no
documentation changes are needed in the review.

ADRs must never link to source code. In other living documentation, avoid
source line numbers and line links. Describe the contract and link to its
canonical topic. Keep any essential explanation of a particular operation
beside it in code. Omit comments an agent can infer from the code alone.
Prefer clear names and structure. Preserve non-obvious safety obligations,
external constraints and reasons a simpler implementation would be wrong.

## Incremental compilation

Apply [Core Value 3](docs/core-values.md#3-fast-sound-incremental-compilation)
and [ADR 0044](docs/adrs/0044-incremental-compilation.md) when designing,
implementing or reviewing changes to language dependencies, compiler stages,
standard library reuse, build inputs or caching. State what an ordinary
private edit invalidates and why. Update the owning ADR in the same change
when an architectural boundary or trade-off changes.

Before closing affected work, show a warm reuse control and a change that
must invalidate, with clean results as the oracle. Report affected work and
latency separately for checking and building where applicable. Block closure
on stale results, unexplained extra work or regressions beyond measured noise.
Use focused fixtures during development and reserve full self-build comparisons
for qualification. For changes with no effect on reuse, explain why in review.

## Workspace and delivery

Treat the root `build/` directory as disposable. Keep persistent local Git
checkouts in the ignored `worktrees/` directory when choosing their location.
Keep retained local evidence in `artifacts/`. Record conclusions needed by
other contributors in Bees or versioned documentation.

- For substantive compiler, language, runtime, stdlib, or tooling issues, follow
  [the implement-zeo skill](.agents/skills/implement-zeo/SKILL.md) by default
  (one Sol High writer, parallel independent Astra High reviews for broad
  issues, consolidated repairs and focused rechecks). Reserve direct single-agent
  edits for trivial docs, config, or small follow-ups.
- Track and deliver work with [bees-commits](.agents/skills/bees-commits/SKILL.md),
  [task-commits](.agents/skills/task-commits/SKILL.md), and
  [commit-messages](.agents/skills/commit-messages/SKILL.md); never hand-edit
  `.bees/issues.jsonl` or push unless requested.
- Start a fresh coordinator thread per leaf issue (or compact context between
  issues) rather than stacking an entire epic into one long thread.
- Use [verify-zeo](.agents/skills/verify-zeo/SKILL.md) for end-to-end
  CLI/binary/`zeo-lsp` proof on user-facing changes, and
  [verify-native-cache-protocol](.agents/skills/verify-native-cache-protocol/SKILL.md)
  whenever changing native object caching, dependency-closure revalidation,
  incremental link slots, or atomic output publication.

# Finish and commit related work

Finish each related change, run its relevant checks, and commit the verified
code, tests, fixtures, and documentation together. This includes changes made
by subagents and companion changes needed to reproduce a benchmark. Verify
the documented dependency revisions from a fresh checkout. Before handoff,
inspect Git status in every repository touched and account for any remaining
edits. Preserve other contributors' work. If a dependency prevents completion,
record the blocker and tell the user what remains.
