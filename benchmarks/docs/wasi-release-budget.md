# WASI 0.3.1 preview release gate

The [command](wasi-command.md), [custom WIT](wasi-custom.md), and
[HTTP service](wasi-http-service.md) baselines use the release compiler, pinned
SDK 34 and Wasmtime 49.0.1 on Windows x64 and WSL Linux x64. Repeat each
benchmark with three samples before a preview release and retain the raw JSON.

```sh
mise exec -- node benchmarks/src/wasi/check_wasi_budget.ts --host windows --command COMMAND.json --custom CUSTOM.json --http HTTP.json
```

Use `--host wsl` for the WSL2 reports and `--version 0.3.1` when measuring the
command fixture.
The checker requires three samples per profile, operator notes, and compiler
hashes. The independent package acceptance in the `zeo-stdlib` repository's
`docs/wasi-consumer-acceptance.md` is a separate functional gate for 0.3.0
and 0.3.1.

Numeric ceilings include headroom for short-run variation on this machine
class and filesystem layout. Times are
seconds, sizes bytes, and peak Wasmtime process memory KiB. The rate floor is
requests per second with zero errors. HTTP Zeo/C ratio must also be at least
0.80 in both profiles.

| Fixture/host | Iteration cold / unchanged / edit | Shipping cold / unchanged / edit | Iteration / shipping size ceiling | Startup ceiling | Peak ceiling | HTTP rate floor |
| --- | --- | --- | --- | ---: | ---: | ---: |
| Command Windows | 5.0 / 0.75 / 5.0 | 4.5 / 0.75 / 4.5 | 900,000 / 650,000 | 0.08 | 30,000 | — |
| Command WSL | 8.0 / 2.5 / 8.0 | 6.0 / 2.5 / 6.0 | 900,000 / 650,000 | 0.05 | 30,000 | — |
| Custom WIT Windows | 2.0 / 0.6 / 2.0 | 2.0 / 0.6 / 2.0 | 220,000 / 220,000 | 0.08 | 30,000 | — |
| Custom WIT WSL | 2.0 / 0.8 / 2.0 | 2.0 / 0.8 / 2.0 | 220,000 / 220,000 | 0.05 | 30,000 | — |
| HTTP Windows | 2.0 build | 2.0 build | 130,000 / 130,000 | 0.60 | 40,000 | 40,000 |
| HTTP WSL | 2.5 build | 2.5 build | 130,000 / 130,000 | 0.20 | 45,000 | 20,000 |

See the [archived gate result](../evidence/observations/wasi-release-budget.md).
