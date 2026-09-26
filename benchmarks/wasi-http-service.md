# WASI HTTP service comparison

Run `mise run bench -- --wasi-http-service --load-client PATH_TO_GO_WRK
--output NEW_DIRECTORY --notes DESCRIPTION`. The fixed 0.3.1 fixture uses the
same handwritten C HTTP adapter for Zeo and C; Zeo and C each supply the same
two trivial probe functions. Both export `wasi:http/handler@0.3.1` and respond
to `GET /` with `200` and `ok\n`. The harness validates the components and
response, starts each on the same pinned Wasmtime host, and rejects any load
client error. The load is three sequential Zeo/C pairs per profile, 32
persistent connections, five seconds per component. Build timing excludes
toolchain setup; C build timing includes WIT binding generation. Startup is
launch to listening. Peak memory covers the Wasmtime service process (working
set on Windows, resident set on Linux). The raw reports pin compiler, SDK,
runtime, load client, source, and lock hashes.

September 26, 2026 medians (build/startup in seconds, sizes in bytes, memory
in KiB, rate in requests per second):

| Host/profile | Zeo / C build | Zeo / C size | Zeo / C startup | Zeo / C peak | Zeo / C rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| Windows iteration | 1.132 / 0.685 | 92,875 / 84,966 | 0.270 / 0.277 | 27,688 / 19,976 | 53,953 / 53,964 |
| Windows shipping | 1.199 / 0.739 | 83,893 / 83,887 | 0.261 / 0.266 | 28,304 / 20,112 | 53,814 / 50,662 |
| WSL iteration | 1.368 / 0.640 | 93,070 / 85,131 | 0.052 / 0.052 | 34,396 / 24,192 | 30,826 / 29,850 |
| WSL shipping | 1.278 / 0.638 | 84,058 / 84,052 | 0.052 / 0.052 | 24,320 / 24,576 | 32,152 / 33,345 |

Raw [Windows](reports/a5db9c2cca1e42de6938dcc89d1f4da07fd2b86abd0f4e13af1acafd1f963710.json)
and [WSL](reports/bffd24946446b71fe18c0683383e9e2980fe4bce814a6dc37df50a7dacfa0b04.json)
reports retain all six rates per host. WSL used `/mnt/c` NTFS. This minimal
fixture measures a static reply through Wasmtime, not the full stdlib HTTP
service, POST bodies, or network-bound latency. Its rates are substantially
below the separate native libuv benchmark because the WASI host and workload
are different. The Windows peak-memory gap and WSL iteration peak sample need
follow-up before setting a tight memory budget; three short samples cannot
establish a regression or confidence interval.
