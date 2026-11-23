# Native toolchain and verification

Use `mise run test` for the Rust and end-to-end suite. Append Cargo arguments
after `--` to select a test. `mise run precommit` checks formatting and Clippy;
it does not run tests.

Use `mise run bench -- ...` for compilation measurements; read
[benchmarks/README.md](benchmarks/README.md) for required arguments and methodology.
For other commands that invoke the native C compiler, use
`mise run toolchain -- COMMAND ...`.

These tasks configure installed x64 MSVC tools on Windows before launching the
command. Start from an ordinary shell; a previously initialized developer shell
is not required. Unix uses the existing `CC` or `cc` environment. For repeated
direct Zeo invocations without task startup overhead, follow the current-shell
setup in [the CLI guide](docs/cli-and-packages.md#quick-compile-and-run). Keep environment setup and building
the Rust compiler outside Zeo compilation measurements.

# Finish and commit related work

Finish each related change, run its relevant checks, and commit the verified
code, tests, fixtures, and documentation together. This includes changes made
by subagents and companion changes needed to reproduce a benchmark. Verify
the documented dependency revisions from a fresh checkout. Before handoff,
inspect Git status in every repository touched and account for any remaining
edits. Preserve other contributors' work. If a dependency prevents completion,
record the blocker and tell the user what remains.
