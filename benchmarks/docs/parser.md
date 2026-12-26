# Bounded decimal-list parser workload

Generate and measure the fixture from the repository root:

```sh
mise exec -- node benchmarks/fixtures/generators/generate.ts parser --output build/parser-fixture --modules 2 --size 16
mise run toolchain -- node benchmarks/src/runtime/runtime.ts --compiler target/release/zeo.exe --fixture build/parser-fixture --output build/parser-runtime --rounds 1000000 --samples 5 --notes "Record host load and power conditions"
mise run toolchain -- node benchmarks/src/build/run.ts --compiler target/release/zeo.exe --fixture build/parser-fixture --output build/parser-build --profiles iteration --samples 1 --notes "Build smoke measurement"
```

The handwritten parser accepts `digits (',' digits)*`, with decimal values in
0..65535 and no whitespace/signs. It consumes validated borrowed UTF-8 `Text`,
reads its bytes, and returns a wrapping i32 sum or a typed Empty/Syntax/Range
error. Leading zeroes are accepted. Empty input, leading/trailing or doubled
commas, out-of-range numbers and non-digit characters execute as negative
fixtures before timing begins. Arbitrary invalid UTF-8 belongs to the text
validator's existing conformance tests.

`--modules` creates independent caller modules. `--size` selects the deterministic
numeric fields per caller, plus a first digit varied by a runtime seed and round.
Each module's field values differ, and every module executes. The
parser is copied from the handwritten template, while callers, input literals,
failure checks, and entry point are generated. Reports list source lines/files,
module count, input bytes/numbers per round, template provenance and source hashes.

The [shared runtime harness](compilation.md#generated-workload-runtimes)
computes its checksum independently from the deterministic field values and
runtime first digit. Zeo performs parsing, UTF-8 validation, looping and
wrapping aggregation.

The private-edit case changes an equivalent decimal multiplier expression.
The build runner primes the cache, edits only that implementation, restarts the
compiler, verifies the executable and records invalidation. The helper build
is recorded outside edit-to-launch time. Inspect object and link reuse
separately when explicit native objects are linked. Use the
[frozen corpus](acceptance.md) for the aggregate and per-workload runtime gates.

See the [historical measurements](../evidence/observations/parser.md).
