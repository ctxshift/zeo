# Rust/Go runtime-equivalence benchmark for Zeo on Windows

## Decision

Use a generated, single-engine version of the repository's **bounded bytecode VM**
as the first cross-language runtime comparison. Implement the same engine in Zeo,
Rust, and Go; generate their bytecode arrays from one canonical fixture; validate
the same ten malformed programs and the same independent checksum oracle; and time
only the valid execution loop.

This is a good test of integer code generation, branches, checked array access,
small fixed-size state, tagged failures, and function boundaries. It is not a
general ranking of the languages. The existing VM already has an exact instruction
contract, a JavaScript oracle that derives the result algebraically rather than running
the interpreter, and Windows measurements. See the repository's
[VM description](../../benchmarks/docs/vm.md), [engine template](../../benchmarks/fixtures/templates/vm.zeo),
[generator](../../benchmarks/fixtures/generators/vm.ts), and [oracle](../../benchmarks/src/runtime/runtime.ts).

Do **not** use the frozen 150-module VM source graph unchanged for the language
comparison. Its repeated engine translation units intentionally model Zeo build
scale. A Rust or Go port with one engine and a table of programs would have a
different optimization problem. Generate one engine and the same two program
arrays in every language for the runtime comparison; keep the 1,000-file corpus
for Zeo compilation work.

The bounded parser is the best second workload after the VM. It adds UTF-8
validation, byte scanning, typed errors, and decimal accumulation, but Go strings
do not themselves promise validated UTF-8, so a Go port must explicitly call
`utf8.Valid` if Zeo's `text.validate` and Rust's `str::from_utf8` remain in the
timed path. The repository's [parser contract](../../benchmarks/docs/parser.md) is
precise enough to port ([Go string types](https://go.dev/ref/spec#String_types)).

A direct SHA-256 implementation is a useful **language-neutral control** if a
second fixture is affordable. Generate message blocks from a specified `u32` LCG,
implement SHA-256 directly with fixed arrays and no crypto libraries/assembly, and
check the digest against the NIST vectors and an independent oracle. The algorithm
and bit operations have an external authoritative specification
([NIST FIPS 180-4](https://doi.org/10.6028/NIST.FIPS.180-4),
[NIST hash test vectors](https://csrc.nist.gov/projects/cryptographic-algorithm-validation-program/secure-hashing)).
This control is excellent for scalar arithmetic/rotation codegen but less specific
to Zeo's distinctive checked errors and storage model, so it complements rather
than replaces the repository VM.

The serializer, services, and interface-dispatch cases should not be the first
cross-language comparison: reflection/code generation, runtime scheduling,
interface representation, allocation, and inlining policy would dominate before
a baseline is understood.

## What “equivalent” means

Semantic equivalence is a hard prerequisite; performance equivalence is an
observed ratio with a predeclared tolerance, not “no statistically significant
difference.” The first implementation should report ratios without making them a
compiler acceptance gate. After variance is known, choose a practical equivalence
band before looking at later results (for example, 0.90–1.10 for Zeo/reference
median runtime). A single synthetic workload cannot establish general parity.

The generated implementations must satisfy all of these constraints:

1. **Identical work.** Start with `modules = 2`, `size = 48`, `seed = 7`, and
   `rounds = 1_000_000`. Each timed round executes both generated programs. The
   seed passed to a program is `(seed + round) % 1000`. The parameters may be
   increased together if the median is below one second, but their values and the
   canonical fixture hash must be recorded.
2. **Identical VM.** Use the nine opcodes, four `i32` stack slots, eight `i32`
   cells, eight allocation flags, monotonically advancing byte program counter,
   and halt rules in [the VM contract](../../benchmarks/docs/vm.md). Do not add jumps,
   host pointers, heap allocation, exceptions/panics, or a garbage-collected guest
   heap.
3. **Identical failures.** Before timing, run the existing ten negative programs
   per generated program and require the exact error category: Opcode, Truncated,
   Stack, Address, Allocation, Leak, or Halt. A panic is not an equivalent typed
   failure. Zeo should use `Result<i32, VmError>`, Rust should use
   `Result<i32, VmError>`, and Go should use a small concrete result/error-code
   value—not the `error` interface, which changes representation and may introduce
   dynamic dispatch or allocation.
4. **Identical integer semantics.** Values and the final checksum are signed
   32-bit integers. Addition and multiplication in the VM and checksum are modulo
   \(2^{32}\). Zeo uses `num.wrapping_add`/`num.wrapping_mul`; Rust uses
   `i32::wrapping_add`/`i32::wrapping_mul`; Go uses `int32` operands. Rust documents
   these methods as modular operations, while the Go specification defines signed
   overflow as legal and deterministic and forbids assuming that it cannot happen
   ([Rust `i32`](https://doc.rust-lang.org/std/primitive.i32.html),
   [Go integer overflow](https://go.dev/ref/spec#Integer_overflow)). Do not rely on
   ordinary overflowing Rust operators, whose behavior depends on overflow-check
   settings ([Rust overflow rules](https://doc.rust-lang.org/reference/expressions/operator-expr.html#overflow)).
5. **Identical safety boundary.** Use safe, bounds-checked indexing in all three
   implementations. No Rust `unsafe`, unchecked slice access, Go assembly, or Zeo
   `runtime-checks = false`. Loop counters and program positions must be bounded so
   that only the explicitly wrapping data operations can overflow.
6. **Identical state lifetime.** Construct fresh fixed-size VM state for every
   program execution. It should remain stack-eligible and must not be pooled or
   shared. Verify Go escape analysis in a separate diagnostic build, but do not use
   diagnostic compiler flags for the measured binary.
7. **Observable result.** Read seed, rounds, and expected checksum from the process
   environment after startup. Print the checksum and elapsed time as JSON and exit
   unsuccessfully on mismatch. The existing JavaScript oracle remains authoritative.
   Because runtime input affects an externally checked result, the loop is
   observable; language-specific `black_box` tricks are unnecessary.
8. **Same timed region.** Run negative cases and one valid warm-up round before the
   timer. Start the monotonic timer immediately before the rounds loop and stop it
   immediately after. Formatting, JSON output, environment parsing, process
   startup, and oracle computation stay outside. Rust's `Instant` uses
   `QueryPerformanceCounter` on Windows; Go's `time.Now` carries a monotonic reading
   used by subtraction ([Rust `Instant`](https://doc.rust-lang.org/std/time/struct.Instant.html),
   [Go `time`](https://pkg.go.dev/time#hdr-Monotonic_Clocks)). One start/stop pair
   makes any remaining API overhead negligible relative to a one-second-or-longer
   sample.

Generate sources and a small manifest from one TypeScript model rather than maintaining
three hand-copied bytecode lists. The manifest should include parameters, source
hashes, bytecode hash, negative-case hash, expected checksum, compiler versions,
commands, environment, and executable hashes. Retain the generated sources with a
baseline report so code-review can compare implementation shape.

## Optimization tracks

The primary track should represent an ordinary optimized developer build with
runtime checks and without whole-program LTO or PGO:

| Implementation | Required settings |
| --- | --- |
| Zeo | `iteration`, runtime checks on; on Windows this is MSVC `/O2`, debug information on, and no LTO. |
| Rust | Pinned repository Rust 1.91.1, `opt-level=3`, `lto=off`, one codegen unit for this single small crate, overflow checks on, MSVC target. Explicit wrapping operations preserve the intended data arithmetic. |
| Go | Pin and record one Go release; standard `gc` optimized build, `GOOS=windows`, `GOARCH=amd64`, `GOAMD64=v1`, `CGO_ENABLED=0`, and `-pgo=off`. Do not use `-gcflags=all=-N -l`, which disables normal optimization. |

Cargo documents that optimization level 3 enables all optimizations, LTO trades
link time for whole-program optimization, and release defaults otherwise disable
overflow checks; these benchmark settings therefore need to be explicit
([Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)). Rustc's
LTO modes are documented in the [rustc codegen options](https://doc.rust-lang.org/rustc/codegen-options/index.html#lto).
Go's build command documents `-trimpath`, tool flags, build parallelism, and other
shared flags ([`go build`](https://pkg.go.dev/cmd/go#hdr-Compile_packages_and_dependencies)).
Go PGO is a separate optimization input and can materially improve selected
programs, so it must not enter only one side of this baseline
([Go PGO](https://go.dev/doc/pgo)).

An optional second track can compare maximum-throughput builds: Zeo `shipping`
against Rust fat LTO with one codegen unit. Go has no directly corresponding LTO
switch, so report its ordinary optimized binary again and label the asymmetry; a
separate all-language PGO experiment is only valid after representative profiles
and matching policy exist. Do not mix native-CPU tuning into the portable baseline.

## Windows runtime build and run commands

These commands remain the proposed workflow for the separate runtime-equivalence
fixture. The repository now has a different, implemented
[matched build corpus](../../benchmarks/evidence/observations/build-equivalence.md) for compiler latency;
do not substitute its multi-package result for this one-engine runtime study.

Once the runtime-equivalence generator and runner exist, generate the three
sources with two programs of size 48 into `build/equivalence-vm`. Run these
build commands from the repository root.

```powershell
mise run build:release

New-Item -ItemType Directory -Force build/equivalence-vm/bin | Out-Null

mise run toolchain -- target/release/zeo.exe build build/equivalence-vm/zeo `
  -o build/equivalence-vm/bin/zeo-vm.exe --profile iteration --runtime-checks on

mise run toolchain -- rustc --edition=2024 build/equivalence-vm/rust/main.rs `
  -o build/equivalence-vm/bin/rust-vm.exe -C opt-level=3 -C lto=off `
  -C codegen-units=1 -C debuginfo=1 -C overflow-checks=on

$env:GOOS = 'windows'
$env:GOARCH = 'amd64'
$env:GOAMD64 = 'v1'
$env:CGO_ENABLED = '0'
go build -trimpath -buildvcs=false -pgo=off `
  -o build/equivalence-vm/bin/go-vm.exe ./build/equivalence-vm/go
```

Run the three binaries in the proposed measurement harness with seed 7, one
million rounds, and 15 samples. Record the power plan, temperature, and
background load.

Before the measured run, capture versions and target defaults:

```powershell
rustc -vV
cargo -vV
go version
go env GOOS GOARCH GOAMD64 GOEXPERIMENT
mise run toolchain -- cl
```

The repository pins Go 1.27.0 in `.mise.toml`. Use that mise-provided tool; do not
silently use another `go` from `PATH`.

The runner should launch in rotating order (`Zeo, Rust, Go`; then `Rust, Go, Zeo`;
then `Go, Zeo, Rust`) to spread thermal and background-load drift. Use one process
per sample, keep `GOMAXPROCS=1` for the single-threaded Go workload, wait only
outside measured process time, and preserve every raw observation and failure.

## Metrics and interpretation

The primary metric is median **nanoseconds per guest instruction**. Also retain:

- fixed-work elapsed seconds and instructions per second;
- minimum, median, maximum, and all raw samples for each implementation;
- paired-order and unpaired median ratios `Zeo/Rust` and `Zeo/Go`;
- exact checksum, expected checksum, negative-case result, and exit status;
- executable size, with the warning that Rust and Go runtime/linkage choices make
  this a packaging metric rather than a pure code-size comparison;
- peak working set and allocation counts only as separately collected diagnostics,
  never mixed into the timed run;
- CPU, Windows version, power plan, toolchain versions, target/ISA settings, binary
  hashes, commands, background-load note, and fixture/source hashes.

Fifteen one-second-or-longer samples are a reasonable first characterization, not
a confidence claim. If this becomes a regression gate, emit the standard Go
benchmark text format as an additional artifact and use the Go project's
`benchstat` for repeated A/B distributions; the official `testing` documentation
identifies `benchstat` as the statistical comparison tool
([Go benchmark documentation](https://pkg.go.dev/testing#hdr-Benchmarks)). Keep the
repository's existing policy that raw failures remain visible and that short
sample sets do not imply statistical confidence
([benchmark method](../../benchmarks/docs/methodology.md)).

Compilation measurements belong in a separate report. The implemented
[build-equivalence corpus](../../benchmarks/evidence/observations/build-equivalence.md) now supplies a
hashed 129-node graph, matched edit scenarios, isolated language caches, restarted
commands, and a Windows baseline. Zeo's generated C/MSVC
pipeline, Cargo/rustc, and Go's package cache have different units and cache
models. Comparing a two-file Rust or Go program with Zeo's 1,000-file compilation
corpus would not explain Zeo's Windows bottleneck. Continue using Zeo's phase and
artifact timings for build optimization. Keep the matched build report separate
from this runtime-equivalence design.

## Main validity traps

- **Different source topology:** duplicated Zeo engines versus one Rust/Go engine
  changes inlining, code size, instruction cache, and LTO opportunities.
- **Different arithmetic:** Rust ordinary `+`/`*`, host-sized `int`, or a widened
  checksum silently changes overflow behavior. Use explicit `i32`/`int32` rules.
- **Different error representation:** Go's `error` interface is not equivalent to
  a small Zeo/Rust enum in this workload.
- **Removed work:** constant inputs or an unchecked checksum let optimizers fold or
  delete the interpreter. Runtime environment inputs plus the oracle prevent that.
- **Safety mismatch:** unchecked indexing or disabled Zeo checks answers a different
  question. Disassemble hot paths after correctness passes to detect accidental
  work removal, not to require identical instructions.
- **Harness mismatch:** do not compare a Go `testing.B` number, a Rust criterion
  number, and Zeo's self-timer. Go's benchmark loop deliberately manages timers and
  optimizer liveness for Go code ([`testing.B.Loop`](https://pkg.go.dev/testing#B.Loop));
  that is useful inside Go, but not a shared three-language timing boundary.
- **Optimization mismatch:** record LTO, PGO, overflow checks, target CPU/ISA, debug
  info, and toolchain release. “Release” is not a cross-language specification.
- **GC tuning:** the primary VM should allocate nothing in the timed loop. Do not
  set `GOGC=off` merely to improve the Go result; the official GC guide describes
  it as a real CPU/memory policy change ([Go GC guide](https://go.dev/doc/gc-guide)).
- **Too-short samples and fixed order:** process noise, antivirus scanning, power
  state, and thermal drift can dominate. Make samples long enough, rotate order,
  note host conditions, and do not run compilation concurrently.
- **Overclaiming:** this VM emphasizes scalar dispatch and safe fixed storage. Add
  the parser next, then an allocation-heavy workload only when all languages can
  implement the same ownership and lifetime of allocated data. Keep every workload
  result separate so an aggregate cannot hide a large loss.

## Recommended implementation sequence

1. Add a canonical equivalence generator and manifest; have it emit one engine and
   two bytecode arrays in Zeo, Rust, and Go from the [existing VM instruction model](../../benchmarks/fixtures/generators/vm.ts).
2. Port the engine with the constraints above and add cross-language tests for all
   negative cases plus several seeds/round counts against the existing JavaScript
   oracle.
3. Add the rotating Windows runner and JSON report, then run a short smoke set.
4. Inspect optimized disassembly/escape diagnostics once to rule out deleted work
   or Go heap escape; rebuild normally for measurements.
5. Freeze hashes and collect the first 15-sample Windows baseline. Report ratios;
   do not set a release gate until repeat-run variance is known.
6. Port the bounded parser as a separately reported second workload. Do not average
   it with the VM until both have an agreed weight and stable methodology.
