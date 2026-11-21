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
