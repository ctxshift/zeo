# WASI 0.3.1 preview release gate

The [command](wasi-command.md), [custom WIT](wasi-custom.md), and
[HTTP service](wasi-http-service.md) baselines use the release compiler, pinned
SDK 34 and Wasmtime 49.0.1 on Windows x64 and WSL Linux x64. Repeat each
benchmark with three samples before a preview release, retain the raw JSON,
and pass those reports to `python benchmarks/check_wasi_budget.py --host
windows|wsl --command COMMAND.json --custom CUSTOM.json --http HTTP.json`.
The checker requires three samples per profile, operator notes, and compiler
hashes. The independent package acceptance in the `zeo-stdlib` repository's
`docs/wasi-consumer-acceptance.md` is a separate functional gate for 0.3.0
and 0.3.1.

Numeric ceilings below include headroom for short-run variation. They apply
to this machine class and filesystem layout, not arbitrary CI hosts. Times are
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

The archived two-host reports pass this gate. A synthetic Windows command
cold-build value of 99 seconds failed it. This gate catches large regressions;
it does not claim statistical confidence or enforce parity with C build time.
The command and custom WIT fixtures are small. The HTTP fixture returns a
static body and does not measure the full stdlib service or remote network.
WSL builds from `/mnt/c` NTFS. Windows HTTP peak working set was higher for
Zeo than C, and one WSL iteration memory sample was high; those observations
need repeat runs before setting a tighter budget. A newer SDK with native
0.3.1 startup support should replace Zeo's pinned SDK 34 patch and prompt a
fresh baseline.
