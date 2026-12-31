# Repository commands

Use the Node version pinned by mise. Run `mise run dev -- --help` for the
command list. The same entry point works as `node scripts/dev.ts` in CI.

| Command | What it does |
| --- | --- |
| `mise run example -- examples/rectangle.zeo` | Builds a loose program in a temporary directory and returns its exit code. |
| `mise run examples:verify` | Discovers examples, builds and runs them and reports every failure. |
| `mise run lean:setup` | Checks the archive SHA-256, verifies the pinned Lean version and commit, and checks that Lake reports the same Lean version. |
| `mise run lean:doctor` | Verifies the pinned Lean version and commit and checks that Lake reports the same Lean version. Prints both banners and the bin directory. |
| `mise run verify:lean` | Runs the live CLI, integer, parity, witness and law proof suites. |
| `mise run dev -- compiler build-identity [--check]` | Updates or checks the self-hosted compiler source fingerprints. |
| `mise run dev -- build clean --dry-run` | Shows the managed example output directory. Omit the flag to remove it. |
| `mise run site:build -- --lsp PATH` | Regenerates the reference site with the supplied self-hosted language server. |
| `mise run test:site` | Checks the generated site's links, index and semantic highlighting. |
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

## Build the documentation site

Use the `zeo-lsp` from a [self-hosted source installation](self-hosted-release/README.md).
From a fresh repository checkout, prepare the pinned Node version and build the site.

```sh
mise trust
mise install node
mise run site:build -- --lsp "/path/to/zeo-install/bin/zeo-lsp"
mise run test:site
```

On Windows, pass the path to `zeo-lsp.exe`. The build installs the locked Node
dependencies, loads the editor grammar, and asks the server for semantic tokens
over stdio. A launch, protocol, or timeout error fails the build before it
writes the highlighted pages.

The [docs workflow](../.github/workflows/docs.yml) builds its language server
from the docs checkout revision. To reproduce its inputs, download the
`bootstrap-host-io-*` artifacts from the run named by the
[bootstrap index](../docs/bootstrap-snapshot-v1.json) into `target/host-io`.
Keep each artifact in its own directory. With the locked bootstrap dependencies
installed, run:

```sh
mise run deps:bootstrap
mise exec -- node scripts/dev.ts bootstrap qualify prepare --bundles target/host-io --out target/prepared
```

Preparation verifies the indexed snapshots and hydrates the pinned package
cache. Follow the [source distribution guide](self-hosted-release/README.md)
with the snapshot for your host from `target/prepared/archives`, the package
cache at `target/prepared/packages`, and the full commit SHA of your checkout.

## Command groups

Use `node scripts/dev.ts GROUP COMMAND --help` to see the inputs for a
particular verifier or packager. Run from the checkout root unless a command
specifies a package directory.

| Group | Commands |
| --- | --- |
| `lean` | `setup`, `doctor`, `bin`, `exec`, `verify` |
| `verify` | `compiler-driver`, `compiler-prerequisites`, `compiler-prerequisite-workload`, `hosted-init`, `native-cross`, `wasi-http-init` |
| `bootstrap` | `host-io` stages and verifies inputs, `snapshot` builds or checks a snapshot, `qualify` prepares and replays one, and `package` assembles the bootstrap kit. |
| `release` | `archive` packages published binaries, `package` assembles the self-hosted source distribution, and `version` prints the package version. |
| `release` checks | `qualify-fixed-point`, `rehearse-rollback`, `check-cutover` |
| `bench` | `run`, `acceptance`, `history`, `optimizer`, `build-equivalence` |

The benchmark commands launch the [benchmark runners](../benchmarks/README.md)
with Node 25 and its standard library.
The CLI owns argument handling, process setup and history recording.

## Lean proof toolchain

`mise run lean:setup` supports Linux x64 and arm64, macOS arm64, and Windows
x64 and arm64. Use `--archive PATH` after `mise run lean:setup --` to install
from an existing copy of the pinned release archive, or `--force` to replace
the managed installation. The cache defaults to `%LOCALAPPDATA%/zeo-tools`
on Windows and `$XDG_CACHE_HOME/zeo-tools` or `~/.cache/zeo-tools` on Linux
and macOS. Set `ZEO_LEAN_TOOLCHAIN_DIR` to change the cache root.

The read-only commands check `ZEO_LEAN_BIN` first when set, then the managed
installation, then PATH. Use `node scripts/dev.ts lean bin` to print only
the verified directory. Use `node scripts/dev.ts lean exec -- COMMAND` to
prepend that directory to PATH for one command. Add `--toolchain` before
the separator to prepare the native C toolchain as well.

Use `mise run verify:lean -- --only cli,laws` to select suites and
`--zeo PATH` to select an existing compiler for the integer, parity and
witness suites. Use `--crlf` to run parity with CRLF fixture inputs. The
[test suite guide](../docs/development/test-suites.md#rust-reference-and-parity)
lists the migrated CLI cases that accept a supplied self-hosted Zeo.

## Adding a command

Keep argument dispatch in [dev.ts](dev.ts). Put operations in a module under
[cli](cli/) and import shared process, compiler and path helpers from
[runtime.ts](cli/runtime.ts). Pass argument arrays to processes and propagate
failures. Keep mise aliases thin. Use the same commands in CI and local development.

## Installation boundary

The root site task installs the renderer and editor dependencies from their npm
locks. For direct Node invocations, install them with `mise run deps:docs ::: deps:site`.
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
- `mise run test:rust` runs the Rust reference suite. `mise run test:linux`
  runs it in WSL on Windows. Run
  `node scripts/dev.ts test tsan` on Linux x64 with nightly Rust.
- `node scripts/dev.ts examples vendor --manifest PATH --verify-only`
  validates the pinned vendor sources. Run package commands from the
  example directory for package-relative paths.
- See the [self-hosting guide](../docs/development/self-hosting.md) for bootstrap and
  compiler verification, and the [cutover guide](self-hosted-release/cutover.md)
  for release checks.

Give each producer its own directory under `build/`. Only remove directories
owned by that producer. The example runner owns `build/examples/`. Package
builds use the package's own output directory. Leave release worktrees,
verification evidence and manually retained files alone.
