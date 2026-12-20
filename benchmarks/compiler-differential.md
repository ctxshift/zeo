# Compiler differential and Rust reference baseline

The runner exercises a native corpus for [self-hosting matrix revision 1](../docs/self-hosting.md#observable-compatibility). It accepts a pinned Rust reference and an optional prebuilt candidate implementing the Zeo CLI. The locked compiler prerequisite package provides the build workload until a Zeo-written compiler exists.

## Reconstruct and run

From the repository root, verify that the full seed commit is available. The two Git blob IDs below must match the documented Cargo and editor locks, respectively.

```sh
git rev-parse b5e698e39a356f5495461ce2b74c758d22140e81:Cargo.lock b5e698e39a356f5495461ce2b74c758d22140e81:editors/vscode/package-lock.json
```

```text
7c333fa3b42b2f2ec35a03626caa6dd79917714b
20f2c8354cec7a416269acaf28fef5111c8be011
```

Create an empty `target/seed-src` directory, then run the following commands from the repository root, proceeding after each succeeds. `tar` here is a host utility. Build with the repository's pinned Rust toolchain. The seed and its Cargo build files live under ignored directories.

```sh
git archive --format=tar -o target/seed.tar b5e698e39a356f5495461ce2b74c758d22140e81
tar -xf target/seed.tar -C target/seed-src
mise exec -- cargo build --release --locked --bins --manifest-path target/seed-src/Cargo.toml --target-dir target/seed-cargo
```

Provide the resulting `target/seed-cargo/release/zeo` and a separately built candidate. Use `.exe` binary paths on Windows. Choose a short, new output directory for each run. Initial hydration fetches the locked Std/Core assets, so it requires network access. Pass `--package-cache` pointing to a prior run's `packages/` directory to replay offline. Every lane receives a fresh copy of those package inputs and resolves the manifest with `--locked`, including during measurement.

```sh
mise run toolchain -- python benchmarks/compiler_differential.py --seed target/seed-cargo/release/zeo --seed-source-revision b5e698e39a356f5495461ce2b74c758d22140e81 --candidate /path/to/candidate/zeo --output target/diff
```

Omit `--candidate` to record the reference and a fresh reference repeat. Supplying a binary with the same digest produces a `seed-replay` report. `--seed-source-revision` records an optional operator declaration. The report separately records the measured SHA-256 of each supplied executable, and the raw evidence records `--build-info`. Source provenance and the absence of a fallback inside a candidate require independent evidence.

## What is compared

- Valid package checks, test discovery and emitted C. Native binaries run in debug, iteration and shipping with checks on and strict floating point. The valid package also runs with checks explicitly off. Runtime division by zero must exit with status 101 and report the debug source site when applicable.
- A UTF-8 and CRLF invalid package and the compiler prerequisite rejection sources go through `check`, `emit-c` and `build`. The runner rejects duplicate JSON members before comparing complete structured diagnostics, including code, severity, byte offsets, ranges, related locations, notes and array order. Failed compilation must leave the output directory empty.
- The verification foundation package runs three native tests and exports laws and total contracts. Every export must match its own executable and manifest digests. The two provenance fields are compared against their respective inputs across compilers, and every remaining metadata field and generated Lean file must agree. A repeat with the same compiler must emit identical bytes, including those provenance fields. The [foundation qualification script](../examples/verified-parity/qualify.py) separately exercises the pinned Lean checks and false-proof controls.
- The locked prerequisite package checks, tests, emits C, and builds and runs the probe. Its driver compiles a sample expression to exact C bytes and exercises missing input, an unbound name, and child spawn failure. No failed probe may publish an output directory.

Raw CLI and program streams, exact commands, exit codes and output file digests are retained per step. Program streams compare as bytes. For compiler presentation and trap stderr, the runner removes ANSI color, equates CRLF stream line endings with LF, and maps known absolute fixture and output prefixes. Structured diagnostic paths, test list locations and verification export destinations also equate Windows path separators. Source bytes and diagnostic arrays stay in their original order.

Each compiler runs twice with fresh fixtures, outputs and Zeo caches. The runner recreates the same absolute working location each time because the seed's verification manifests hash resolved package paths. At the end of every lane it rechecks fixture and package inventories and checks publications against their original receipts, including directories that must stay empty after rejection. Completed lanes move to `rust/`, `rust-repeat/`, `candidate/` and `candidate-repeat/`. Their command receipts refer to the original `active/` location. Emitted C files must agree byte for byte in repeats and across compilers. Different lowering layouts require independent evidence of equivalence before this gate can accept them. Existing commands using `--strict-c` retain exact comparison. For native outputs the runner compares file names and execution results and records sizes and digests for inspection.

The command exits nonzero on either an oracle failure or a required comparison difference. `report.json` identifies failing steps and fields. Saved summaries use the benchmark guide's portable path markers, including `<repo>` for the checkout. Exact local commands and raw streams stay in the run's evidence directories. The following command runs the deliberate perturbations.

```sh
mise exec -- python -m unittest discover -s benchmarks -p test_compiler_differential.py -v
```

## Compare the development lexer

Build `zeo-dev` with the pinned seed and the committed package lock. For a
clean replay, create an empty `target/lex-clean` directory and run these
commands from the candidate repository root. Proceed after each succeeds.
Append `.exe` to both executable paths on Windows.

```sh
git archive --format=tar -o target/lex-clean.tar HEAD
tar -xf target/lex-clean.tar -C target/lex-clean
target/seed-cargo/release/zeo fetch target/lex-clean/compiler/package.toml
git diff --no-index --exit-code compiler/package.lock target/lex-clean/compiler/package.lock
target/seed-cargo/release/zeo fmt target/lex-clean/compiler --check
target/seed-cargo/release/zeo check target/lex-clean/compiler/package.toml --target zeo-dev --locked
mise run toolchain -- target/seed-cargo/release/zeo test target/lex-clean/compiler/package.toml --target zeo-dev --locked
mise run toolchain -- target/seed-cargo/release/zeo build target/lex-clean/compiler/package.toml --target zeo-dev --locked --profile iteration --runtime-checks on --linker system -o target/lex-clean/zeo-dev
mise exec -- python benchmarks/lexer_differential.py --driver target/lex-clean/zeo-dev --out target/lex-diff
```

Use a new output directory for each comparison. The runner extracts the
unmodified Rust lexer from the pinned Git commit and builds a standalone
oracle with the pinned Rust toolchain. It checks token kinds, half-open byte
spans and decoded literal bytes on the compiler and generated-runtime
sources, shared fixtures and the verification foundation sources. Generated
inputs cover every ASCII byte, Unicode and BOMs, escape failures, numeric
spellings at integer-width and exponent boundaries, and truncation.

The Rust lexer stops scanning at its first lexical error, so the runner
compares that error's message and byte span, then compares the driver's
recovered tokens against Rust on the surviving source segments. A separate
witness checks the complete sequence of interleaved scanning and decoding
errors. Point ranges preserve the raw Rust diagnostic offsets. The runner
also checks the driver's line and Unicode scalar columns. It copies the
native driver into its own directory with an empty executable search path
and retains both streams, commands, statuses, input bytes and a summary.
Numeric typing belongs to a subsequent stage.

## Compare the development parser

From the candidate repository root, build a clean copy of the native
development driver with the pinned seed and committed package lock.
Create an empty `target/parse-clean` directory first and proceed after
each command succeeds. Append `.exe` to the driver and seed executable
paths on Windows.

```sh
git archive --format=tar -o target/parse-clean.tar HEAD
tar -xf target/parse-clean.tar -C target/parse-clean
target/seed-cargo/release/zeo fetch target/parse-clean/compiler/package.toml
git diff --no-index --exit-code compiler/package.lock target/parse-clean/compiler/package.lock
target/seed-cargo/release/zeo fmt target/parse-clean/compiler --check
target/seed-cargo/release/zeo check target/parse-clean/compiler/package.toml --target zeo-dev --locked
mise run toolchain -- target/seed-cargo/release/zeo test target/parse-clean/compiler/package.toml --target zeo-dev --locked
mise run toolchain -- target/seed-cargo/release/zeo build target/parse-clean/compiler/package.toml --target zeo-dev --locked --profile iteration --runtime-checks on --linker system -o target/parse-clean/zeo-dev
mise exec -- python benchmarks/parser_differential.py --driver target/parse-clean/zeo-dev --out target/parse-diff
```

Use a new output directory per comparison. The runner archives the Rust seed
revision, builds the oracle with Rust 1.91.1 and the archived Cargo lock, and
records accepted declaration ranges and raw diagnostic offsets. Its syntax
projection compares declaration and contract anchors, generic parameter
ranges, ordered function and test bodies, initializers, expression children,
type arguments, representative ranges, control forms, type starts and
pattern bindings. It preserves return values and the separate results of
each conditional branch and match arm. Record heads include their ordered
type arguments, with plain comptime names and literals normalized to the
seed's type-name representation. Before folding qualified names, the runner
checks that each member spans its receiver through its selector and that
only a dot and optional whitespace or comments separate them. It validates
subtree intervals and diagnostic coordinates independently. Deliberate mutations remove or reorder
expressions and selectors, including record heads and arguments, returns,
branch results, and a foundation law call. Stream validation or expression
comparison must reject each mutation.
A separate witness records the development parser's nesting bound and
confirms recovery at the next declaration.
The oracle observes the seed parser before later compiler stages can desugar
or discard declarations. The checked files include every compiler source,
the verification foundation and compiler-prerequisite fixtures, malformed
input, and generated precedence and recovery cases. The runner executes the
native driver from a standalone directory with an empty executable search
path and retains source bytes, commands, both streams, and a report.

## Compare the development resolver

Build the pinned Rust seed from the archived revision above. Build the
candidate from the locked [compiler package](../compiler/package.toml).
Give the resolver two distinct source locations with byte-identical locks
and copies of the hydrated package cache. This example runs from the
repository root and uses a clean archive of the committed candidate.
Append `.exe` to executable paths on Windows.

```sh
target/seed-cargo/release/zeo fetch compiler/package.toml
git diff --exit-code -- compiler/package.lock
git archive -o target/resolver-clean.tar HEAD
mkdir target/resolver-clean
tar -xf target/resolver-clean.tar -C target/resolver-clean
cp -R compiler/.zeo-packages target/resolver-clean/compiler/
mise run toolchain -- target/seed-cargo/release/zeo build target/resolver-clean/compiler/package.toml --target zeo-dev --locked --profile iteration --runtime-checks on --linker system -o target/resolver-clean/zeo-dev
mise run toolchain -- python benchmarks/resolver_differential.py --seed target/seed-cargo/release/zeo --driver target/resolver-clean/zeo-dev --compiler compiler --replay target/resolver-clean/compiler --out target/resolver-proof
```

The runner compares package and module identities, imports, source membership,
functions, and call bindings on editable package graphs, preserving repeated
rows, grouped callees, and call spans. Rust graph byte columns are converted to
Unicode scalar columns for comparison. The corpus exercises canonical lock
records, lexical shadowing, conflicting declarations, visibility, physical
module aliases, aliased integration roots, and paired test and law selection.
It checks grouped module calls, enum variants beside same-name constants,
construction visibility, and law source identity for hard links and distinct
files. Explicit specialization fixtures compare the selected function or
constructor when declarations share a name and when local values shadow a
name or module alias. They also check field visibility on constructor
fallback. The runner compares the compiler's test closure and imports with
the seed and checks the selected law roots in `examples/verified-parity`.
The Windows `integration-case-0` through `integration-case-3` fixtures
assert the seed's discovery and execution separately from the resolver's
[physical integration root rule](../docs/self-hosting.md#observable-compatibility).
It checks that ordinary builds exclude
the test-only closure, and requires byte-identical records after relocation.
A mutated published input must fail both resolvers. A syntax-only C11 check
compiles the seed's emitted prototypes with the native directory adapter.
Command receipts, streams, and successful comparison counts are retained in
the output directory.

## Measure the reference

Use the same native environment for a candidate measurement. Follow the [benchmark guide](README.md) and record load, power, and storage conditions in `--notes`. Three samples per compiler give three clean builds, each followed by a restart and a private implementation edit. The clean executable moves into its receipt before the edited build, which keeps the primed cache and the same output path. The edit changes one private symbol value so the same probe input folds to 43 instead of 42. Each invocation must publish an executable, emit exactly one successful phase timing record with optional JSON indentation, and produce the expected C bytes when run. The filesystem cache is left intact. The profile is iteration, runtime checks are on, floats are strict, and linking uses the system linker.

```sh
mise run toolchain -- python benchmarks/compiler_differential.py --seed target/seed-cargo/release/zeo --seed-source-revision b5e698e39a356f5495461ce2b74c758d22140e81 --output target/diff-bench --samples 3 --notes "Describe background load, storage and power"
```

Timing covers the restarted build process through link and output publication. Rust and MSVC setup, hydration, fixture copying, source edits, file hashing and the independent native execution oracle are outside build timing. The peak is the compiler process's OS-reported peak working set on Windows or `wait4` maximum resident size on Linux and macOS. It excludes a simultaneous aggregate of compiler and native-tool processes. `samples.json` preserves individual measurements, executable and runtime artifact fingerprints, input file hashes and phase timing data. The runner rechecks the retained executables and C output after each compiler's samples and again after all compilers finish. Check the retained `--explain` streams for reuse. The main report captures machine, native toolchain, SDK and operator notes. Raw tool version probes live beside it.

Coverage is limited to the fixtures above and one native target per invocation. The verification fixtures exercise exports without requiring Lean. General ABI conformance, compiler self-build, C-only bootstrap, and Stage 1/Stage 2 agreement remain separate gates.

## Windows x64 reference

The reference run used Windows 11 Pro build 26300, an Intel Core i7-11700K (8 cores, 16 logical processors), 32 GiB RAM, NVMe storage, and the Windows Balanced power plan with default scheduling and normal background services. Other qualification workloads had finished before the run. The toolchain was Rust and Cargo 1.91.1, MSVC 19.52.37029, linker 14.52.37029.0 and Windows SDK 10.0.26100.0. The Rust seed executable SHA-256 was `fa960f55f39b544f607829c663af8153d97b4288a072e082135a7525f1066c8a`.

The reference and its repeat each captured 52 observations, including 24 structured rejections and 11 native executions. In the recorded workspace, the valid package emitted 3 C files totaling 53,686 bytes and the prerequisite package emitted 19 C files totaling 3,570,906 bytes. The Rust debug compiler built by `mise run test` at `26e67e7c87d40a40030773f1b572c4b7b258673e` also matched all 52 observations with strict C agreement. This exercises the candidate interface with two Rust builds. The separate Lean 4.24.0 foundation run audited 11 proof theorems and 13 certified translations and rejected both deliberate proof failures.

| Probe build | Wall samples (s) | Median / max wall (s) | Median / max compiler peak (MiB) | Executable (bytes) |
| --- | --- | --- | --- | --- |
| Clean | 9.359, 9.338, 9.414 | 9.359 / 9.414 | 58.11 / 58.23 | 348,672 |
| Incremental private edit | 1.468, 1.420, 1.442 | 1.442 / 1.468 | 31.71 / 31.89 | 348,672 |

Each clean sample compiled 81 objects and produced `int folded(void) { return 42; }`. Each private edit compiled one object, reused 68 generated objects and 12 native source objects, and produced `int folded(void) { return 43; }`.
