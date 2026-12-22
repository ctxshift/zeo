# Repository commands

Use the Node version pinned by mise. Run `mise run dev -- --help` for the
command list. The same entry point works as `node scripts/dev.ts` in CI.

| Command | What it does |
| --- | --- |
| `mise run example -- examples/rectangle.zeo` | Builds a loose program in a temporary directory and returns its exit code. |
| `mise run examples:verify` | Discovers examples, builds and runs them and reports every failure. |
| `mise run dev -- build clean --dry-run` | Shows the managed example output directory. Omit the flag to remove it. |
| `mise run dev -- site build` | Regenerates the reference site using uv, the editor grammar and the local language server. |
| `mise run bench -- ...` | Builds the release compiler and records a benchmark using the existing harness. |

## Example checks

Use `--loose` or `--packages` after `mise run examples:verify --` to run
one group. By default the CLI builds the locked release compiler. Set
`ZEO_BIN` to test a specific binary. The loose programs exercise compiler
primitives without package resolution. They return 42 on success except
for `rectangle.zeo`, which returns zero.

Package checks require Python 3.11 or newer, a C/C++ toolchain and libclang.
The first run fetches native vendor inputs and pinned Zeo packages. The
Windows inspector also uses uv to run its terminal test. The GUI target is
checked without opening a window. The verification examples exercise native
execution here. Their Lean proofs have separate qualification procedures.

## Adding a command

Keep argument dispatch in [dev.ts](dev.ts). Put operations in a module under
[cli](cli/) and import shared process, compiler and path helpers from
[runtime.ts](cli/runtime.ts). Pass argument arrays to processes and propagate
failures. Keep mise aliases thin. The benchmark, vendor and documentation
helpers still use Python while their callers migrate. The offline release
bootstrap must work before a compiler or Node is available.

Give each producer its own directory under `build/`. Only remove directories
owned by that producer. The example runner owns `build/examples/`. Package
builds use the package's own output directory. Leave release worktrees,
verification evidence and manually retained files alone.
