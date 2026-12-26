# Custom WIT component comparison

Run `mise run bench -- --wasi-custom --output NEW_DIRECTORY --notes DESCRIPTION`.
The task runs `benchmarks/wasi_custom.ts` with Node 25.
The fixed [WIT world](fixtures/wasi-custom/api.wit) exports `run() -> u32`;
equivalent Zeo and C functions return 42, then an edit changes both to 43.
The harness validates both components and invokes both with the pinned
Wasmtime. Cold C time includes `wit-bindgen c` generation. Zeo's fetched local
package lock and all fixture, compiler, and tool hashes are in each raw report.
Each host uses three independent build samples and five fresh Wasmtime
processes per sample. Peak memory includes Wasmtime and is peak working set on
Windows or peak resident set on Linux.

September 26, 2026 medians (seconds, except startup in milliseconds; sizes in
bytes; peak memory in KiB):

| Host/profile | Zeo cold / unchanged / edit | C cold / rebuild / edit | Zeo / C size | Zeo / C startup | Zeo / C peak |
| --- | --- | --- | ---: | ---: | ---: |
| Windows iteration | 0.862 / 0.286 / 0.886 | 0.433 / 0.451 / 0.414 | 162,543 / 72,107 | 32.6 / 30.2 | 14,220 / 14,240 |
| Windows shipping | 0.814 / 0.285 / 0.803 | 0.424 / 0.425 / 0.408 | 161,779 / 72,095 | 30.5 / 30.5 | 14,248 / 14,224 |
| WSL iteration | 0.968 / 0.388 / 0.986 | 0.408 / 0.371 / 0.385 | 162,705 / 72,263 | 9.8 / 8.8 | 17,792 / 17,920 |
| WSL shipping | 0.996 / 0.398 / 0.981 | 0.404 / 0.381 / 0.383 | 161,984 / 72,251 | 9.9 / 9.0 | 17,664 / 17,792 |

Raw Windows (`8dd50b6fc8fc`) and WSL (`6a65ed21b192`)
reports retain every sample; Windows had one high C build sample. WSL ran from
`/mnt/c` NTFS. These single-machine medians are not confidence intervals.
