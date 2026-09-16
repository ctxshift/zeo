# Bounded decimal-list parser

Generate and measure the fixture from an x64 developer shell:

```sh
python benchmarks/generate.py parser --output build/parser-fixture --modules 2 --size 16
python benchmarks/runtime.py --compiler target/release/zeo.exe --fixture build/parser-fixture --output build/parser-runtime --rounds 1000000 --samples 5 --notes "Record host load and power conditions"
python benchmarks/run.py --compiler target/release/zeo.exe --fixture build/parser-fixture --output build/parser-build --profiles iteration --samples 1 --notes "Build smoke measurement"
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
Each module's field values differ. Every module executes; none is padding. The
parser is copied from the handwritten template, while callers, input literals,
failure checks, and entry point are generated. Reports list source lines/files,
module count, input bytes/numbers per round, template provenance and source hashes.
Generated line counts are not claims of handwritten project complexity.

The executable reads seed/rounds from an external C timing helper, outside the
timed region. This prevents the compiler from assuming the input values. The
helper uses QueryPerformanceCounter on Windows or CLOCK_MONOTONIC on Linux,
prints elapsed seconds and a checksum, and compares it against an independent
Python oracle. Zeo performs parsing, UTF-8 validation, looping and aggregation;
C supplies only input, timing, output and oracle comparison. Explicit wrapping
aggregation avoids a workload-size-dependent overflow panic.

The private-edit case changes an equivalent decimal multiplier expression.
The build runner primes the cache, edits only that implementation, restarts the
compiler, verifies the executable, and records invalidation. Explicit native
link inputs currently force relinking even for an unchanged source workload;
native object reuse remains observable. The helper's build is recorded separately
and excluded from edit-to-launch measurements because it did not change.

Runtime comparisons use checks on and identical helper optimization flags for
iteration and shipping, with LTO enabled for shipping. Each profile's raw samples
and output size remain visible. Five samples improve visibility over a single
run but do not establish an aggregate 5% acceptance result; the final frozen
corpus protocol defines the acceptance treatment.

## Initial Windows evidence

The [runtime report](results/parser-runtime-windows.json) records five samples
of one million rounds per profile with two caller modules and 16 fixed numbers
per caller. Median runtime was 0.349907 s for iteration and 0.359405 s for
shipping. This isolated fixture shows no iteration slowdown in that run; profile
order and uncontrolled host load prevent a general performance claim.

The [build report](results/parser-build-windows.json) records successful cold,
unchanged and private-edit iteration builds. An additional run with seed 8 and
17 rounds passed its independently calculated checksum; deliberately increasing
that expected checksum by one made the executable fail as required.
