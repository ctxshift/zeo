# Repository commands

Use the Node version pinned by mise. Run `mise run dev -- --help` for the
command list. The same entry point works as `node scripts/dev.ts` in CI.

| Command | What it does |
| --- | --- |
| `mise run example -- examples/rectangle.zeo` | Builds a loose program in a temporary directory and returns its exit code. |
| `mise run examples:verify` | Discovers examples, builds and runs them and reports every failure. |
| `mise run dev -- compiler build-identity [--check]` | Updates or checks the self-hosted compiler source fingerprints. |
| `mise run dev -- build clean --dry-run` | Shows the managed example output directory. Omit the flag to remove it. |
| `mise run dev -- site build` | Regenerates the reference site using Markdown-it, the editor grammar and the local language server. |
| `mise run bench -- ...` | Builds the release compiler and records a benchmark using the existing harness. |

## Example checks

Use `--loose` or `--packages` after `mise run examples:verify --` to run
one group. By default the CLI builds the locked release compiler. Set
`ZEO_BIN` to test a specific binary. The loose programs exercise compiler
primitives without package resolution. They return 42 on success except
for `rectangle.zeo`, which returns zero.

Package checks require a C/C++ toolchain and libclang.
The first run fetches native vendor inputs and pinned Zeo packages. The
Windows inspector runs a compiled Zeo smoke test in ConPTY. To run it against
an existing build, use `zeo run smoke/package.toml -- ./build/lz4-inspector.exe`
from `examples/lz4-inspector`. The GUI target is checked without opening a
window. The verification examples exercise native execution here. Their Lean
proofs have separate qualification procedures.

## Command groups

Use `node scripts/dev.ts GROUP COMMAND --help` to see the inputs for a
particular verifier or packager. Run from the checkout root unless a command
specifies a package directory.

| Group | Commands |
| --- | --- |
| `verify` | `compiler-driver`, `compiler-prerequisites`, `compiler-prerequisite-workload`, `hosted-init`, `native-cross`, `wasi-http-init` |
| `bootstrap` | `host-io` stages and verifies inputs, `snapshot` builds or checks a snapshot, `qualify` prepares and replays one, and `package` assembles the bootstrap kit. |
| `release` | `archive` packages published binaries, `package` assembles the self-hosted source distribution, and `version` prints the package version. |
| `release` checks | `qualify-fixed-point`, `rehearse-rollback`, `check-cutover` |
| `bench` | `run`, `acceptance`, `history`, `optimizer`, `build-equivalence` |

The benchmark commands still run the measurement programs under
[benchmarks](../benchmarks/README.md), which have their own Python dependencies.
The CLI owns argument handling, process setup and history recording.

## Adding a command

Keep argument dispatch in [dev.ts](dev.ts). Put operations in a module under
[cli](cli/) and import shared process, compiler and path helpers from
[runtime.ts](cli/runtime.ts). Pass argument arrays to processes and propagate
failures. Keep mise aliases thin. Use the same commands in CI and local development.

## Installation boundary

Install the renderer dependencies with `npm ci --prefix scripts/site --ignore-scripts`
and `npm ci --prefix editors/vscode --ignore-scripts` before running the site build.
For bootstrap, release commands and the repository test suite, run
`npm ci --prefix scripts/bootstrap --ignore-scripts`. Other groups load independently.

The audited offline installer runs
before Node or Zeo is available. Keep its CMake build definitions, native
audit tools and Windows environment and account setup independent of this CLI.
Run maintainer-side release checks after the audited replay.

## Tests

Run `mise run dev -- test scripts` for the repository commands. The site tests
use the renderer dependencies above. Run `node --test scripts/site/build.test.ts`
after regenerating the reference pages.

## Common workflows

- `mise run toolchain -- COMMAND ...` prepares the compiler environment and
  returns the child process exit code.
- `mise run skills:sync -- --dest DIR` installs the repository skills.
  Use `mise run skills:check -- --dest DIR` to compare them without writing.
- `mise run test:linux` uses WSL on Windows. Run
  `node scripts/dev.ts test tsan` on Linux x64 with nightly Rust.
- `node scripts/dev.ts examples vendor --manifest PATH --verify-only`
  validates the pinned vendor sources. Run package commands from the
  example directory for package-relative paths.
- See the [self-hosting guide](../docs/self-hosting.md) for bootstrap and
  compiler verification, and the [cutover guide](self-hosted-release/cutover.md)
  for release checks.

Give each producer its own directory under `build/`. Only remove directories
owned by that producer. The example runner owns `build/examples/`. Package
builds use the package's own output directory. Leave release worktrees,
verification evidence and manually retained files alone.
