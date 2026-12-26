# WASI HTTP service comparison

See the [current benchmark procedure](../../docs/wasi-http-service.md).

September 26, 2026 medians (build/startup in seconds, sizes in bytes, memory
in KiB, rate in requests per second):

| Host/profile | Zeo / C build | Zeo / C size | Zeo / C startup | Zeo / C peak | Zeo / C rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| Windows iteration | 1.132 / 0.685 | 92,875 / 84,966 | 0.270 / 0.277 | 27,688 / 19,976 | 53,953 / 53,964 |
| Windows shipping | 1.199 / 0.739 | 83,893 / 83,887 | 0.261 / 0.266 | 28,304 / 20,112 | 53,814 / 50,662 |
| WSL iteration | 1.368 / 0.640 | 93,070 / 85,131 | 0.052 / 0.052 | 34,396 / 24,192 | 30,826 / 29,850 |
| WSL shipping | 1.278 / 0.638 | 84,058 / 84,052 | 0.052 / 0.052 | 24,320 / 24,576 | 32,152 / 33,345 |

Raw Windows (`a5db9c2cca1e`) and WSL (`bffd24946446`)
reports retain all six rates per host. WSL used `/mnt/c` NTFS. This minimal
fixture measures a static reply through Wasmtime, not the full stdlib HTTP
service, POST bodies, or network-bound latency. Its rates are substantially
below the separate native libuv benchmark because the WASI host and workload
are different. The Windows peak-memory gap and WSL iteration peak sample need
follow-up before setting a tight memory budget; three short samples cannot
establish a regression or confidence interval.
