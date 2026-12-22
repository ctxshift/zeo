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
git --no-replace-objects -c core.autocrlf=false archive --format=tar -o target/seed.tar b5e698e39a356f5495461ce2b74c758d22140e81
tar -xf target/seed.tar -C target/seed-src
mise exec -- cargo build --release --locked --bins --manifest-path target/seed-src/Cargo.toml --target-dir target/seed-cargo
```

Provide the resulting `target/seed-cargo/release/zeo` and a separately built candidate. Use `.exe` binary paths on Windows. Choose a short, new output directory for each run. Initial hydration fetches the locked Std/Core assets, so it requires network access. Pass `--package-cache` pointing to a prior run's `packages/` directory to replay offline. Every lane receives a fresh copy of those package inputs and resolves the manifest with `--locked`, including during measurement.

```sh
mise run toolchain -- python benchmarks/compiler_differential.py --seed target/seed-cargo/release/zeo --seed-source-revision b5e698e39a356f5495461ce2b74c758d22140e81 --candidate /path/to/candidate/zeo --output target/diff
```

Omit `--candidate` to record the reference and a fresh reference repeat. Supplying a binary with the same digest produces a `seed-replay` report. `--seed-source-revision` records an optional operator declaration. The report separately records the measured SHA-256 of each supplied executable, and the raw evidence records `--build-info`. Source provenance and the absence of a fallback inside a candidate require independent evidence.

The verification manifests record hashes of the exact Lean semantic modules
each compiler uses. For a candidate packaged from canonical Git blobs, rebuild
the Rust seed at the pinned revision with the same LF module bytes. Verify the
extracted modules against their Git blobs before building. The historical
Windows seed embedded CRLF bytes. A comparison against that binary requires
the same verified CRLF semantic payload. The recorded hashes always reflect
the actual bytes used by each exporter.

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

### Windows strict replay

At `ac5fbe49b50b7c6fd0e8cd00dfed0aad17797c61`, the pinned Rust seed recorded
52 observations and the installed Zeo driver recorded 48. The unchanged
differential failed with 3 distinct candidate oracle failures and 10
comparison differences. The missing observations are the four executions
after the unsuccessful probe build.

- The small package builds and runs in all checked profiles and in explicit
  unchecked mode. Its generated C units differ across compilers.
- Shared negative diagnostics agree, including the retained owner and live
  region cases, UTF-8/CRLF locations, and the debug trap location.
- Test discovery, the verification foundation test run and the locked
  probe unit test agree. The locked probe's check, C emission and build
  stopped at the missing `core.map.heap` implementation at this checkpoint.
- Both export provenance checks pass. The proof metadata schemas and
  generated Lean files differ across compilers, with each compiler's repeat
  byte-identical.

At `5eed6f74a3672a11379b8024748a3db80b0f9167`, both compilers complete all 52
observations and satisfy every corpus oracle on Windows. The strict
comparison retains four artifact differences in generated C and
verification exports.

The canonical LF replay at `adbd406d7ed7d23a61a2dc0f4f17e8b6f520b8b4` completes
52 observations in each of the four lanes with zero oracle failures and
identical repeats. The compiled verification exports agree on their Lean
files and the report and manifest fields, with each producer's identity and
raw manifest digest checked independently. The strict report still fails on
the `probe-emit` and `valid-emit` C file inventories. The independent replay
of these outputs passes 12 compiles and 40 executions across MSVC and
clang-cl, including both producers' checked debug traps at `trap.zeo:2`.

The development driver copies text keys and supports Boolean, word and
integer keys through 64 bits. Stored values carry neither borrows nor
resource obligations. Read-only signatures accept generic and resource
value types. Owned-string keys, key wrappers, wide integer keys and storing
resource values still need qualification. A shared lookup permits other
shared reads while its result is live. For a named exclusive reference, the
development driver supports implicit mutable reborrowing at `get_mut`.
The pinned Rust seed requires an explicit reborrow or move in that case.

Focused Windows controls also exercised package source protection, native
assets, loose imports, and the installed language server's live diagnostic
overlays. Host, target, foreign-interface and editor coverage outside this
corpus follows the [self-hosting matrix](../docs/self-hosting.md#feature-matrix).

## Execute the retained C independently

On Windows x64, run the saved differential's two C outputs through an
installed MSVC-compatible compiler. Supply the installed candidate's
`share/zeo/source` directory for the runtime headers. The default replay
uses both MSVC and clang-cl.

```sh
mise run toolchain -- python benchmarks/replay_emitted_c.py --differential DIFFERENTIAL --payload-root PAYLOAD --out target/emitted-c
```

The replay checks each producer executable, its original and repeated emission
receipts, and the saved translation-unit and package inventories against the
strict report. Use a strict report with per-lane C inventory digests. Keep
both producers available at their recorded paths. The replay clears ambient
`CL` and `_CL_` switches before compiling the C with strict floating point.
It checks the valid package and the locked probe's fold, missing assembler,
missing source and unknown symbol outcomes. Separate argument-count and
environment controls exercise the locked runtime's process ABI on both
producer images. Each producer also emits the recorded debug trap twice
from the same archived bytes. Both C compilers must report division by zero
at the archived `trap.zeo:2` with exit status 101. The canonical LF Windows
replay at `b57d25d6` passed 12 C compilations and 40 executions. The execution
report retains compiler hashes, input hashes, exit codes, streams and
generated files. The strict comparison retains its four artifact differences.

## Measure self-build costs

Use the installed candidate for the revision being measured. Supply the Rust
seed from the reconstruction above and the hydrated package cache used by the
differential. Run from the repository root on the native build host with Python 3.12 or later.

```sh
mise run toolchain -- python benchmarks/self_build_cost.py --driver CANDIDATE --revision COMMIT --seed SEED --seed-source-revision b5e698e39a356f5495461ce2b74c758d22140e81 --package-cache PACKAGES --out target/self-build-cost --notes "Describe background load, disk and power conditions"
```

The runner reads the compiler source and lock directly from the specified Git
blobs, validates the full source inventory, archives those bytes and copies the
package inputs. It invokes separate compiler processes with the iteration profile, strict
floating point and runtime checks on. The clean build starts with an empty
Zeo cache. The warm build reuses that cache and publishes a fresh image at the
same path. The runner checks the input inventory and compiler identity, then
uses each image to build and execute a positive case and reject an invalid
source. Windows verification compares the exact set of clean native compiles
with the warm object hits. POSIX records an uncached repeat, with object-cache
counts and size marked unavailable. Use `--require-identical-images` when
the native linker settings control binary reproducibility. The strict
differential above qualifies parity.

Wall time covers the compiler process through image publication. Windows
reports the compiler process's peak working set. Linux reports `wait4`
maximum RSS, which can include waited-for descendants. Other POSIX systems
retain the peak RSS reported by the operating system. Missing peaks are
recorded as unavailable. Toolchain setup, archiving, package copying and image
verification are outside the timed builds. The report records image sizes and
digests, cache size, the output volume, native toolchain information, and a
separate Rust seed attempt on the same compiler source. A non-comparable seed
attempt requires exit status 1, an absent image, empty stdout and exactly one
JSON E0001 error at a location in the archived source for the 256-specialization
limit. Other seed failures stop the measurement command.

### Exploratory Windows x64 results

The compiler at `d757e556f1c0a45f5b553e1e4a6532ecbbc7b59b` rebuilt from its
archived sources with MSVC 19.52.37029. The host had an Intel Core
i7-11700K, NTFS and the Balanced power plan. A WSL smoke build overlapped
the start of the measurement. The archive also applied CRLF checkout
conversion to 127 of 248 source files. Use the blob-based runner above for
canonical inputs on the eventual parity candidate.

| Build | Wall time | Compiler peak working set | Executable bytes | Native compiles | Object hits |
| --- | ---: | ---: | ---: | ---: | ---: |
| Clean | 232.64 s | 159,027,200 B | 2,401,280 | 97 | 0 |
| Warm | 147.02 s | 159,223,808 B | 2,401,280 | 0 | 97 |

Both builds produced the same SHA-256 as the installed compiler,
`907c04f738e6fcbe4e3c3e2b97568657eade7eddd22020f3645882a38237e757`.
The cache contained 6,678,527 bytes. The pinned Rust seed rejected the same
archived sources at its 256-specialization limit and produced no executable.
The pair needs a repeat on the parity candidate under controlled load.

### Canonical Windows x64 results

The runner verified all 248 source files at
`ff86065611542acf49308e1c99a57d636c7176d5` against the Git blobs.
The native builds used MSVC 19.52.37029 on one NTFS volume with the Balanced
power plan. Ambient background load was not measured.

| Build | Wall time | Compiler peak working set | Executable bytes | Native compiles | Object hits |
| --- | ---: | ---: | ---: | ---: | ---: |
| Clean | 232.43 s | 159,531,008 B | 2,408,960 | 98 | 0 |
| Warm | 150.70 s | 159,522,816 B | 2,408,960 | 0 | 98 |

The warm build reused each of the 98 objects compiled by the clean build.
Both executable digests matched the installed input,
`316d67951e3f8efcfeaee69f9e66449959624f638b01addc1ce0ebea22d019eb`,
and both passed the execution and rejection smokes. The object cache occupied
6,676,631 bytes. The pinned seed again reported the 256-specialization limit
with no published executable.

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

## Compare the development checker

Use the package checker differential to replay a locked editable dependency,
including a second module with the same name and a same-named local function.
The runner checks original and relocated package copies, compares resolved
sources and calls with the seed, compares full diagnostics after argument and
dependency-body edits, and checks that build selection excludes tests and laws.

```sh
python benchmarks/package_check_differential.py --seed target/seed-cargo/release/zeo --driver target/resolver-clean/zeo-dev --compiler target/resolver-clean/compiler --out target/package-check-proof
```

The optional `--compiler` argument supplies the hydrated cache for
buffer views, typed storage, and allocator cleanup. Use
`zeo-dev check package.toml --target NAME --locked` to check the build selection.
For a single executable target, checked calls from its entry point establish
which bodies the executable requires. A required body must have a successful
check for its concrete arguments. Unsupported bodies outside this closure
remain visible in the inventory.

Run `zeo-dev types package.toml --partial --target NAME --locked` to collect
the declaration and method dispositions, native C import names, concrete
instantiations, checked calls and mapper targets, and reachable callable
identities. Source ranges use logical paths and source-local byte offsets.
The inventory retains declarations when expansion fails and uses the same
acceptance status and diagnostics as the ordinary package check.

The compiler closure replay uses the clean archive and the separately built
Rust binaries from the resolver recipe. It checks the compiler on a restricted
candidate PATH and repeats selection and checking after relocation. The
Rust seed's native check visits tests as well as production code. The runner
takes a separate build graph from a copy with the editable package's paired
test and law sources omitted and records exactly which sources differ.

```sh
python benchmarks/package_closure_proof.py --seed target/seed-cargo/release/zeo --seed-lsp target/seed-cargo/release/zeo-lsp --candidate target/resolver-clean/zeo-dev --compiler target/resolver-clean/compiler --revision "$(git rev-parse HEAD)" --out target/package-closure-proof
```

The replay retains the original checks, both graph selections, exact
diagnostics after argument and visibility mutations, per-instance call edges,
and binary digests. It traverses the seed's direct source closure and rebuilds
the concrete closure using declaration identities, explicit type and comptime
arguments, mapper arguments, and receiver types. Each reachable instance must
have a checked body or a checked boundary. A call without a target in the Rust
graph contributes source-site coverage when the candidate records it.

The replay also corrupts copies of the inventory and requires the comparison
to reject missing body, declaration, method, and import rows, duplicate
evidence, unsupported reachable instances, and altered substitutions, mapper
targets, and concrete dispatch targets.

Build the Rust seed and its language server from the
[pinned revision](#reconstruct-and-run). Hydrate the compiler's committed
package lock and build the native development driver from a clean candidate
archive as in [the resolver recipe](#compare-the-development-resolver).
Run from the repository root with a fresh evidence directory. Append `.exe`
to the executable paths on Windows.

```sh
mise run toolchain -- python benchmarks/type_check_differential.py --seed target/seed-cargo/release/zeo --lsp target/seed-cargo/release/zeo-lsp --driver target/resolver-clean/zeo-dev --compiler target/resolver-clean/compiler --out target/type-proof
```

The runner compares inferred local types and specialized signatures with Rust
LSP hovers, then compares selected function and interface targets by name and
source offset against the Rust call graph. Every expected typed row and checked
declaration in the accepted fixture must appear at its recorded source site.
Each selected signature must have a call row with the same site, name, target
and return type. This allows nested calls to share a start byte.
The Rust seed omits generic nominal
arguments from hover, so the fixture also checks the inferred type of the
specialized tuple field. The accepted source exercises records, variants and
explicit specialization, and runs as a native Rust-compiled executable. A
second accepted fixture checks the output type of an explicit integer
conversion in a package using the locked Core dependency.

Rejection fixtures compare complete structured Rust diagnostics, including
primary and related locations, snippets, notes, suggestions, and diagnostic
order. The comparison strips the known package root and normalizes separators
while preserving logical module paths. Designated abstract generic controls
also map the seed's opaque type name to the declared type parameter. The
controls cover malformed
declarations, scope collisions, oversized indices, immutable assignment,
interface validation, specialization, width errors, match-arm typing and
coverage, and recursive layouts. Adjacent controls check both concrete
implementation orders and their selected methods, recursive and finite
`Copy` layouts including cycles through unused type arguments, contextual and
explicit constructors, compound assignment, and completed or diverging
conditional and match branches. Associated and receiver lookup controls verify
eligible targets and signatures on local records, enums, and concrete
specializations. The controls include a field named for an interface and
implementations that spell a receiver type differently from the contract.
Additional controls compare concrete ambiguity and explicit qualification
against the seed's call graph and diagnostics. The Rust suite's qualified
receiver example also compares the interface declaration selected in the
abstract body and the seed's concrete implementation target, then runs the
seed-built executable. Aggregate cases cover storage restrictions at
instantiation, recursive layout precedence, and valid references. The abstract
template cases exercise nested applications in records and enum payloads,
unused arguments, bounds and storage ordering.
Unused array elements exercise `Copy`, pending Results and element layout.
Repeated interface bound controls compare diagnostic codes and related spans
in batch order across contracts, parameters and declarations. They map the
seed's generated required-method names to source names. Paired argument
controls exercise nested bounds before arity, malformed built-in shapes, and
argument restrictions and storage with competing errors. Generic body controls
compare bound-call diagnostics when an earlier statement has an ordinary type
error. They also check explicit specialization of those calls, written
lifetime arity, and the borrowed signatures of built-in `Eq` calls.
Additional controls cover synthesized Eq bounds on derived generics, the seed's
expansion gate, shape errors in written argument order, and explicit Eq calls
resolved before ordinary body inference. Other controls exercise declaration
ordering, the diagnostic batch limit, immutable slice indexing, numeric hints
and exact conversions, match pattern trivia, discarded match results, and
binding suggestions and display widths. The controls also cover Eq demands
from concrete and unused template instances, shared abstract expansion and
concrete reachability, ownership of derived Option payloads, and Copy bounds
on derived payload enums. They compare borrowed assignment ranges for named
and computed tuple projections, generic mutual layout cycles, and the
diagnostic batch order across functions, implementations, interface
requirements and default bodies.
Cases with inherited defaults compare method visibility in concrete and
abstract expansion. Specialization cases compare complete ordered diagnostic
batches, including repeated source ranges for distinct type arguments and
the shared cutoff. Projection and compound assignment cases compare inferred
token ranges and explicitly bounded expression ranges through grouping.
Semantic rejection controls pin the first Rust diagnostic and the batch
size, and require the development parser to accept the source before
comparing the full reports. This catches a fixture that starts failing
in parsing before it can exercise the intended check.
The rewrite controls compare rejected callees and bare specializations with
and without generic expansion, including template and default bodies, nested
call heads, tuple constructors and specialized inherent calls. They also check
entry validation, fallible inherent owner lookup, earlier implementation
conflicts and the order of expanded body errors. Expression controls exercise
tuple hint order, comparison dispatch for borrowed values and projections,
structural Eq bounds, and token ranges across grouped operands, annotated
locals, stores, returns and call arguments. Constructor controls distinguish
a syntax rewrite from ordinary arity checking, including nested bounds.
Owner lookup controls check the stop at the owner, file-private preference,
and the order of nested layout and name errors. The controls include hidden
declarations, locally declared sums, and typed-slice deferrals that still
check enclosing storage, abstract element types, and independent signature
annotations. They compare mutable and immutable slice diagnostics, template
lifetime lookup, and interface signatures containing deferred slices. The bare
mutable byte-slice controls cover reads, writes, moves, and calls. The locked
compiler witness extracts `write_utf8` and `continuation` from the lexer and
checks both the original and a non-byte store mutation. Static declaration controls compare duplicate initializer
diagnostics with and without expansion, including related spans. A shared-layout case checks repeated nominal subtrees.
Comparison cases check statics in conditional projection bases and local
bindings that shadow those statics. Rewrite cases check the written argument
count and qualified callee ranges through groups and trivia.
Static interface controls
compare dispatch targets and signatures for type qualification and explicit
specialization. Scope controls distinguish generic parameters from interface
names for local value bindings. Library inventory
checks exercise missing-entry files, including a type error inside a library
function. Ownership witnesses record seed rejections outside the development
type checker. Foreign and generic implementation declarations and their
dependent calls have explicit unsupported controls.

The pinned Rust seed checks the locked compiler package as a whole. The
development driver inspects each compiler source in `types --partial` mode
and the runner accounts for every top-level declaration. The per-file totals
are a coverage inventory. The runner also requires the previously checked
function and implementation declarations and an exact per-file multiset of
typed witnesses. Witness identities use the enclosing declarations and the
occurrences of source and target tokens within them. They preserve names,
types and multiplicity when earlier declarations move. Oracle tests remove,
duplicate, replace and add rows. When a deliberate checker change alters the
output, compare the new parse and type receipts with the previous locked
run. Review every added, removed or modified witness before updating
`fixtures/type-check/corpus-coverage.json`.

The loose inventory reads the actual source files. In `checker/model.zeo`,
`FlowEntry` and `Row` depend on the imported `lexer.Span` through
`PackageEvidence` and `Problem`. A separate probe copies the exact `Span`
declaration from `lexer/scanner.zeo` into an isolated copy of the model and
binds its `lexer.Span` uses to that local declaration. Its exact witness
multiset combines the loose model inventory and
`fixtures/type-check/model-span-coverage.json`, including all 18 previously
required `FlowEntry` and `Row` rows. An isolated `Row.target` mutation from
`usize` to `u64` must fail that comparison at the changed witness. The probe
sources, command receipts, and rejection are retained under `model-span/`
and `commands/` in the evidence directory.

The runner mutates `argument_message`, `Exit.status`, the resolver's `length` and
`fragment`, and the checker's `resolves_storage` and `decimal_digit` in isolated
locked copies. These mutations compare original, valid, and invalid forms
against the seed and include invalid `core.mem.len` sources and arities. The compiler match controls include empty blocks, exhausted fallbacks,
a fallback after a guarded arm, and nested conditionals with matching branches,
disagreeing branches, a void initializer, and all-diverging initializers
with explicit void and nonvoid types. Returning match arms exercise
unreachable tails and their integer literal widths. The report separates these verified declarations
from the inventory.
The locked closure replay separately checks package-wide type resolution
across imported modules.

### Remaining checker and lowering cases outside the compiler closure

The [index fixtures](fixtures/type-check/index-residuals/) are standalone
reproductions. The ownership differential runs `transfer-order.zeo` and
`temporary-place.zeo` against the pinned seed, strict `check`, and
`types --partial`. The first reports E0302 at bytes 27–28 for the missing
transfer of `x`, with its declaration at bytes 5–6 as a related range. The
second reports E0302 at bytes 40–41 for the index of a temporary projection.
Ranges use zero-based byte offsets with exclusive ends.

In `returning-arm.zeo`, the seed accepts a return inside a match used in an
arithmetic index. The development checker reports E0302 at bytes 61–62 for
the enclosing addition. The fixture remains outside the passing differential.

The slice diagnostic fixtures compare strict checking and the partial inventory
with the pinned seed. They include nested template layouts, interface and
implementation signature order, and related parameter ranges. Explicit
element types remain deferred, including a valid `Slice<'a,u8>` parameter.

| Reproduction | Pinned seed | Development compiler |
| --- | --- | --- |
| `fn f(x:Slice<'bad,u8>)->void{}` | `E0302` at the lifetime apostrophe | Strict `EDEV` at the slice type and a deferred declaration in the inventory |
| `fn f(x:Slice<u8>)->u8{return 0;}fn g()->u8{return f(1);}` | `E0301` at the argument, with the parameter as the related range | The typed parameter prevents checking the call in strict and partial modes |
| `interface I{fn a(x:u8,x:u8)->void{}}` | Reports the duplicate signature parameter and a duplicate body binding | Reports the parameter error. Inheriting that default in `struct S(u8);impl I for S{}` repeats the signature error in the seed only |
| `interface I{fn a(x:u8,x:u8)->void;}struct S(u8);impl I for S{fn a(x:u8,x:u8)->void{}}` | Reports the implementation parameter first and then the requirement parameter | Reports the requirement parameter. The same gap applies when both signatures use `Slice<u8>` for the first parameter |
| `interface I{fn a(x:u8,x:u8)->void;fn b(x:u8,x:u8)->void;}` | Reports both duplicate parameter sites | Reports the first duplicate |
| `interface I{fn a(x:Slice<'bad,u8>,x:u8)->void;}` | Reports the undeclared lifetime before binding parameters | Reports the duplicate parameter first |
| `fn g()->void{(Slice).foo();}` | `E0201` names `Slice.foo` and begins at the receiver name | `E0201` includes the receiver parentheses in the spelling and starts at the opening parenthesis |
| `fn g()->void{Slice::<u8>.foo();}` | `E0302` at the method name, where the receiver needs a known type | `E0001` at `Slice` for specialization without a direct function call |
| A package imports `dep` as `SliceMut` and calls the missing `SliceMut.foo()`. The dependency exports only `pub fn keep()->void{}` | `E0201` at `SliceMut.foo` | `E9000` from import resolution, with no primary span. Using `dep.foo()` or a different alias produces the same resolver gap |
| A package exposes `pub struct Item{n:i32,}` and `pub struct Wrap{pub item:Item,}`. Across modules, read `(x.item).n`, `((x).item).n`, `((x.item)).n`, or `x . item.n` on a `Wrap` | `E0302` with the declaration of `n` as the related range. The primary starts at the grouped base or its leading name | The same code and related range. The grouped variants highlight `n`, while the spaced path highlights the full projection |
| `fn f(x:i32)->void{x[0]=1;}` | `E0302` says indexing requires an array | `E0302` reports the immutable parameter first. A shared reference reports shared mutation first |
| `fn f(a:[u8;1])->u8{return a[(comptime if true {return 0;} else {0}) + 0];}` | Accepts the returning branch inside the arithmetic index | Rejects the addition with `E0302` because the operand is not an integer. A `Slice` receiver has the same checking gap |
| A module calls `dep.id::<bool>(true)` after removing `pub` from `id<T>` | `E0001` at the generic callee | `E0203` at the same span, with the hidden function as a related range |
| The same `id<T>` returns `true` directly | `E0301` names the opaque type used for `T` | `E0301` names `T` at the same source range |
| A loose file calls `id::<i32>(&x)` for `fn id<T>(x:&T)->&T{return x;}` or `g::<comptime 0>()` for `fn g<comptime N:usize>()->i32{return [0][N];}` | Accepts both calls | The standalone checker accepts both calls. Checked lowering rejects both, although package lowering supports concrete instances |
| A package declares `struct Widget{n:i32,}` and uses it solely in `number::<Widget>()`, with `fn number<T>()->i32{return 0;}` | Accepts the call | The checked output records the concrete call and omits the type-argument-only layout |

Append `fn main()->i32{return 0;}` to the loose diagnostic examples. For
the reference-returning loose file, use
`fn main()->i32{const x=7;return *id::<i32>(&x);}` as the caller.
For the comptime example use `fn main()->i32{return g::<comptime 0>();}`.

A selected comptime index branch can return from its enclosing function.
Both checkers accept the branch in
`fn main()->i32{return [1][comptime if true {return 0;} else {0}];}`.
The development compiler runs the selected return. The pinned seed emits invalid
C for this case, so native output cannot be compared for that fixture.

The seed's generic specialization ceiling prevents using the current compiler
source as a full package diagnostic oracle. Revision `6c4e2ad` with paired
test and law sources omitted fits that ceiling and reproduces the four ordered
diagnostics after removing `pub` from `lexer.decode`. Intrinsic call sites
for which the seed graph gives no direct target still lack an independent
signature comparison. Removing the `core.storage.grow` signature while retaining
its checked call illustrates that limitation.

## Compare checked bodies

Use the pinned seed archive and release profile from the reference build above.
Install the observer in that archive so it can read the final Rust
`check::Program` without adding a command to either compiler. The following
commands use a POSIX shell. Add `.exe` to executable paths on Windows.

```sh
cp benchmarks/checked_ir_oracle.rs target/seed-src/src/
patch -d target/seed-src -p1 < benchmarks/checked_ir_oracle.patch
printf '\npub mod checked_ir_oracle;\n' >> target/seed-src/src/lib.rs
printf 'fn main() -> Result<(), Box<dyn std::error::Error>> { zeo::checked_ir_oracle::main() }\n' > target/seed-src/src/bin/checked-ir-oracle.rs
mise exec -- cargo build --release --locked --bin checked-ir-oracle --manifest-path target/seed-src/Cargo.toml --target-dir target/seed-cargo
python benchmarks/checked_ir_differential.py --oracle target/seed-cargo/release/checked-ir-oracle --candidate target/resolver-clean/zeo-dev --compiler target/resolver-clean/compiler --out target/checked-ir-proof
```

`--compiler` qualifies the full locked executable closure of `zeo-dev` in
addition to the standalone and package fixtures. The input is the real
compiler source tree from the candidate build with its locked dependencies.
The report retains both programs, normalized records for each comparison,
and diagnostics for required rejections. The runner exits nonzero on any
required rejection or mismatch. Choose a new output directory for each run.

The observer records concrete type and value substitutions at the seed's
generic expansion site and joins them to the final program by symbol. It
also records explicit moves and ownership discharge at semantic checking
sites and obtains declaration extents from the Rust parser. The replay
compares typed call targets and operands, evaluation order, match fallthrough,
record representation and qualifiers, check sites, and normal and error
cleanup. The locked run includes separate heap, slice, numeric, typed vector,
and ownership witnesses. The candidate runs with an empty `PATH`.

Required corruption controls include a synthesized equality call retargeted
to a different enum, an omitted explicit move, retyped transfers, flipped
statement match fallthrough, changed record qualifiers, a declaration
extended into another function, and a nonterminal match arm tail. The proof
also retains controls for check sites, specializations, and cleanup edges.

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


## Compare ownership and cleanup

Use the same pinned CLI and locked development driver as the
[type differential](#compare-the-development-checker). Add `--ownership-only`
to run the ownership differential by itself. The full differential also
runs these controls and checks the compiler corpus inventory.

The runner compares strict checks and partial inventories against the seed.
Negative fixtures compare complete structured diagnostics, including related
locations, for initialization joins, moves, loan conflicts, escaped references,
double cleanup, early returns, and failed `try` expressions. Positive fixtures
check that their declarations are reported as checked. Native controls use the
Rust seed to execute a nested defer/errdefer ordering witness and distinguish
a division trap in the function body from a trap in its deferred cleanup.
The caller checks the cleanup trace after explicit and propagated errors.
Removing the trace store must make the native control fail. Projected-field
controls use the move sites in the compiler's release functions and parser
exit paths to generate standalone positive and negative witnesses. These
witnesses cover the flow operations pending package-wide resolution of their
vector and buffer types. Text loop controls preserve the initializer and
assignment from import spelling, lock identifiers, and both name-suggestion
paths. Adjacent controls check that aliases and calls through mutable loop
feedback still defer. Back-edge controls compare lifetime diagnostics for
early reads, including uses through aliases, calls, and `try`. Positive controls
exercise compatible origins, reassignment before the read, and break-only exits.

The [ownership controls](fixtures/type-check/ownership-controls.json) also
cover zero, single and repeated resource elements, the common-lifetime rule
for written compound types, an error mapper that swaps borrowed fields,
propagation through `try`, and a shared borrow of a byte-slice element. Cleanup
controls keep a later outer read live during an inner `defer`, including when
the cleanup transfers ownership. They exercise a conflicting `errdefer` on
the error exit and the corresponding successful exit. Diagnostic controls
compare full field and index ranges, undeclared lifetime names and loop
control inside a top-level `while` condition.

Cleanup outcome checking uses the resolved `Option` or `Result`
constructor. A returned field or ordinary call can produce either outcome.
Cleanup liveness includes reads following the enclosing conditional and
excludes reads confined to its sibling arm. Repetition checks diagnose the
operand's transfer and storage errors before rejecting duplication of an
owner or a nested exclusive view. The controls also cover a byte index
projected from a temporary `SliceMut` call, a byte literal, an invalid
temporary preceded by a missing transfer in a nested block, lifetimes
declared by an enclosing `impl`, and elided `Buffer` lifetimes.

Nested-loop controls keep a loan live across iterations of any enclosing
loop that reuses its binding. The same checks apply to conflicting reads,
compound writes, reborrows, and deferred writes. A loan recreated inside
the loop and disjoint conditional arms without a shared back edge retain
their passing controls. The repetition witnesses also cover unreachable
repetition, type disagreements after a repeated value, and explicit
transfers of tuples containing exclusive views. The checker preserves
earlier transfer diagnostics before invalid index places in conditional
and loop bodies and before later local lifetime errors. A byte index moved
from a temporary shared slice and builtin-named lifetime cases with generic
type parameters are covered separately.

Loops that run inside a cleanup participate in the same reuse check.
A direct unconditional break or return ends that loop path. A runtime
conditional preserves the incoming continuation even when both arms exit,
as in the pinned seed. An unlabelled transfer in the body of a nested loop
belongs to that loop. Transfers in loop headers and labelled transfers
remain visible when checking the enclosing loop. Tuple controls transfer resource
owners one field at a time, preserve reads through an untouched sibling,
and reject reads through the moved field. Signature controls distinguish
generic parameters named like builtin memory types from visible structs
and enums with the same names. Diagnostic replay also enters initializers
and deferred blocks, and checks grouped repetitions before reporting a
type disagreement. In unfinished array, tuple, repetition, and binary
expressions, it replays the typed operands in evaluation order and enters
the checked prefix of the operand containing the error.

### Remaining ownership limits outside the compiler closure

These cases remain outside the parity claim. The pinned seed and both
development modes can be replayed using the commands above. Append
`fn main()->i32{return 0;}` to standalone examples.

| Reproduction | Pinned seed | Development compiler |
| --- | --- | --- |
| `resource struct R(i32); fn f(r:R,b:bool)->R{if b{return move r;}else{return move r;}return move r;}` | E0302 for the unreachable use of the moved value | Both modes accept the move after the terminating conditional |
| `fn f(b:bool)->void{var x:i32;if b{x=1;}x+=1;}` | Accepts. An ordinary read after the compound assignment produces E0302 at that read | E0302 at the compound assignment. The checker requires definite initialization before the implicit read |
| `fn f()->i32{var x=0;var a=&x;x=1;a=&x;return *a;}` | Accepts. Rebinding to another local also accepts | Both modes report a live borrow at the write |
| `fn f(b:bool,c:bool)->i32{var x=0;const r=&x;if b{x=1;if c{return 2;}else{return 1;}}return *r;}` | E0302 at the write | Both modes accept the terminating arm. A fallthrough arm still reports the conflict |
| `fn f()->i32{var buf=[0,1];const a=&mut buf[0];const b=&mut buf[1];return *a+*b;}` | Accepts the two disjoint constant indices | Both modes report a live borrow at the second access |
| `fn f(b:bool)->i32{var x=0;var y=1;var next=&x;while b{_=*next;next=&y;}return *next;}` | Accepts the loop feedback in this example | Strict EDEV and a deferred function in the partial inventory. An immutable alias of `next` in the loop body has the same deferral |
| `fn make()->i32{return 1;}fn read(x:&i32)->i32{return *x;}fn f()->i32{return read(&make());}` | E0302 at the call's opening parenthesis | E0302 at the callee name |
| `use std; resource struct R(i32); fn close(r:R)->void{unsafe{std.ownership.assume_released(move r);}} fn f(r:R)->Result<i32,i32>{const p=&r;errdefer{_=(*p).0;}defer{defer close(move r);}return Result.Ok(0);}` | Accepts the successful exit | Both modes report a borrow conflict in the nested cleanup |
| `fn f(s:Slice,i:usize)->u8{return s[move [[i]][0][0]];}` | E0302 at the outer temporary index, bytes 48 to 49 | Both modes report E0302 at the inner temporary index, bytes 45 to 46 |
| `fn g(x:[SliceMut;3])->void{} fn f(x:SliceMut)->void{g([move x;2]);}` | E0302 for resource repetition | Both modes report the argument type disagreement, E0301 |
| `fn f(x:((SliceMut,i32),i32))->i32{const a=move x.0.0;return x.0.1;}` | Accepts a move from inside the nested tuple | Strict EDEV and a deferred function in the partial inventory |
| `fn f<'a,UninitBuffer>(p:(UninitBuffer,Text<'a>))->(UninitBuffer,Text<'a>){return move p;}` | E0302 because the compound type has different lifetimes | Both modes accept |
| `fn g(y:u8)->u8{return y;} fn f(x:SliceMut,b:bool)->void{const y=g(if b{const a=x;const t:Text<'b> ="s";0}else{0});}` | E0302 for the earlier missing transfer of `x` | Both modes report the undeclared local lifetime inside the call argument |
| `fn g(y:u8)->u8{return y;} fn f(x:SliceMut,b:bool,i:usize)->void{const y=g(if b{const a=x;a[move [i][0]]}else{0});}` | E0302 for the earlier missing transfer of `x` | Both modes report the invalid temporary place inside the call argument |
| `fn f()->void{var x=1;const r=&x;'outer: for i in 0..2{_=*r;for k in 0..2{x=2;continue 'outer;}break;}}` | E0302 for the live borrow at the write | Strict EDEV and a deferred function in the partial inventory |

The common-lifetime check covers written lifetime arguments and elided
references and byte/text views. Full signature and lifetime inference parity
for nominal types, general call and slice conflict anchors, and mutable loop
feedback remain open. Checked-body parity for off-closure mutable reference
forwarding and reference-valued results, derived equality reborrows, and
normalization of Rust Fixed allocator operations also remain open.

### Replay off-closure checked bodies

Use the [Rust observer build](#compare-checked-bodies). Save this standalone
source as `transfer-and-equality.zeo`.

```zeo
derive(Eq) enum Digit { One, Two }

fn equal(left: &Digit, right: &Digit) -> bool {
    return *left == *right;
}

fn add(value: &mut i32) -> &mut i32 {
    *value += 1;
    return move value;
}

fn main() -> i32 {
    var x = 1;
    const access = &mut x;
    const next = add(move access);
    const one = Digit.One;
    if equal(&one, &one) {
        return *next - 2;
    }
    return 1;
}
```

```sh
target/seed-cargo/release/checked-ir-oracle transfer-and-equality.zeo > transfer-and-equality.seed.json
target/resolver-clean/zeo-dev checked transfer-and-equality.zeo > transfer-and-equality.candidate.txt
```

Inspect the argument to `add`, the returned reference and the next
dereference, and the reborrows feeding derived equality. The development
output currently reports the explicit `move access` argument as a
`reborrow` node. Giving both compilers an accepted source leaves the
operation-level comparison visible.

To replay the intrinsic cases, use the hydrated compiler manifest and lock
from the [type differential](#compare-the-development-checker) in a scratch
package. Replace its `src/driver/main.zeo` with one function below plus
`use core;` and `fn main()->i32{return 0;}`. Compare the seed's
`check package.toml --target zeo-dev --locked --diagnostic-format=json` and
the development compiler's same command, using the hydrated package cache.
The seed reports E0302 for implicit forwarding in each example, and the
development checker accepts each one. Replacing the argument `input` with
`&mut *input` passes in both compilers.

```zeo
fn from_array(input: &mut [u8; 1]) -> void {
    _ = core.mem.slice_mut_from_array(input);
}

fn from_buffer(input: &mut Buffer) -> void {
    _ = core.mem.slice_mut(input);
}

fn from_slice(input: &mut SliceMut) -> void {
    _ = core.mem.slice_as_mut(input);
}
```

For the Fixed allocator case, use
[the allocation fixture](fixtures/c-emission/allocate.zeo) as the package
entry and invoke the Rust observer with `package.toml zeo-dev` and the
development compiler with `checked package.toml --target zeo-dev --locked`.
Compare the fixed allocator creation, attempted allocation and consuming
cleanup in the raw outputs. The normalized checked-body differential covers
heap allocator operations.

## Compare the development comptime checker

Use the [pinned Rust seed](#reconstruct-and-run) and the
[clean locked development driver build](#compare-the-development-resolver).
Pass the verified SHA-256 digest of the seed executable. On Windows, append
`.exe` to the executable paths. Run from the repository root with a fresh
output directory.

```sh
mise run toolchain -- python benchmarks/comptime_differential.py --seed target/seed-cargo/release/zeo --seed-sha256 SEED_SHA256 --driver target/resolver-clean/zeo-dev --compiler target/resolver-clean/compiler --out target/comptime-proof
```

The driver accepts loose source files. `zeo-dev types FILE.zeo --folds`
emits a tab-separated kind, source byte offset, type and value for each
folded scalar declaration and `comptime.eval` site. It accepts
`--native-target ARCH-OS`, `--platform PLATFORM`, `--target-pointer-bits N`
and declared `--comptime-input NAME=FILE` values. The scalar evaluator
accepts `--comptime-steps N`, `--comptime-memory N` (bytes) and
`--comptime-ms N`. The checker enforces compile-time arithmetic requirements
under both `--runtime-checks on` and `--runtime-checks off`.

The differential runs seed executables to observe accepted folded values in
debug, iteration and shipping profiles. It compares complete structured
diagnostics for signed and unsigned limits, competing declaration failures,
missing inputs and exhausted evaluation budgets. Target controls select
Windows and Linux branches and 32- and 64-bit WebAssembly widths. The
runner changes a declared input in place, rebuilds the same output path
and checks native exit statuses of 9, 12 and 9. A saved stale executable
serves as a negative control. Fold comparisons include each source byte
offset so swapped values fail even when their types match. The locked
platform controls check the constructor sites selected by `host_target`. Resolver
controls extract the actual digest constants and static arrays, then
exercise the same five-element specialization used at the resolver call.
Locked fixtures also check the digest's wrapping and shift operations and
select both branches using the predicates from the directory and Windows
source modules. The full [resolver differential](#compare-the-development-resolver) and
locked package tests exercise the development driver's native source and
directory paths. Each run retains input bytes, command arguments, output
streams and executable digests.

### Compile-time evaluation outside the locked compiler closure

Run the qualification matrix with the same pinned seed, development driver, and
hydrated package cache. Choose an output directory that does not exist yet.

~~~sh
mise run toolchain -- node benchmarks/comptime_qualification.mjs SEED DRIVER target/comptime-qualification SEED_SHA256 PACKAGE_CACHE
~~~

The matrix retains Zeo sources, input files, command arguments, exit statuses,
output streams, and native executables. It compares folded scalar values and
complete ordered diagnostics. Native runs cover both boolean specializations,
selected branches, and wrapping arithmetic. Both compilers emit C for locked
packages that use `eval(true)` in type and boolean value specializations.
For these two cases the matrix compares the exit status of a loose-source
seed build with that of a locked-package development build.
Separate scalar and repeated-array
budget probes check the step boundary, cumulative allocation charge, and the
one-million-element repeat cap. Seed executables supply the reference values
for evaluator cases that the development driver exposes through fold records.

The matrix records these development driver differences explicitly.

| Witness | Pinned Rust seed | Development driver |
| --- | --- | --- |
| Missing declared input, including a repeated name with a missing second file | Reports the name and host OS error | Reports that the declared input could not be read |
| Missing source and missing declared input | Reports the missing input first | Reports the missing source first |
| Loose source selected with `--platform wasm32-wasip3` | Requires a manifest target with a pinned WIT world | Allows loose target-property queries during checking |

The following evaluator and lowering differences remain outside the matrix.

| Witness | Pinned Rust seed | Development driver |
| --- | --- | --- |
| Boolean specialization parameter `B` used in `eval(B)` or `B && eval(true)` | Selects the branch using the supplied parameter | Rejects the condition with E0302 |
| Scalar static initialized with `comptime if true { 1 } else { 2 }` at a three-step budget | Accepts the initializer | Exhausts the step budget while evaluating the conditional and its selected block |
| Static array initializer selected by `comptime if` | Folds the selected branch into static data | Rejects the initializer during static folding |
| `comptime.eval(intrinsic.num.wrapping_shl(1, 1) == 2)` as a condition | Rejects the condition as requiring a compile-time boolean | Folds the operation and selects the true branch |
| Function returns a `comptime.eval` expression directly during checked C emission | Emits the folded return value | Reports unsupported checked lowering |

The locked compiler build uses a hosted package target and its pinned
dependencies. These witnesses use separate sources outside its closure.

## Compare native C emission

Build the development driver through the
[bootstrap chain](../docs/self-hosting.md#reproduce-the-build-orchestration-gate)
and hydrate the package cache from the compiler's committed lock. Use the
pinned Rust seed independently as the reference for the fixtures. Run from
the repository root with fresh output directories. Pass `--package-cache`
to reuse a hydrated cache outside `compiler/.zeo-packages`.

```powershell
mise run toolchain -- python benchmarks/c_emission_differential.py --seed target/seed-cargo/release/zeo.exe --candidate target/zeo-dev.exe --cc cl --cc clang-cl --out target/c-emission-proof
New-Item -ItemType Directory target/compiler-c
target/zeo-dev.exe emit-c compiler/package.toml target/compiler-c --profile iteration --runtime-checks on --target zeo-dev --locked
```

On macOS Arm64, link the emitted compiler with Apple Clang and the
platform's locked native inputs. Provide that executable as `--candidate`
and pass `--cc clang` to run the fixture differential.

The differential compares exact exit status and output against the seed for
arithmetic, branches, cleanup, heap storage, C ABI round trips and traps.
It compiles each case with the selected C drivers and compares a second
emission byte for byte. An alignment corruption control removes the emitted
alignment specifier and requires the generated C assertion to fail.
The returning-array witness exits before evaluating any of its out-of-bounds
elements. Checked overflow traps in debug and iteration profiles. Debug
includes the source location. The valid indexing and arithmetic fixtures
check preprocessed guard selection. Wide array indices cover an in-range
low word, an out-of-range low word, and a nonzero high word paired with an
in-range low word. The valid wide index, empty record storage, and C call
operand fixtures run in debug, iteration, and shipping with checks enabled
and disabled. The C call fixture verifies full divergence, partial
divergence, left-to-right operand evaluation, argument positions and cleanup.
The nested operand fixture exercises both exits in conditions, assignments,
binary expressions, short-circuit expressions, and array and slice indexing.
Its trace checks evaluation order, skipped operands and exactly-once cleanup.
A partial divergence case carries a real value through the continuing path.
A divergent call operand in a nested while condition also checks that a break
exits the enclosing loop. The loop condition jump fixture compares break and
continue against the seed for both counted and while parents, with a trace
that records condition, loop-body, and function cleanup order.
The runner records the pinned seed's missing-temporary failure and checks the
candidate against the fixture's expected exit status and output. In checked
debug builds it also replaces one emitted return operand with an undeclared
temporary and requires each C driver to diagnose that operand.
Both compilers require `usize` for byte-slice indexes. The runner compares
the ordered JSON diagnostics from the seed, strict development checking and
the partial type inventory for both `u128` slice fixtures. It verifies that
C emission rejects each input before publication in every profile and
runtime-check mode. The same publication check covers an out-of-bounds
comptime array index in a short-circuited operand. The native controls execute
an accepted byte-slice read and a compound array index under those settings.
A match-index fixture executes both expression and block arms, including a
nested match. A byte-slice fixture checks the complete match range and
requires rejection before C publication. A
nested defer fixture checks cleanup order through its final stored value. The typed local
initializer fixture checks that both return branches run cleanup exactly
once. The pinned seed emits an empty C initializer for that fixture, so the
runner records the seed build failure and checks the candidate against the
fixture's expected result. Explicit wrapping, checked and
saturating arithmetic retain their results in both runtime-check modes.
Invalid subslice, copy, allocation and vector-end operations trap in both
modes. See [ADR 0035](../docs/adr/0035-explicit-unchecked-builds.md) for the
preconditions of unchecked execution.

The emitter defaults to strict floating-point mode and records
`--float-mode strict|fast` in the C header. The locked compiler replay uses
the default strict mode. The integer numeric fixture matches the seed
in both modes with runtime checks enabled and disabled. A floating-point
fixture compares native execution in both modes with runtime checks enabled
and disabled. It covers typed arithmetic, compound assignment, comparisons,
and decimal literals near rounding midpoints. A strict-only fixture checks
signed zero, NaN comparisons, subnormals, and separate rounding of multiply
and subtract. Additional strict fixtures bound the generated C for nested
zero static arrays, check negative zero after static initialization, and
exercise signed zero and NaN in derived record and variant equality. A C
fixture changes the rounding direction across import and export boundaries.
Removing either reset changes the program's exit status. The negative
compilation test requires a policy diagnostic for `/fp:fast` on Windows
and for fast mode with `-ffinite-math-only` on Unix. The ordinary Unix
fast configuration allows nonfinite values and can pass this guard.
Both drivers reject invalid float modes before emitting C.

The checked IR differential (`checked_ir_differential.py`) does not
normalize float literal payloads. The native C differential qualifies the
floating-point execution cases.

Compile every `zeo_*.c` in the output directory as C11 or later. Add
`compiler/src/native` and `src/codegen/runtime` to the include path.
`zeo_program.h` includes the bootstrap runtime header, which in turn uses
the shared integer, memory and UTF-8 runtime sources. Floating-point
programs also use the shared float runtime. Apply the
[floating-point C compiler and linker options](../docs/language-tour.md#floating-point-arithmetic)
for the selected mode. Link the resulting objects with the package's C
sources and platform link inputs. For the
compiler these inputs come from the compiler, Core and Std manifests,
including the hosted Std libuv asset for the selected host. The development
command has no native toolchain or linker dependency.

Run the Windows x64 closure replay from a committed revision. Provide the
verified digest of the pinned seed and the hydrated locked package cache.

```powershell
mise run toolchain -- python benchmarks/c_emission_replay.py --revision HEAD --seed target/seed-cargo/release/zeo.exe --seed-sha256 SEED_SHA256 --package-cache compiler/.zeo-packages --cc cl --cc clang-cl --out target/c-emission-replay
```

The runner extracts the same Git archive for the seed-built driver and
each linked compiler. It compiles every emitted unit plus the manifest's
native sources, links the platform assets, and then invokes each linked
compiler with an empty `PATH`. The linked compiler regenerates the complete
closure with the same checked iteration options and emits the returning-array
witness. The runner compiles and executes that witness. `replay.json` contains
the archive, executable, lock, package and artifact digests. The stage
directories retain the exact invocation and result for every command.
Binary digests identify the observed builds. Native link reproducibility
requires separate controls.
