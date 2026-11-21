# Bundled runtime helper measurements

The fixture validates UTF-8 and parses signed decimal text. Its exit code is 42.
Measurements use the release compiler and three fresh-cache builds per profile,
with runtime checks enabled. The baseline is commit `068c1e2`, where both
algorithms are C helpers. The second build includes both migrations.
Windows uses x64 MSVC and Linux uses x64 GCC under WSL2. These are local smoke
measurements with concurrent development activity. Build seconds are medians.
The byte counts are from the first executable and its generated C sources.

```sh
mise run bench -- --fixture benchmarks/fixtures/runtime-migration --output build/runtime-measure --samples 3 --cases cold --profiles iteration shipping --notes "local smoke measurement"
```

| Host | Profile | Implementation | Build (s) | Executable bytes | Generated C bytes |
| --- | --- | --- | ---: | ---: | ---: |
| windows | iteration | C | 0.699 | 112640 | 43816 |
| windows | iteration | Zeo | 1.158 | 113664 | 53995 |
| windows | shipping | C | 0.656 | 112128 | 43753 |
| windows | shipping | Zeo | 0.793 | 113152 | 53932 |
| linux | iteration | C | 0.398 | 23528 | 43123 |
| linux | iteration | Zeo | 0.374 | 28992 | 53302 |
| linux | shipping | C | 0.421 | 15744 | 43060 |
| linux | shipping | Zeo | 0.372 | 16192 | 53239 |

## Allocator capacity checks

The final compiler also uses a Zeo helper for capacity checks. The same
fixture, sample count, profiles and output oracle apply.

| Host | Profile | Build (s) | Executable bytes | Generated C bytes |
| --- | --- | ---: | ---: | ---: |
| windows | iteration | 2.712 | 112640 | 54835 |
| windows | shipping | 1.229 | 113152 | 54772 |
| linux | iteration | 0.461 | 29352 | 54142 |
| linux | shipping | 0.555 | 16312 | 54079 |

A separate smoke test allocated and filled 4 KiB 50,000 times. An external C
translation unit checked the endpoints after each allocation. Seven process
runs per build gave the following median elapsed times, including launch.

| Host | Original C loop | Zeo capacity check and native bulk fill |
| --- | ---: | ---: |
| Windows x64 | 10.83 ms | 7.52 ms |
| Linux x64 (WSL2) | 2.00 ms | 1.56 ms |

Run `mise run toolchain -- python benchmarks/runtime_fill.py BASELINE CURRENT`
with the two benchmark output directories to repeat the comparison.

## Existing workload coverage

The checked iteration profile passed each workload's output oracle on Windows
x64 with MSVC and Linux x64 under WSL2 with GCC. Both runs used seed 7.

| Workload | Generated size | Runtime rounds |
| --- | --- | ---: |
| Parser | 254 modules | 10,000 |
| Containers | 80 modules × 16 items | 1,000 per variant, all five variants |
| Services | 100 services × 1,024 | 20 |
| VM | 150 modules × 48 | 1,000 |

Updating the generators for current Zeo syntax changed their source hashes.
Use fresh same-source baselines for timing comparisons.
