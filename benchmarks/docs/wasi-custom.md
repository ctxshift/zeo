# Custom WIT component benchmark

Run `mise run bench -- --wasi-custom --output NEW_DIRECTORY --notes DESCRIPTION`.
Use the pinned Wasm tools and run from the repository root.
The fixed [WIT world](../fixtures/wasi-custom/api.wit) exports `run() -> u32`.
Equivalent Zeo and C functions return 42, then an edit changes both to 43.
The harness validates both edited components and checks that each prints 43
when invoked with the pinned Wasmtime. A fresh project starts each cold
sample. Zeo repeats the unchanged and edited builds with its persistent cache,
while C invokes Clang again. Cold C time also includes `wit-bindgen c` generation.
Tool setup, package fetching and the edits are outside build timing. Zeo's fetched local
package lock and all fixture, compiler, and tool hashes are in each raw report.
Each host uses three independent build samples and five fresh Wasmtime
processes per sample by default. Startup includes launch through completion of
the small invocation. A separate memory run records peak working set on Windows
or peak resident set on Linux for the Wasmtime process.

See the [historical measurements](../evidence/observations/wasi-custom.md).
