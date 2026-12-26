# Custom WIT component comparison

See the [current benchmark procedure](../../docs/wasi-custom.md).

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
