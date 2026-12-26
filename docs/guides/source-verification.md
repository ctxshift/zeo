# Check Zeo source laws with Lean

Zeo can export checked functions and their callees to Lean, then check proofs
of inline and paired laws, external laws, or function contracts. See the
[verification contract](../reference/source-verification.md) for the checked
subset and compiler-specific coverage. The shipped
[occupancy example](../../examples/verified-occupancy/src/app/occupancy.zeo)
records one arrival in an unsigned 8-bit occupancy counter. When the
counter is below 255, the function must finish successfully and increase it
by exactly one. The proof covers every input satisfying that precondition.

## Verify with the installed compiler

The self-hosted installation includes the Lean semantic sources. Use
`zeo-dev verify export` to generate obligations with a restricted PATH that
contains neither Python nor Lean. For `zeo-dev verify suggest` and
`zeo-dev verify check`, pass `--lean PATH` to the Lean 4.24.0 distribution's
`bin/lean` executable (`bin/lean.exe` on Windows). The verifier also accepts
that distribution on PATH. Ordinary builds and runs work with Lean off PATH.

For a development binary built directly from a checkout, set
`ZEO_VERIFY_SEMANTICS` to the checkout's `verification/lean` directory.

## Build and run the example

From the root of a Zeo source checkout with [mise, Rust and a native C
toolchain](../development/contributing.md), build the Rust reference from the same revision as the
example. These commands use the default Cargo output directory.

```sh
mise trust
mise install rust node
mise run build:release
```

Put the resulting Zeo compiler first on `PATH`. Use
`export PATH="$PWD/target/release:$PATH"` in a POSIX shell or
`$env:PATH = "$PWD/target/release;$env:PATH"` in PowerShell. With
`CARGO_TARGET_DIR` set, use that directory's `release` subdirectory instead.
Run the program and the package's named boundary test from the repository root.
Both commands work before installing Lean.

```sh
mise run toolchain -- zeo run examples/verified-occupancy/package.toml
mise run toolchain -- zeo test examples/verified-occupancy/package.toml
```

The program returns exit 0 after checking arrivals at occupancies 0 and 254.
The test runner reports one passing test. These runs exercise selected inputs
through the native toolchain.

## Export, supply a proof, and check it

Run the following commands separately from the repository root. The package
manifest runs the demo and its tests. The proof commands select the standalone
source file, so `occupancy.zeo` is its logical source identity in the
[law file](../../examples/verified-occupancy/laws.toml).

1. **Export.** Zeo resolves and checks the source, then translates the named
   function and its reachable calls and value types. Export writes
   `Model.lean`, `Obligations.lean`, `manifest.json`, and `report.json`.
   Exit 0 and report state `exported` mean the files are ready to inspect.
   This step works without Lean.

   ```sh
   zeo verify export examples/verified-occupancy/src/app/occupancy.zeo --laws examples/verified-occupancy/laws.toml -o target/occupancy-export
   ```

2. **Supply proof terms.** Export gives you the function and proposition to
   work with. You construct the proof in Lean and can use tactics to fill in
   steps. The example's handwritten [property proof](../../examples/verified-occupancy/proofs/law-arrival.lean)
   takes an arbitrary `occupied` and the precondition, then uses `omega` to
   show that the mathematical sum fits in `u8`. It proposes the encoded sum as
   the result, unfolds the generated function to prove that checked addition
   returns it successfully, and uses the library's encoding lemma to prove the
   postcondition. Read the generated names in `Model.lean` and
   `Obligations.lean` when constructing or updating a proof. A separate
   [witness](../../examples/verified-occupancy/proofs/law-arrival.witness.lean)
   supplies the input 0 and proves it satisfies the precondition.

3. **Check.** Install Lean 4.24.0 with the repository command. It verifies the
   host archive against the [release checksums](../../scripts/self-hosted-release/lean.json)
   and verifies the installed Lean version and commit. It also checks that
   Lake reports the same pinned Lean version. The Zeo semantic library is
   embedded in the compiler from the checkout you built. The Lake
   package has no external dependencies. See the
   [semantic library README](../../verification/lean/README.md) for maintainer checks.

   ```sh
   mise run lean:setup
   mise run lean:doctor
   node scripts/dev.ts lean exec -- zeo verify check examples/verified-occupancy/src/app/occupancy.zeo --laws examples/verified-occupancy/laws.toml --proofs examples/verified-occupancy/proofs -o target/occupancy-verified
   ```

   The checker regenerates the model from current inputs, elaborates each
   property proof and precondition witness, and audits the Lean environment.
   Expect exit 0, a `verified:` summary, and `state: "verified"` in
   `target/occupancy-verified/report.json`.

The following examples show the Zeo commands directly. If you use the
managed installation, prefix commands that check or suggest proofs with
`node scripts/dev.ts lean exec --`, or add the directory printed by
`node scripts/dev.ts lean bin` to your shell's PATH.

## Check inline laws

Declare a named property in the same source file as its implementation.
For example, the [safe average fixture](../../verification/lean/tests/inline-laws/input.zeo)
checks symmetry across all `u32` pairs and identity when the arguments are equal.

```zeo
law average_symmetry(left: u32, right: u32) ensures(average(left, right) == average(right, left));

law average_identity(left: u32, right: u32) requires(left == right) ensures(average(left, right) == left);
```

The verifier quantifies over the typed parameters. The optional `requires`
must evaluate successfully on every input. An omitted `requires` admits every
input. For each admitted input, `ensures` must successfully evaluate to `true`.
Arithmetic, argument evaluation, and short circuiting follow the checked Zeo
model. A failure in either predicate makes the corresponding obligation fail.
Every law also needs a witness that its domain admits an input.

Both predicates resolve names and calls in the declaring file, including
same-file `private` functions and normal imports. The verifier checks the
clauses and their call closure using the [supported checked subset](../reference/source-verification.md#supported-checked-constructs).
Inline laws support acyclic call closures. Unsupported effects such as access
to static storage produce a Zeo source diagnostic. Names are unique within a
file. Discovery orders laws by logical source and declaration name in the
loaded standalone sources or the selected target's loaded root-package sources.

Ordinary builds parse the declaration and omit its predicates from semantic
checking, import inference, and code generation. Predicate references alone
do not load submodules from a package namespace in an ordinary build. Existing
explicit imports and package manifest dependencies follow normal loading rules.
Ordinary builds and `zeo verify export` need no Lean installation.

```sh
zeo verify export verification/lean/tests/inline-laws/input.zeo -o target/inline-export
zeo verify check verification/lean/tests/inline-laws/input.zeo \
  --proofs verification/lean/tests/inline-laws/proofs -o target/inline-checked
```

In `manifest.json`, each `laws` entry lists the logical source, name, clause
locations, proof ID, and two Lean propositions. The ID is derived from the
logical source and name, so it is stable across predicate edits and line-ending
changes. Put Lean proof terms in `law-<id>.lean` and `law-<id>.witness.lean`.
`Obligations.lean` exposes the checked predicates as `ensures` and, when present,
`requires` in each law's namespace. `verify check` uses the pinned Lean
installation and audits both theorems before publishing a verified result.
The [fixture controls](../../verification/lean/tests/inline-laws/README.md) cover
false properties, an empty domain, and checked failures in both predicates.
Use `--laws` for external law files or `--contracts` for native function
contracts. Each invocation checks the selected declaration form.

## Move laws beside their implementation

Put larger law suites in a sibling named `<stem>_law.zeo`. For example,
`math_law.zeo` pairs with `math.zeo` when both files are in the same directory.
The names must match exactly, including case on Windows. A paired law file
can contain law declarations and imports. Its laws can call private functions
in the paired implementation. Other files in the module retain ordinary
module visibility, and imports from other modules or packages require
`pub` declarations.

Run the default `zeo verify` commands on the implementation file or package
target. Use the exact on-disk filename for a standalone input and its
sibling. A package target discovers paired files in its loaded root-package
modules and reports any missing implementation there. Verification rejects
two module names that resolve to the same source directory. Inline and paired
laws are checked together once per declaration. Law names are unique within the
declaring file, and the proof IDs use that file's logical identity. Renaming the pair changes the
paired file's proof IDs. Re-export to obtain the new IDs.

Ordinary compilation and test discovery skip paired files and their imports.
`--laws` and `--contracts` continue to select external laws and native
contracts respectively. See the [paired law fixture](../../verification/lean/tests/paired-laws/README.md)
for a checked example and a false-property control.

## Check cross-module properties in package law targets

Declare each suite in `package.toml` and give it its own module under
`source-root`. These declarations use `source-root = "src"`.

```toml
[law-targets.serialization]
root-module = "laws.serialization"

[law-targets.arithmetic]
root-module = "laws.arithmetic"
```

Place `.zeo` files directly in each module directory. Each target needs at
least one law. The files can contain laws and imports. A property spanning
two modules imports both modules explicitly and calls their public functions.

```zeo
use decode;
use encode;

law flag_round_trip(value: bool) ensures(decode.flag(encode.flag(value)) == value);
```

Give law targets distinct names and nonoverlapping roots. The verifier rejects
roots shared with or nested under another target root, and catches filesystem
aliases that would load a source more than once. Use ordinary `.zeo` names in
a law target and reserve the `_law.zeo` suffix for paired laws beside
implementation files.

On a package with law targets, `zeo verify export package.toml -o OUT` and
`zeo verify check package.toml --proofs DIR -o OUT` select the package suite.
The suite combines the declared law targets and the inline and paired laws
in the loaded package modules, starting from the usual default build target
when the package has one. If build targets have no default, select a named
target. Use `--target serialization` to check only the
serialization laws, or `--target app` to check the inline and paired laws
for that build target. Proof IDs stay the same when selecting an individual
target. A package with law targets alone can verify without a build target.

Ordinary package checks, builds, and tests skip law target directories and
their imports. A production module cannot import a law target. Export
works without Lean, and checking proofs uses the pinned Lean version.
See the [package law fixture](../../verification/lean/tests/package-laws/README.md)
for commands and expected counts.

## Check native function contracts

Place an optional `requires(...)` and an optional `ensures(...)` after a
plain synchronous function’s return type. Clauses can refer to the original
arguments by name. In `ensures`, `result` names the value on a successful
return. A void function has no result value.

```zeo
fn clamp(value: i32, lower: i32, upper: i32) -> i32
    requires(lower <= upper)
    ensures(lower <= result && result <= upper) {
    if value < lower {
        return lower;
    }
    if value > upper {
        return upper;
    }
    return value;
}
```

Contracts accept Boolean and integer parameters and results. In a predicate,
integer arguments and results denote their signed or unsigned numeric values
at the checked target width. Integer literals, unary minus, and `+ - *` use
unbounded mathematical integers. Integer comparisons and Boolean connectives
produce Boolean predicates. Compare integers of different widths directly in
this mathematical domain. Contract expressions cannot call functions or refer
to body locals. A function with an `ensures` clause reserves the parameter name
`result` for its result binder.

Function bodies and call arguments still execute with Zeo’s checked machine
arithmetic. For example, `ensures(result == value + 1)` describes the
mathematical successor. On maximal `i32`, a body that returns `value + 1`
traps. The conditional obligation permits that trap, and the total obligation
requires a successful result for every input satisfying the explicit
precondition. Ordinary compilation typechecks the clauses and erases them.
Native execution adds no contract checks or optimizer assumptions and needs
no Lean installation.

From the repository root, export the checked predicates and obligations.
Then put pinned Lean on `PATH` and check the supplied proof terms.

```sh
zeo verify export verification/lean/tests/native-contracts/input.zeo \
  --contracts -o contract-export
zeo verify check verification/lean/tests/native-contracts/input.zeo \
  --contracts --proofs verification/lean/tests/native-contracts/proofs \
  -o contract-evidence
```

For a new contract, use the `contracts` entries in `manifest.json` to find
the proof filenames, propositions in `Obligations.lean`, and source
locations. Put one Lean term per expected filename in the proof directory.
An explicit `requires` needs a concrete satisfying input. In conditional
mode, an `ensures` also needs one successful execution under its
precondition. Add `--total` to both commands to require successful execution
under each annotated function’s precondition. Total mode needs only the
precondition witness and the total property. The example’s clamp proof works
in either mode. Its increment proof succeeds only in conditional mode.

The verifier selects annotated functions and checked callers that reference
functions with explicit requirements. At each supported direct call site the
caller obligation observes the ordinary checked path through argument
evaluation, then checks the callee’s requirement on the values actually
passed. Each obligation assumes only the caller’s explicit requirement.
Guards, short-circuiting, earlier returns and checked failures affect which
paths reach a call. Each call is observed independently. The example checks
`positive(value)` under the guard `value > 0`. Change the guard to
`value >= 0` to make its caller obligation unresolved.

With `--contracts`, the verifier admits acyclic checked bodies in the supported
export subset. It reports unsupported callers and dependencies as errors.
Caller coverage is limited to the loaded target’s final checked program.
A Lean failure or missing proof leaves the run unverified. Use the report
state and audited theorem names as evidence of a successful check. The
regular Lean deadline and output limits apply. The theorem audit and bounded
translation audit are separate. External `--laws` runs check the laws supplied
on that invocation. Run `--contracts` separately to check native clauses and
caller obligations.

## Qualify the verification layouts together

The [compiler parity package](../../examples/verified-parity/README.md) combines
native contracts, inline and paired laws, and cross-module law targets.
Its replay checks a native build and tests without Lean, compares production
C with the proof inputs removed, and checks the full proof suite and two
negative controls with pinned Lean. It reports source proof and translation
coverage separately.

## Generate proof candidates locally

From a clean checkout, build Zeo and put the pinned Lean distribution on
`PATH` as above. With the Rust dependencies and Lean already installed, the
following commands work offline. They use the checked-in occupancy source
and law, with the handwritten proofs kept in their original directory.

```sh
cargo build --release --locked --offline --bin zeo
zeo verify suggest examples/verified-occupancy/src/app/occupancy.zeo --laws examples/verified-occupancy/laws.toml -o target/occupancy-suggestions
zeo verify check examples/verified-occupancy/src/app/occupancy.zeo --laws examples/verified-occupancy/laws.toml --proofs target/occupancy-suggestions/candidates -o target/occupancy-suggested-check
```

Expect two solved obligations, a property and a precondition witness. Review
the `candidates/law-arrival.lean` and `candidates/law-arrival.witness.lean`
terms alongside the generated model and law statements before checking them.
Each term describes a bounded Lean tactic recipe. For a partial result, copy
the terms you want into your own proof directory and supply handwritten terms
for the remaining filenames. Keep candidate files in the command's output
directory as generated. If you edit them there, Zeo preserves your edits
and requires a different output directory for the next run.

`suggest` writes a report with state `candidates` and exits 0 when it solves
every obligation. It exits 1 with state `incomplete` when search finishes
with obligations remaining. An operation or checker error gives state
`failed`. In each published search result, `suggestions.solved` lists the
audited theorem, file, term digest and axioms, and `suggestions.remaining`
lists each unfinished obligation and its reason. Failure to find a proof
does not refute the law. Run `check` on the complete proof directory for a
`verified` report.

Search tries up to 32 obligations in export order and supports up to four
`bool`, fixed-width integer or `usize` parameters. It splits Boolean inputs,
simplifies straight-line computations and branches, and uses Lean's
`omega` tactic for linear integer bounds and postconditions. For witnesses
it tries up to 32 input tuples drawn from `false` and `true`, and from the
word encodings of 0, 1 and -1. Loop and recursion certificates and their
properties still need handwritten terms. Each search probe has 200,000 Lean
heartbeats, and Lean subprocesses share the verifier's wall-time budget.
`ZEO_VERIFY_TIMEOUT_MS` can reduce that budget from 120,000 ms down to 1 ms.
Installation snapshotting and final input checks run outside that budget.

The candidate header binds a term to the logical source and law content,
package manifests and lock inputs, effective configuration, generated
model and obligations, and embedded Lean support. `check` rejects a
generated term whose header no longer matches, including copies with leading
whitespace, a UTF-8 BOM or comments. Keep exactly one `-- zeo-candidate-v1`
header in a generated term. Duplicate, malformed and unknown-version headers
are errors. Handwritten terms can omit the header. `check` re-elaborates
every term with the current pinned Lean installation and verifies each theorem's
identity and transitive axioms. The search adds no trusted oracle or
external service. Ordinary builds and `verify export` still work without Lean.

## Reproduce two failures

The [wrong implementation](../../examples/verified-occupancy/wrong/occupancy.zeo)
returns the original count, so at input 0 it returns 0 where the law requires
1. It has the same standalone filename and function signature as the correct
source, so the same law selects it. The [false law](../../examples/verified-occupancy/false-law.toml)
requires an increase of two, so at input 0 the correct function returns 1 where
that law requires 2.

```sh
zeo verify check examples/verified-occupancy/wrong/occupancy.zeo --laws examples/verified-occupancy/laws.toml --proofs examples/verified-occupancy/proofs -o target/occupancy-wrong
zeo verify check examples/verified-occupancy/src/app/occupancy.zeo --laws examples/verified-occupancy/false-law.toml --proofs examples/verified-occupancy/proofs -o target/occupancy-false
```

Each check exits 1, diagnoses an error in `Proofs.lean`, and writes a
`failed` report in its own output directory. The counterexamples explain why
the propositions are false. In general, a failed proof means Lean could not
check the supplied proof and may require a proof repair.

## Verify signed clamp and unsigned average

The [verified integer examples](../../examples/verified-integers/README.md) add
total laws for signed clamp and overflow-safe unsigned average. Their driver
also checks how a conditional law admits the overflowing naive average and
how the verifier rejects that total law, a wrong clamp boundary and an empty
precondition.

## Verify a counting loop

The [counting example](../../examples/verified-loops/count.zeo) proves that
`count(limit, stop)` returns the smaller of its two arguments for every pair
of `u8` values. The function either reaches `limit` and leaves through the
false guard or returns early at `stop`.

```sh
zeo verify export examples/verified-loops/count.zeo --laws examples/verified-loops/laws.toml -o target/count-export
zeo verify check examples/verified-loops/count.zeo --laws examples/verified-loops/laws.toml --proofs examples/verified-loops/proofs -o target/count-check
zeo run examples/verified-loops/count.zeo --runtime-checks on
```

The law schema is still 1. Add a `[law.loop]` table to each law that selects
a function with a supported `while`. Supply an `invariant` of type `Prop`
and a `measure` of type `Nat`. Each term can use the original law arguments
and a reserved `state` binder for the generated loop header. Read
`functions[].while_loop` in the export manifest to find the generated state
types, fields, step, and continuation. For a loop root, the function
entry's `lean_name` identifies its prefix. Slot names use checked binding IDs
and an optional record field path. They can change when the Zeo source
changes. The example's invariant
relates the stored parameters to the original arguments and bounds the
counter. Its measure is the distance from the counter to the limit.

Add a term in `law-<id>.loop.lean` that proves both fields of the generated
`ZeoLaws.law_<id>.loopValid` obligation. `entry` establishes the invariant
when the generated prefix reaches the header. `backEdge` proves that every
generated transition from an invariant state back to the header preserves
the invariant and strictly decreases the measure. This certificate is
required for conditional and total laws. Keep the ordinary property and
precondition witness files as well. The property proof can use the checked
`ZeoProofs.law_<id>.loopValid` theorem and `Loop.Valid.converges` to reason
about the prefix and the finite terminal edges. A total law must establish
that every admitted execution returns successfully and satisfies its
postcondition. A conditional loop law proves termination under the
precondition and allows checked failures.

The current subset admits one top-level `while` per selected function with
supported pure code in its guard, body, prefix, and suffix. Branches and
ordinary early returns work inside the guard and body. The checker rejects
explicit `break` and `continue` (including labeled jumps), `for`, nested
or additional loops, and calls to loop-containing functions. Calls to
eligible acyclic loop-free functions are supported. The model carries
initialized header slots across the back edge and passes the updated state
on a false guard to the suffix. Early returns and checked failures bypass
the suffix. Lean models finite evaluation without a fuel limit.

## Verify direct recursion

The [parity example](../../examples/verified-recursion/parity.zeo) returns false
at zero and negates the result of a recursive call on `n - 1` otherwise.
Its total law proves that the function returns successfully and reports
whether `n` is odd for every `u8` input.

```sh
zeo verify check examples/verified-recursion/parity.zeo --laws examples/verified-recursion/laws.toml --proofs examples/verified-recursion/proofs -o target/parity-check
mise run toolchain -- zeo run examples/verified-recursion/parity.zeo --runtime-checks on
```

For each law on a directly recursive root, add `[law.recursion]` with a
`measure` term of type `Nat` over the law arguments. Supply a proof of
`ZeoLaws.law_<id>.recursionValid` in `law-<id>.recursion.lean` alongside the
property and witness. The certificate shows that each reached self call
satisfies `requires` and has a smaller measure than the current activation's
entry arguments. The generated body suspends at the checked call after its
arguments succeed. A successful callee resumes the suspended computation.
A failed callee propagates its failure immediately. The manifest records
the checked call offsets in `functions[].recursion` and names the certificate
in `laws[].recursion_proof`.

The certificate is required for conditional and total laws. Checked argument
underflow ends evaluation with a failure before the call, which a conditional
law may permit. A total law must exclude that failure for every admitted
input. The current subset admits self calls within selected loop-free functions
and calls to eligible acyclic helpers. Export rejects mutual recursion and
calls into another recursive function.

The measure proves mathematical termination of the model. Native execution
requires enough stack for all active calls. The proof makes no guarantee
about stack size or tail-call optimization. The native parity demo exercises
inputs 0 through 63 and 255 with runtime checks enabled.

## Verify a first-match search

The [sequence example](../../examples/verified-sequences/search.zeo) searches a
read-only byte slice. Its total law proves that a returned index is in
bounds, matches the needle, and has no earlier match. A `None` result proves
absence throughout the view. The invariant records the unmatched prefix and
the measure counts the remaining elements. The proof includes empty slices
and duplicates. For a subrange, the index is relative to the view's start.

```sh
zeo verify check examples/verified-sequences/search.zeo --laws examples/verified-sequences/laws.toml --proofs examples/verified-sequences/proofs -o target/search-check
mise run toolchain -- zeo run examples/verified-sequences/search.zeo --runtime-checks on
```

The native example exercises a duplicate match, a subrange containing
duplicates, an empty subrange at the end, and an absent needle. In law
signatures use the checked type spellings from the export manifest, such as
`[u8; 5]`, `Slice<u8>`, and `usize`. Lean exposes the sequence as `items`
and the slice length as `length`. The manifest records the target pointer
width used by `usize` and slice lengths. Each read-only slice shape records
the caller's storage assumption. Total laws must exclude inputs that reach
an out-of-bounds access or subrange.

Slice parameters assume valid initialized storage that remains live and
unchanged during the call. Overlapping read-only views are allowed. Local
views must originate in a shared borrow of a named owned array that the
reachable function never writes, or in a supported incoming view. The
exporter rejects views that escape through results or aggregates and
operations that expose pointer identity or writable aliases. See
[the sequence rules](../reference/source-verification.md#sequences-validity-and-checked-bounds)
for the bounds and provenance contract.

## Verify a borrowed update

The [borrow example](../../examples/verified-borrows/update.zeo) updates an owned
two-element array through a moved mutable borrow. The total law covers every
initial array and increment whose addition at index zero fits in `u8`. It
proves that the original owner is still readable, the first element increased
by the increment, and the other element and independent input are unchanged.
Two shared aliases read the final contents after the mutable borrow ends.

```sh
zeo verify export examples/verified-borrows/update.zeo --laws examples/verified-borrows/laws.toml -o target/borrow-export
zeo verify check examples/verified-borrows/update.zeo --laws examples/verified-borrows/laws.toml --proofs examples/verified-borrows/proofs -o target/borrow-check
mise run toolchain -- zeo run examples/verified-borrows/update.zeo --runtime-checks on
```

The manifest's `functions[].local_borrows` lists the checked binding, owner
and access mode, and the source binding of each move or shared copy. The
generated function uses an owner-indexed Lean allocation. A write changes its
contents and keeps its owner index. The checked Zeo program establishes which
owner and loan are live at each use. The proof is audited under
`theorem_axioms`. This function appears in `translation_validation.uncovered`.

Zeo rejects conflicting aliases, escaping stack borrows, use after move and
double release of a resource before export. Checked native bounds or integer
overflow end the process with status 101. The corresponding Lean outcomes
end the modeled invocation before the failing update commits or a later
statement runs. Owning resources, explicit cleanup, unsafe raw pointers and
foreign operations are outside the borrowed-storage model. See
[the local borrow rules](../reference/source-verification.md#local-borrows-and-stack-storage)
for the admitted operations and trust boundary.

## Review a verification change

- **Law.** Check the root and signature, the input domain in `requires`, and
  the property in `ensures`. A total law requires a successful return and the
  postcondition for every admitted input. A conditional law constrains only
  successful returns and permits checked failures. In this example, admitting
  255 would make the total law false because `255 + 1` overflows.
- **Witness and proof.** A witness establishes at least one admitted input.
  Check independently that the precondition admits all the inputs callers
  need. Confirm the theorem describes the actual selected definition under
  the intended mode and review the proof terms before elaboration. Lean runs
  as the invoking user in a trusted environment. Zeo checks theorem identities,
  types and transitive assumptions. It rejects `sorry`, custom elaborators,
  file-backed terms and axioms beyond `Classical.choice`, `Quot.sound` and
  `propext` in the pinned Lean distribution.
- **Evidence.** Inspect the report and manifest for selected functions, their
  closure, law IDs and modes, effective profile and runtime-check policy,
  host target and pointer width, and permitted and used axioms. The
  `theorem_axioms` field lists the assumptions of each audited theorem,
  including any loop or recursion certificate and the precondition witness. Input hashes
  cover Zeo's executable and export schema, loaded sources and compile-time
  inputs, package resolution and lock inputs where applicable, laws, proof
  terms, embedded semantic modules, the Lean installation files used, and the
  generated artifacts. Zeo compares the live inputs with the captured
  snapshot again before publishing success. If the inputs differ at that
  comparison, verification fails. Zeo cannot detect edits restored before
  the comparison or guarantee that inputs stay unchanged afterward. Rerun
  the check after edits and keep the report with the matching artifacts.

Use a dedicated output directory outside the inputs and dependencies. Check
its report together with the command's exit status. A run in progress has
state `in_progress`, which can persist after interruption. An operation
failure exits 1 and records `failed` after taking ownership of the directory.
Usage errors exit 2, and errors that prevent taking ownership can leave a
previous report untouched. Missing proofs, missing or mismatched Lean,
unsupported constructs, and incomplete checks prevent a new verified report.
Files left by a previous or partial run can still be present.

For a numeric model change, compare checked native execution with the model
across signed and unsigned narrow, ordinary and wide widths, including
overflow, division and remainder, boundary shifts, conversions and competing
failure paths. For a proof pipeline change, compare deterministic export,
unsupported transitive operations, both law modes, theorem and axiom
rejection, and invalidation when any input changes. Include an ordinary build
without Lean and a check with the pinned Lean distribution.

## Check the translation of scalar definitions

`zeo verify check` also checks an equivalence certificate for each covered
exported function, including covered transitive callees. The certificate
compares the function in `Model.lean` with a separate operational interpreter
running the checked bodies in `CheckedIR.lean`. Lean checks equality of
successful values and checked failure reasons for **every** input in the
function's finite domain, independently of any law precondition. Kernel
reduction checks the exhaustive decision. The theorem and its transitive
axioms appear in `translation_theorem_axioms`. The source-law audit is
reported separately in `theorem_axioms`.

The translation check admits up to eight bits of scalar parameters in total.
Each Boolean contributes one bit and each integer contributes its full
logical width. Results and intermediate integers can use all checked widths,
including the recorded target width for `usize`. The fragment covers
ordinary Boolean and integer operators, typed literals, scoped scalar locals,
assignment and compound assignment, returns, expression blocks, conditionals,
ordered scalar match arms with guards, and acyclic calls to covered functions.
The interpreter evaluates operands and arguments from left to right, evaluates
a compound assignment's right-hand side before reading the destination,
retains updates from a false guard, short-circuits Boolean operators, and
propagates failures and early returns.

The manifest lists `translation_validation.covered` and
`translation_validation.uncovered` for the entire exported closure. The
interpreter excludes aggregates, conversions, numeric intrinsics, loops,
recursion, cleanup, and bodies larger than 192 checked nodes. A
function that calls an uncovered function is also uncovered. An uncovered
function can still have a checked source law. An empty translation audit
means the run certified zero definitions. Export and proof suggestion
generate the translation artifacts without certifying them.

Keep `CheckedIR.lean`, `Equivalence.lean`, and `EquivalenceProofs.lean` with
the same report, manifest, and `Model.lean`. Compare their digests with
`translation_validation.artifact_sha256` and `model_sha256`, and compare
the manifest with the report's `manifest_sha256`. Rerun verification when
any input or configuration changes. The manifest pins the effective target,
profile, runtime checks, interpreter, Lean installation and other inputs
alongside those artifacts. The certificate trusts the final checked program,
its independent serialization, the interpreter's rules, the observation
adapter and the pinned Lean checking and audit environment. This check covers
the checked IR to Lean stage. Native lowering and execution remain separate
trusted stages.

## Validate selected emitted C functions

Add `--validate-c` to `zeo verify export` or `zeo verify check` to compare
selected checked functions with their definitions in the C artifact. The
pass uses the ordinary `emit-c` lowering on the same checked program used
for Lean export. It runs without Lean in `verify export`. For standalone
sources, `emit-c` defaults to `debug` and verification defaults to
`iteration`. Use the same source path and specify the same profile for
both commands so the emitted bytes match.

```sh
zeo emit-c input.zeo -o input.c --profile iteration
zeo verify export input.zeo --laws laws.toml -o evidence --profile iteration --validate-c --c-input input.c
```

Without `--c-input` the verifier checks the freshly emitted bytes directly.
With it the verifier compares the supplied definitions and requires the
complete file to match the current emission byte for byte. It rereads the
supplied file before publishing success. Keep `Emitted.c` with the report
and manifest. `inputs.c_translation_validation` records each covered
function and the number of checked inputs, reasons for uncovered functions,
the C file digest, the reviewed runtime envelope digest, and each covered
function's checked IR digest. The surrounding manifest binds those results
to the target, profile, runtime checks, compiler, and source snapshot.
An empty `covered` list records zero C validations. The source-law and
IR-to-Lean audits retain their own coverage and status.

Reusing an output directory without `--validate-c` can leave an earlier
`Emitted.c` in place. If the current report omits
`inputs.c_translation_validation`, the run performed no C validation.

The pilot requires one standalone source, the default hosted target on
x86-64 or AArch64 Windows, Linux, or macOS, and runtime checks enabled. It
admits Boolean and fixed integer parameters totaling up to eight bits.
Results and local values may use Boolean or fixed integer types up to 32
bits. The checked fragment covers literals, local reads and initialized
bindings, comparisons, Boolean short circuiting, `+ - * / %`, blocks,
statement conditionals, ordinary returns, and discarded values. It
requires a final explicit return and excludes calls, mutation of Zeo
bindings, and indirect storage. The IR and C bodies have size limits.
The translation unit must use the reviewed scalar runtime envelope.
Additional C preprocessor directives and runtime features can put the
whole artifact outside the pilot.

For every admitted input, the pass compares either the returned value or
the first checked trap reason, independent of law preconditions. The C
evaluation models scalar promotions and conversions, lexical storage and
initialization, and sequenced statements and branches. It rejects reached
undefined behavior, such as signed arithmetic overflow, an invalid raw
division, an uninitialized read, or falling through a non-void function.
Out-of-range conversions to signed C integers and unsupported C constructs
also prevent validation. The helper contracts cover the checked narrow
integer calculation, status check, and signed decoding. The pass pins the
emitted helper definitions and preprocessor envelope by digest. It observes
the trap reason independently of the diagnostic path and line number.

The C result relies on the checked program, the two scalar evaluators, the
C subset parser, the reviewed helper contracts, and the hosted C11 headers
and ABI. The ABI assumes eight-bit bytes, 32-bit `int`, two's complement,
and exact-width `stdint.h` types. It assumes the normal host preprocessor
environment with no overrides of standard headers or macros. Compilation
of the C, build-specific lowering and linkage, the linker, and the native
execution environment remain trusted. The evidence covers the reported
functions in `Emitted.c` and their exhaustive scalar input domains.

## Prove a restricted x86-64 backend

Add `--prove-backend` to `zeo verify check` to emit and verify a raw
x86-64 leaf function. The proof covers one selected function and all
2³² input words. The run also checks the supplied source laws through
the ordinary workflow.

From the repository root, with the pinned Lean installation on `PATH`:

```sh
zeo verify check verification/lean/tests/backend/input.zeo \
  --laws verification/lean/tests/backend/laws.toml \
  --proofs verification/lean/tests/backend/proofs \
  --profile iteration --prove-backend -o backend-evidence
```

The selected `mix` function emits these 18 bytes in `Function.x64.bin`:

```text
89 c8 25 00 ff ff ff 0d 12 00 00 00 35 00 00 00 80 c3
```

To replay a captured artifact, copy it outside the output directory and
pass `--backend-input FILE` with a dedicated output directory. For a
negative control, change the byte at offset 2 from `25` to `35` in the
copy. This replaces AND with XOR. The supplied bytes reach Lean, which
rejects the encoding theorem. As a source negative control, changing
the body to `return x + 1;` fails fragment admission before Lean starts.
Treat only a successful report with `backend_theorem_axioms` and the
matching artifact digests as evidence. Files from an earlier check
can survive a failed run or a check without `--prove-backend`.

### Checked fragment and target model

The backend requires one distinct law root. It reads the resolved root
from the final checked program using the ordinary verifier configuration,
which requires a hosted profile with runtime checks enabled. The target
of this proof is separately fixed to x86-64 long mode, independent of the
host running Lean. The checked function has one `u32` parameter and a
`u32` result. Its body is a single ordinary return with empty cleanup.
The returned expression starts with the parameter or a `u32` literal,
then applies up to 64 left-associated `&`, `|` or `^` operations, each with
a `u32` literal on the right. The admission check uses resolved binding IDs,
types, operators and checked literal values. Calls, other statements,
foreign boundaries, and other operations are outside the fragment.
Every admitted expression returns normally. The model has no source
trap case because these bitwise operations are total at width 32.

The artifact contains a single function starting at byte zero and ending
at its near return. It has no container header, relocation, symbol table,
external reference or embedded data. Each write to EAX zero-extends into
RAX. The modeled result is the low 32 bits. The machine tracks the
remaining instruction bytes, read-only ECX and the accumulator EAX.

| Bytes in memory order | Modeled instruction |
| --- | --- |
| `89 c8` | `MOV EAX, ECX` |
| `b8 imm32` | `MOV EAX, imm32` |
| `25 imm32` | `AND EAX, imm32` |
| `0d imm32` | `OR EAX, imm32` |
| `35 imm32` | `XOR EAX, imm32` |
| `c3` | `RET`, with no more bytes in the artifact |

Immediates are little-endian. The machine consumes each full instruction
in sequence. Missing, truncated, unsupported or trailing instructions
result in a failed model execution. The proof quantifies over all initial
ECX and EAX values and shows a successful return of the checked IR
evaluation. Arithmetic flags and any timing, resource or side-channel
observations are outside the model.

### Evidence and execution assumptions

`X64Machine.lean` defines the restricted IR, its value semantics, the
byte-level machine, and the generic lowering theorem. `Backend.lean`
contains the serialized checked expression and every byte captured for the
artifact. In `BackendProofs.lean`, Lean checks byte-for-byte equality with
the proved lowering by kernel reduction, then instantiates preservation
for those bytes. The independent audit checks each theorem's origin, exact
proposition and transitive axioms. `inputs.backend_preservation` records
the selector, checked function identity and digest, target, convention,
coverage and file digests alongside the effective source configuration.
Keep all four files with the matching report and manifest. The source-law
and bounded scalar translation audits and the optional C validation are
separate results. A `u32` parameter exceeds each scalar validation pass's
eight-bit input limit.

The proof trusts the final Zeo checked program, fragment admission and
serialization, the correspondence between the model and these x86-64
instruction encodings and effects, and the pinned Lean environment and
audit. To apply it to live execution, load the exact bytes unchanged in
executable memory and enter at byte zero in x86-64 long mode. The caller
places the argument in ECX, supplies a valid stack and near return address
under the process's execution policy, reads EAX on return, and treats
flags and RAX as clobbered. The model abstracts the stack read and transfer
to the caller at RET. It assumes valid instruction fetches, immutable code
during the call, and no external fault or interference. Linking or
embedding must preserve the proved bytes and entry point. The proof
covers the raw function and leaves loaders, linkers, foreign callers, OS
and processor execution trusted. Ordinary builds continue through their
configured backends and work without Lean.

## Scope and trust

Verification uses the checked semantics of a hosted native target on its
host with runtime checks enabled. It supports booleans, fixed-width integers,
`usize`, fixed arrays, read-only slices, local borrows of scalar and fixed
scalar array storage, plain structs and enums, local
bindings and assignments, branching and pattern matching, and direct calls
in the supported source-defined closure, including the direct recursion
described above.
Widths, signedness, and checked arithmetic failures are modeled explicitly.
Unsupported operations reachable from the selected roots cause export to
fail. This includes control flow outside the subset above, mutual recursion,
heap allocation, general references, raw pointers, resource ownership and explicit cleanup, FFI,
I/O, floats, `isize`, async and concurrency. Cross-target and
Wasm verification are excluded. See
[ADR 0043](../adrs/0043-checked-source-verification.md) for the exact allowlist.

The guarantee concerns the reported source semantics, laws, assumptions and
input snapshot. It relies on the Zeo checker, resolver and compile-time
evaluation, the exporter and semantic library, input and assumption auditing,
and the pinned Lean kernel and its trusted elaboration environment. Applying
the source proof to a running binary additionally trusts C generation, the
C compiler and linker, the ABI, runtime and execution environment.

For focused compiler regression checks, run `mise run test:verify` with
ordinary Zeo dependencies and `mise run test:verify-lean` with the pinned
Lean installation. Use `mise run verify:lean` for the full live proof suite.
