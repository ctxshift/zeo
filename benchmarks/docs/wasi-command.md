# WASI command benchmark

Run `mise run bench -- --wasi-command --output NEW_DIRECTORY --notes DESCRIPTION`
from an ordinary shell with the pinned Wasm tools installed. The task builds
the Rust reference, checks the SDK, fetches Core and Std 0.2.2 once, and creates
a fresh project for each cold sample. Both programs print
the same line, return an error on failed console output, validate as components,
and export `wasi:cli/run@0.3.0`. The C source uses the same pinned wasi-sdk,
`-O1` for iteration and `-Oz` for shipping. Each sample times cold,
unchanged and edited Zeo builds with a persistent project cache between
builds. C invokes Clang for all three builds. Package download, tool setup,
source edits and construction of the Rust reference are outside the timer.
Add `--version 0.3.1` to compare exact 0.3.1 commands. For that version the
harness applies the same hash-checked SDK 34 startup-object patch as Zeo to the
C baseline. Both builds leave the installed SDK intact. Each report includes
the selected world, exact compiler/tool/lock/fixture hashes, three independent
build samples by default, five fresh startup processes per sample, and one
peak-memory process per sample. Startup includes process creation through
completion of the small edited command, which must print the expected line.
Peak memory is Wasmtime's peak resident set on Linux and peak working set
on Windows. These metrics include the host runtime.

See the [historical measurements](../evidence/observations/wasi-command.md).
