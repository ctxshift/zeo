# Runtime byte benchmarks

Use an idle host and a prebuilt compiler from the repository root.

```sh
mise run toolchain -- node benchmarks/src/runtime/runtime_map.ts PATH_TO_ZEO
```

The shipping builds measure `intrinsic.map.get` with ASCII and mixed UTF-8 keys
of 8, 24, 256 and 16,384 bytes. The one-entry map alternates hits and misses.
Every run checks the exact hit count. Compiler work is outside the timer.
The median of five process-wall measurements includes amortized startup and
map setup.

For isolated byte helper timings, compile [the byte driver](../fixtures/runtime/runtime_bytes.c)
as an optimized C11 program. It checks empty, equal, prefix and differing byte
sequences, checks hash consistency, then reports combined comparison and hash
CPU time across boundary lengths and misses for repeated-prefix needles.
To time the generated UTF-8 validator, use an existing
Zeo executable to run `zeo emit-c examples/text.zeo -o build/utf8-unit.c`,
then compile [the UTF-8 driver](../fixtures/runtime/runtime_utf8.c) with `build`
on the include path. The driver checks rejection by both validators, verifies successful
validation of ASCII and mixed UTF-8, and times the generated validator loop
with CPU time. These measurements use different boundaries from map lookups.

The [runtime migration fixture](../fixtures/runtime-migration/) checks UTF-8
validation and signed decimal parsing with an exit-42 oracle. Measure three
cold builds per profile with:

```sh
mise run bench -- --fixture benchmarks/fixtures/runtime-migration --output build/runtime-measure --samples 3 --cases cold --profiles iteration shipping --notes "Describe host load"
```

To compare the fill helper from two such result directories, run
`mise run toolchain -- node benchmarks/src/runtime/runtime_fill.ts BASELINE CURRENT`.
The helper extracts the single generated C unit from the first cold shipping
sample in each directory. A separate C translation unit verifies the endpoint
values on each of 50,000 4 KiB fills. The median of seven runs includes process
launch. See the [historical results](../evidence/observations/runtime-migration.md).
