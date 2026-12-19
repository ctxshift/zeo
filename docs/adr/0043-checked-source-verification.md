---
status: accepted
---

# Verify an explicit subset of checked Zeo in Lean

Ordinary compilation stays independent of Lean. An opt-in verifier translates
selected checked Zeo functions into Lean definitions, generates theorem
statements from separately reviewed laws, and checks supplied proofs against
those statements. The first release covers finite, deterministic computations
over values. A function can terminate with either a value or a checked failure.

## Checked program and dependency closure

Resolve the source file or package target using the normal project loader and
checker. Export the final `check::Program` returned by `check::check` (or the
equivalent final result of incremental checking). Check the program before
selecting roots. A successful `zeo check` is necessary for export and can also
accept code outside the verification subset.

| Existing stage | Verification seam |
| --- | --- |
| [Project loading](../../src/workspace/project.rs) and [source identities](../../src/workspace/project/source.rs) | Reuse package, target, import, and source resolution. Use logical source identities in selectors, generated names, and provenance. A standalone source is selected by its input-relative filename. |
| [Semantic checking](../../src/semantic/check.rs) | Consume the result after name and type resolution, reflection, generic expansion, permissions, and comptime evaluation. `analyze_incremental` also saves a pre-postpass program. Use the final program, with expanded declaration provenance if the original project lacks it. |
| [Checked IR](../../src/semantic/check/ir.rs) and [aggregate shapes](../../src/semantic/aggregate/shapes.rs) | Resolve a function body through its `Function` identity, local variables by binding ID, calls by checked function index, and aggregate definitions by `Key`, shape, field index, and variant index. Use the corresponding `Source` and declaration or expression span for diagnostics. Keep the enclosing declaration as a fallback when an expression lacks a span. |
| [CLI dispatch and build](../../src/tools/cli/driver.rs) | Add a sibling to `check` that shares loading and effective profile and target resolution with `build`. Branch after semantic checking and before lowering. `check`, `emit-c`, and `build` keep their current behavior. |
| [Native C expressions](../../src/codegen/c/expr.rs), [statements](../../src/codegen/c/stmt.rs), and [integer operations](../../src/semantic/arithmetic/integer.rs) | Match evaluation order, control flow, and checked helper selection. C generation and native execution provide comparison evidence. The exporter takes checked IR as its input. |

A root selector identifies a plain named Zeo declaration by logical source and
declaration name. Use the ordinary declaration and its checked body to resolve
the selector, including when a file-private name duplicates one in another
file. An absent or ambiguous selector, declaration without a body, or excluded
root is an error. Use resolved identities throughout traversal. Checked vector
indices and byte offsets are snapshot-local handles. Derive deterministic Lean
names from stable declaration and type identities using an injective encoding
or detect and reject collisions. Retain a manifest mapping those names to the
checked identities, signatures, logical sources and spans.

Traverse the bodies and signatures of all roots, recursively visiting every
direct callee and every component type, including all enum payload types.
Traverse both runtime branches, every match arm and guard, and both operands of
short-circuit operators. Runtime literals and law preconditions do not prune
this traversal. Only code absent from the final checked program (for example,
an untaken `comptime if` arm) or a statement suffix after a checked
unconditional exit may be omitted. Use checked reachability such as
`Statement::reachable_prefix`, without adding runtime value analysis. Visit
statements, tail expressions, and cleanup slots of expression blocks and arms.
Check type shapes and call edges even if the offending code is in a dependency
package. Direct self calls in a loop-free law root require a recursion
certificate. Reject any other call cycle and report its chain. Reject calls
into another recursive function, a recursive type graph, an unresolved body
or type, and every unsupported reachable construct with a source diagnostic
and the path from a root when it is transitive. Do not replace excluded code with Lean axioms,
uninterpreted symbols, or dummy values. Emit dependencies before their users
with deterministic ordering of otherwise unrelated declarations.

## Supported checked constructs

This is an allowlist. An IR variant, operator, shape, or declaration form needs
an explicit rule below to be exported. Types are checked wherever they occur,
including types of discarded expressions and intermediate results.
The [language tour](../language-tour.md) describes the surrounding Zeo language.

| Construct | Verification rule |
| --- | --- |
| Scalars | Allow `bool`, fixed-width integers (`i1` through `i128` and `u1` through `u128`), `usize` at the recorded hosted native pointer width, and `void` as a result or internal unit value. Use the checked integer literal string and logical width. Ordinary out-of-range literals are Zeo diagnostics. |
| Boolean and integer comparisons | Allow Boolean `!`, `&&`, `\|\|`, `==`, and `!=`, and integer `==`, `!=`, `<`, `<=`, `>`, and `>=` on equally typed operands. Compare numeric values in the operand's signedness. The right operand of a logical operator runs only when needed. |
| Numeric operations | Fixed-width integer `+ - * / %`, unary `-` and `~`, `& \| ^ << >>`, and integer-only `std.num` operations listed below. Other `Numeric` names and types are excluded. |
| Plain records and enums | Non-resource, default-representation named structs (including tuple structs) and enums with recursively supported fields and payloads. Construct by checked field or variant identity. Struct field projection reads a value. Enum payloads are read only via pattern binding. The anonymous record or tuple used internally to represent a named or positional enum payload is permitted in that role. Lean records and inductives represent logical values independent of C layout and tag encoding. |
| Numeric options | Allow the compiler's `EnumerationKind::Option` for supported payloads and model `Some` and `None` as ordinary values. Identify the built-in by resolved shape. A user declaration named `Option` follows the plain enum rule. |
| Fixed arrays | Model owned `[T; N]` values as finite sequences of exactly `N` supported owned values. Evaluate literal elements in checked IR order and place them at their checked positions. Evaluate a repeat operand once, even at length zero. Read an initialized local array, an array field of a local or materialized plain record, or an array produced by a literal, repeat, call or branch. Update one element of an initialized local array or its plain array field, including supported compound assignments. To project through further indices, first bind the intermediate array. |
| Read-only slices | Model direct `Slice<T>` parameters and local values as finite sequences with length representable by `usize`. Admit direct shared borrows of named local or parameter arrays in `mem.slice_from_array`, and read-only `mem.subslice`, `mem.len`, and indexing. Reject writes to a borrowed backing binding anywhere in the same function. Views can be copied and passed to eligible calls. Exclude returning views, storing them in aggregates, reassigning view bindings, constructing them through pointers or mutable slices, and borrowing other places or temporaries. |
| Local borrows | Admit local shared and exclusive references to whole initialized named scalars and fixed arrays of scalars. Allow local shared copies, local moves of exclusive references, dereference reads, and exclusive writes through dereference or one fixed array index. See the storage and lifetime rules below. |
| Bindings and assignment | `Local`, checked `Uninitialized`, and lexical `Block`. Bindings, copies, and scoped shadowing use resolved binding IDs. Use a local store or equivalent functional updates. Track initialization at statically selected struct fields, allowing reads of initialized fields and whole-value reads only once the whole value is initialized. Uninitialized storage has no value or default. `Assign` and supported `CompoundAssign` update a local or a statically selected chain of its plain struct fields where the checker permits the write, including first writes to uninitialized `const` storage. Evaluate the right-hand side before accessing the destination or reading its old value for a compound assignment. Commit the update only on success. |
| Branches and returns | Ordinary `If` and `Match`, as statements and expressions, ordinary value or unit `Return` with empty cleanup, unit fallthrough, and expression statements or `Discard` of supported operations. Only the chosen branch executes. Keep outer local updates, drop branch-local bindings on exit, and propagate early returns through nested blocks. |
| Loops | One reachable top-level `While` per law root. Generate a preheader, a checked guard and body step, and a continuation for a false guard. Carry initialized locals and record fields at the header and the state produced by a false guard at exit. Discard body-local bindings on the implicit back edge. Preserve ordinary early returns and checked failures throughout. Reject additional or nested loops, `For`, explicit `Break` or `Continue`, and calls into a function with a loop. |
| Patterns | Plain enum or built-in `Option` unit, positional and named variants, checked integer literals or constants in `Arm.literal`, and `_`. Evaluate the scrutinee once. Test arms in source order, bind copies of the selected payload fields, and then evaluate the guard. False guards continue with the same scrutinee and any updates to outer locals. A failed guard propagates failure. Use the checker's exhaustiveness rules. Exclude `dispatch match`. |
| Calls | Direct `Call` to a checked, source-defined synchronous function with a body, supported signature, empty cleanup, and a supported closure. A selected loop-free root may call itself directly under a recursion certificate. Include otherwise eligible file-private, module, public, and inline functions. Exclude tail-return directives, foreign boundaries, raw callbacks, dynamic dispatch, closures, async and task calls, generic specializations, and generated functions that remain reachable. |
| Compile-time inputs | Use resolved constant values and branches already substituted or selected by the normal checker. Record their source and configuration inputs even if no runtime edge survives. Reject residual `Comptime` nodes and reachable generated or interop bodies. Where the checker erases a distinction needed by the allowlist, retain checked provenance or reject the ambiguous form. |
| Excluded shapes and effects | Float and `isize`, structural tuple values, text, mutable slices, other borrow or reference forms, raw pointers, representation attributes, resource owners, `defer` and `errdefer`, typed `Result` and `Try`, static storage, unsafe blocks and calls, heap and region allocation, FFI, I/O, test operations, interior mutability, async, concurrency, and mutual recursion. |

Evaluate ordinary operands, call arguments, and checked constructor operands
in checked IR order, left to right, as C lowering does. Stop at the first
checked failure, including in a discarded value. A `return` inside a condition,
operand, argument, or arm exits the enclosing Zeo function. A return from a
callee supplies a value to its caller. A failure inside a callee propagates to
its caller. A translation can sequence state and use distinct internal exits
for continuation, early return, and failure, then seal both successful exits at
the function boundary. Without loops or recursion, each accepted evaluation
terminates in the model. For a loop or recursive root, an inductive evaluation
relation follows checked transitions until a terminal step. A separate
certificate proves existence of a finite evaluation for every admissible input.
Two finite derivations for the same
input have the same outcome. An unsupported transition or an absent proof
cannot supply an outcome.

## Sequences, validity and checked bounds

An incoming read-only slice denotes the contents of initialized, live
storage valid for every element in its length. Callers must keep those
contents stable throughout the verified invocation. Read-only inputs may
overlap when they observe the same stable storage. An owned array argument
is a value copy, whose updates cannot change caller storage. Local slice
construction uses a direct shared borrow and the exporter checks that no
assignment in the reachable function writes to the backing binding. The
normal Zeo checker supplies lifetime and initialization checks. The Lean
model omits addresses, provenance tags and invalid external descriptors
from the domain.

An array index must satisfy `0 <= index < N`. A failed read or write
produces `arrayIndexOutOfBounds`. A slice index must be less than its length
or produces `sliceIndexOutOfBounds`. A subslice requires `start <= length`
and `count <= length - start`. A failed subrange produces
`subsliceOutOfBounds`. A subslice uses indices relative to its new start.
An empty view at the end is valid and has no valid index. Array assignment
evaluates the right hand side first, then the destination index, then checks
bounds before reading the old element for a compound operation or committing
an update. Ordinary checked failure propagation and total-law success
obligations apply to these operations.

## Local borrows and stack storage

Each invocation has its own store. An initialized named owned binding used
as a borrow origin has a live allocation indexed by its checked binding ID.
Owned arguments enter as value copies. Distinct owner bindings within an
invocation have distinct storage. No native address or layout is modeled.
Plain scalar and scalar array values do not carry interior mutability,
destructors, or resource obligations. The model includes only reads and
writes for which the checked program establishes live, initialized storage.

A direct shared borrow permits reads and can be copied into another local.
All shared aliases of one owner read the same contents, and no overlapping
write is permitted while a shared loan is live. An exclusive borrow permits
reads and writes and excludes access through conflicting loans and the owner
for the live part of the loan. Moving it to a second local transfers the
right to access the same storage and invalidates the moved-from local.
Ownership of the storage stays with its original binding. The Zeo borrow
and flow checker establishes exclusivity, validity after moves, and loan
lifetimes, including last use before the end of a lexical scope. The
exporter admits only direct checked provenance for these loans and uses
the resolved owner binding for each dereference. It keeps lease identities
in the manifest and specializes them away in Lean.

The Lean store distinguishes live allocations by owner index. A borrowed
write replaces the contents of that slot and passes every unrelated slot
through unchanged. A checked assignment evaluates the right-hand side first,
then the index if present. Bounds and compound arithmetic must succeed
before replacement. Ordinary scope exit drops local allocations, and a
return drops the activation store after computing its value. Checked failure
discards the activation with the first failure reason, without unwinding.
There is no modeled release code in this fragment. Zeo's ordinary ownership
checker separately rejects double release of a designated resource by
rejecting consumption of its moved binding.

The subset excludes reference parameters and results, escaping or
reassigned reference bindings, references in aggregates, reborrows, and
borrows of fields, array elements, temporaries or static storage. It
excludes local borrows inside functions with loops or recursion. Calls to
acyclic functions may use ordinary owned values, and each callee gets its
own frame. Raw pointers, foreign effects and explicit resource cleanup
remain outside the model. Source laws over this fragment trust the normal
Zeo ownership and borrow analysis and the exporter's mapping from checked
loans to owner slots. The scalar translation interpreter excludes these
functions.

## Numeric results and checked failures

Represent an integer by exactly `w` bits. Decode signed values by subtracting
`2^w` from bit patterns with the high bit set. The signed range is
`[-2^(w-1), 2^(w-1)-1]` and the unsigned range is `[0, 2^w-1]`. Mathematical
integers may compute an intermediate or express a law, with explicit range
checks and bit encoding at the Zeo operation boundary. This applies at every
width, including 1, the narrow-to-wide transition at 65, and 128.
The table uses the standard-library spelling of the numeric primitives. Apply
the rules to resolved operations, including equivalent calls through
`use intrinsic;` and `intrinsic.num`.

| Operation | Successful result and failure condition |
| --- | --- |
| `+`, `-`, `*`, unary `-` | Compute the mathematical result. Outside the operand type's range produces `integerOverflow`, including unsigned underflow, unsigned negation of a nonzero value, and negation of the signed minimum. |
| `/` and `%` | A zero divisor produces `divisionByZero`. Compute the quotient from unsigned magnitudes with the appropriate sign, truncating toward zero. `/` produces `integerOverflow` for signed minimum divided by `-1`. `%` returns `a - b*q`, where `q` is the mathematical truncated quotient, even for the minimum and `-1`, whose remainder is zero. |
| `<<` and `>>` | Interpret the count in its own fixed-width integer type. A signed negative count or a count `>= w` produces `invalidShiftCount` before evaluating any value overflow. `a << k` computes `a * 2^k` and produces `integerOverflow` if out of range. `a >> k` shifts in zeros for unsigned values and replicates the sign bit for signed values (floor division by `2^k` for signed operands). |
| `~`, `&`, `\|`, `^` | Apply the bit operation at the logical width and interpret the result in the original type. These operations introduce no checked failures. |
| `std.num.checked_*` | Admit `add`, `sub`, `mul`, `div`, `rem`, `neg`, `shl`, and `shr` with fixed-width integer operands. Compute the corresponding operation above. Its own failure yields `Option.None` and success yields `Option.Some(value)`. Failure evaluating an argument still propagates. |
| `std.num.wrapping_*`, `std.num.saturating_*` | Admit the same operations. On value overflow, wrapping reduces the mathematical result modulo `2^w` and saturating clamps it to the type's range. Zero divisors and invalid shift counts still fail. Signed minimum division by `-1` wraps to the signed minimum or saturates to the signed maximum. Its remainder is zero in both modes. |
| `std.num.exact(T, x)`, `std.num.assert_exact(T, x)`, `std.num.truncate(T, x)` | Admit fixed-width integer source and destination. `exact` returns `Some` when the decoded value fits, otherwise `None`. `assert_exact` returns the converted value or fails with `numericConversionFailed`. `truncate` encodes the decoded source value modulo `2^destinationWidth` and interprets those bits in the destination signedness. Thus widening a negative source preserves its sign before destination bit interpretation. |
| Folded integer conversions | `ConvertedLiteral` uses the checked destination value and error flag, with the same `Option`, failure, or plain value interpretation as its mode. Admit only when checked provenance identifies an integer source spelling and supported integer destination. The payload's destination type alone cannot distinguish a floating literal. Exclude rounding conversions and floating literals. |
| `std.num.is_ok`, `std.num.value_or` | For supported numeric options, test the variant or select the payload/fallback. Both operands of `value_or` evaluate eagerly in order, including on `Some`. |

Each complete modeled execution has an explicit outcome, either `ok value` or
`failed reason`. The reason identifies an arithmetic, conversion or bounds
failure defined in this ADR.
`ok None` is an ordinary successful return. Preserve the first failure even
though a conditional law may leave it unconstrained. The
[narrow](../../src/codegen/runtime/integer.c),
[wide](../../src/codegen/runtime/wide_integer.c), and
[conversion](../../src/codegen/runtime/conversion.c) helpers are the native
comparison points. In hosted native execution these checks report integer
overflow, division by zero, invalid shift count, or failed numeric conversion
and terminate with status 101, without unwinding or executing Zeo cleanup.
The freestanding C panic handler traps instead. The model exposes failure
categories. Diagnostic text, locations, process exit status, and
backend-specific traps are outside the theorem statement.

## Laws and proofs

An [inline law](../source-verification.md#check-inline-laws) declares universally
quantified parameters and checked Zeo predicates in one source file. Verification
resolves those predicates in the file's normal scope and exports their call
closure. The optional `requires` must return a Boolean for every input. A
successful true precondition requires `ensures` to return true successfully.
The checker also requires a witness admitted by `requires`. Proof terms remain
separate Lean inputs. Only verification loads dependencies inferred from inline
law references. Default source verification also loads sibling `<stem>_law.zeo`
files beside their exact-case `<stem>.zeo` implementations. A paired file
contains laws and imports and can access its implementation's file-private
declarations. Names outside the pair follow ordinary visibility. Include
the declaring source in each law identity and revalidate paired file
membership before publishing success. Require the on-disk filename for
standalone source-law inputs. Reject distinct module names resolving to a
single source directory in a source-law run.

Package manifests may declare verification-only `[law-targets.NAME]`
modules. Their roots are distinct from one another and from build and
integration-test roots, including through filesystem aliases. Sources in
these modules contain laws and explicit imports and use normal cross-module
public visibility without a paired-file grant. Load the selected law roots
in the same project as their implementation closure. The package suite
combines the declared targets with discovered inline and paired laws, while
a named law target selects its own declarations. Snapshot the loaded roots and
their closure together and reject duplicate file identity before proof export.
Ordinary package builds and test discovery skip law target roots and imports.

Use versioned TOML for an external law set. Each law has a unique identifier matching
`[a-z][a-z0-9_]{0,63}`, a root selector, an ordered argument list and result
type, an explicit mode, and separate Lean `Prop` terms for `requires` and
`ensures`. The following law selects `bump` in `safe_inc.zeo`.

```toml
schema = 1

[[law]]
id = "safe_inc"
source = "safe_inc.zeo"
function = "bump"
parameters = [{ name = "x", type = "i8" }]
result = "i8"
mode = "total"
requires = "toInt x < 127"
ensures = "toInt result = toInt x + 1"
```

Type names are `bool`, `void`, fixed-width names such as `i8`, `usize`,
declared type identities `<logical-source>#<declaration>`, and the canonical
spellings `Option<T>`, `[T; N]`, and `Slice<T>` for supported shapes. The
element type uses the same grammar recursively within the allowlist. Resolve
type names and check the complete
signature, including parameter order and result, against the checked function.
Argument names introduce unique Lean binders in signature order. Reserve
`result` for the postcondition's value binder. Elaborate `requires` with the
arguments in scope, and `ensures` with the arguments and `result`. Provide
fixed-width decoding such as `toInt` in the pinned semantic library. Unknown
fields or modes, duplicate identifiers, invalid binders, unresolvable types,
and ill-typed clauses fail validation. For an unconditional law, spell out
`requires = "True"`.

Each law mode generates an obligation referring to the exported definition,
written here as `run(args)`.

| Mode | Generated proposition |
| --- | --- |
| `conditional` | For all supported arguments and results, `requires(args) -> run(args) = ok(result) -> ensures(args, result)`. Successful returns under the precondition must satisfy the postcondition. A function that always fails can satisfy this law. |
| `total` | For all supported arguments, `requires(args) -> exists result, run(args) = ok(result) and ensures(args, result)`. An input satisfying the precondition that ends in checked failure falsifies this law. |

Also require `exists args, requires(args)` for each law (just `requires` for
zero arguments). This witness detects preconditions with no satisfying input.
Reviewers still need to check that the precondition covers the intended input
domain, the postcondition expresses the intended property, and the mode
requires the desired absence of failure. A proof can only establish its
generated proposition.

Every law on a loop root also supplies `[law.loop]` in schema 1. The
`invariant` and `measure` terms have types `Prop` and `Nat`, respectively,
and can refer to the original arguments and the generated `state` at the
header. The `law-<id>.loop.lean` term proves that the actual prefix establishes
the invariant under `requires` when it enters the loop, and that each actual
back edge from a state satisfying the invariant preserves it and strictly
decreases the measure. The Lean semantics use well-founded induction on
this measure to prove termination. The law modes use the same postconditions
and quantify over the outcomes of the generated finite evaluation relation.
A certificate may allow a terminal checked failure. The property of a
total law must exclude such failures for all admissible inputs.

Every law on a directly recursive root supplies a `[law.recursion]` table
in schema 1. Its `measure` is a `Nat` term over the law's arguments. The
generated body suspends only at resolved self calls after evaluating their
arguments in checked order. It records each call's source offset. The
`law-<id>.recursion.lean` term proves that every reached call preserves
`requires` and strictly decreases the measure relative to the calling
activation's entry arguments. The continuation is checked for every actual
successful callee result. A checked argument or callee failure prevents
resumption. The Lean semantics give a unique finite outcome under the
certificate by well-founded induction. A total property additionally
requires success. Native execution assumes sufficient stack for all active
calls. The measure establishes mathematical termination without a native
stack bound or an optimization guarantee.

Generate implementations and elaborate law statements in reserved namespaces
before loading any proof terms. Reject invalid or duplicate law IDs before reading proof files.
The proof directory supplies `law-<id>.lean` and `law-<id>.witness.lean`.
Lowercase ASCII IDs prevent case aliases, the prefix avoids Windows device
names, and the dot before `witness` cannot occur in an ID. Each file contains
one Lean term, including `by` tactic terms. Elaborate each term as the body of
the corresponding generated theorem in a separate verification namespace.
Read clauses and proofs as terms, consuming their whole input. The verifier
controls declarations, exported names, imports, and theorem types. Proof
authors can use the generated definitions and pinned lemmas directly, by hand
or with tactics. A user-supplied definition or theorem with the same spelling
cannot stand in for a generated declaration. Check all expected theorem
identities and types in the loaded environment and audit their transitive
dependencies, including definitions referenced by theorem types and proof
terms. Reject missing terms or theorems, `sorry` including elaborator-inserted
placeholders, and every axiom outside the fixed reviewed allowlist. The initial
allowlist is `propext`, `Quot.sound`, and `Classical.choice` from pinned Lean.
`sorryAx` is always forbidden. Record both permitted and used axioms. A
successful Lean process exit by itself is insufficient evidence.

## Commands, inputs, and guarantee

Native `requires` and `ensures` clauses supplement external laws on plain
synchronous functions with Boolean and integer signatures. The checked
predicates use mathematical integer values and have no native evaluation
side effects. `verify --contracts` exports a satisfying-input obligation for
each requirement and a successful-return property for each guarantee.
Conditional guarantees require a successful-input witness. `--total`
requires all admitted inputs to return successfully. Each direct caller
obligation observes one call in a separate translation of the checked body,
after argument evaluation, and rules out an unmet requirement. The observer
uses a separate result type that preserves successful returns and each
ordinary checked failure. The theorem audit checks the exact generated
propositions.
See [native function contracts](../source-verification.md#check-native-function-contracts)
for the syntax, proof workflow, and supported scope.

The commands use the same input and native profile and target
selection as `zeo build`, including the default `iteration` profile.

```text
zeo verify export INPUT --laws LAWS.toml -o OUT [--target NAME] [--profile NAME] [--runtime-checks on|off]
zeo verify check INPUT --laws LAWS.toml --proofs DIR -o OUT [--target NAME] [--profile NAME] [--runtime-checks on|off]
zeo verify suggest INPUT --laws LAWS.toml -o OUT [--target NAME] [--profile NAME] [--runtime-checks on|off]
```

`export` writes the model, obligations, source provenance and a JSON manifest to a
dedicated output directory without invoking Lean. `check` regenerates those
artifacts from current inputs in an isolated validation directory, discovers
the pinned Lean installation, checks all obligations, and writes a structured
report in JSON. `suggest` checks individual bounded proof recipes in the same
kernel and assumption audit and publishes solved and remaining obligations.
The generated proof terms bind to the exported inputs and can be reviewed
and replayed by `check`, which alone verifies the full set. See the
[proof candidate workflow](../source-verification.md#generate-proof-candidates-locally)
for scope and limits. These commands require the effective runtime policy to enable
checks (see [ADR 0035](0035-explicit-unchecked-builds.md)). Reject a selected
profile or override that leaves checks disabled. Optimization with checks
enabled is compatible.
For the first release use the hosted native C backend on the host target.
Reject cross-target and Wasm modes. Record resolved target tuple and pointer
width, target kind, Zeo version/build identity, and effective configuration.
`usize` and the maximum slice length use the recorded pointer width. Source
selection and compile-time evaluation can also depend on target settings,
so verification is scoped to the selected configuration.

Pin Lean and the full semantic library and proof import closure by reviewed
versions and contents. Run the checker with bounded time, controlled imports
and search paths, and a documented trusted installation. Fail for missing or
wrong Lean, unresolved or unpinned dependencies, invalid generated input,
timeout, checker failure, or an incomplete audit. Use exit 0 for successful
export or successful full validation as appropriate to the command, 1 for a
failed operation and 2 for invalid CLI usage.

Bind validation to an immutable snapshot of the complete consumed inputs. The
manifest and report fingerprint logical identities and bytes of the relevant
source and dependencies (including resolver, compile-time and type inputs),
manifest and lock inputs, effective options and target, compiler identity,
export schema, semantic library and generated definitions, laws, proofs, and
pinned Lean and import closure. Fingerprinting a superset such as the entire
resolved source project is acceptable. Fingerprinting just root source files
is insufficient. Compare current input identities and content again before
publishing success, including file membership and dependency resolution. A
change while checking that makes the live inputs differ from the snapshot
requires a new run. A failed or export-only run cannot leave an earlier
success report presented as its own result. First release rechecks each
request. Publish a `verified` report only after every selected law, witness,
and trust check succeeds and the input identities still match. Report roots,
closure, law IDs and modes, checked dependencies and options, fingerprints,
and permitted and used assumptions.

The output lock serializes runs using the same directory. Once work begins,
`report.json` says `in_progress`. An interruption can leave that state on disk.
A dedicated output directory must be separate from the declared inputs.
Zeo checks the input, laws, proof directory and proof files, package cache,
workspace lockfile, and compile-time files for overlap before replacing a
report or cleaning up a previous workspace. An alias fails without updating
the previous report. Keep imported project sources and dependencies outside
the dedicated output tree as well.
A failed run says `failed` and carries diagnostics. A completed export says
`exported` and leaves proof checking to a later run. Use a `verified` report
from a successful check together with its recorded manifest, model, and
obligations digests. A report describes one run's inputs, so run the check
again after edits. Artifact files can survive a failed or interrupted run.
The report is the final publication step.

The verifier holds the resolved Zeo sources and compile-time text in memory
and feeds captured laws and proof terms to Lean. The project fingerprint
covers all files loaded for the target, including code outside the selected
functions, module membership and import resolution. Package provenance
includes manifests, dependency edges, the workspace lockfile when present,
and integrity-checked published payloads. Projects that need package build
steps or C/C++ header imports require input capture beyond this workflow and
are rejected. The verification command performs a fresh semantic check and
uses no persistent verification cache.

Use a trusted Zeo executable and a trusted official Lean distribution from
the pinned version and commit. The first Lean installation on `PATH` must
include its bundled libraries. Zeo takes a private copy of the checker,
bundled native libraries, and compiled import and elaboration files.
Verification needs scratch space for this copy in the output directory or,
for paths containing a search-path separator, in the system temporary directory.
The report records their SHA-256 digests by installation-relative path.
The proof checker sees only the staged imports and bundled Lean library.
An independent Lean invocation imports the compiled proof module and checks
each generated theorem's origin, exact proposition, and transitive axioms.
Proof inputs permit tactics from the trusted elaboration environment and
reject custom elaborator terms, local Lean option changes, nested verifier
elaboration, and file-backed syntax such as `include_str`, `bv_check`, and
`bv_decide?`.
The same syntax checks apply to law clauses and precondition witnesses before
elaboration. A fact from an external file must be expressed in a captured
law or proof input.

The trusted environment includes the OS and its runtime libraries, the
provenance of the installed tools, and exclusive control of the scratch
workspace. The version probe identifies the pinned release and the
fingerprints bind the bytes used. Authenticating the distribution is the
operator's responsibility. Lean elaboration runs as the invoking user, so
review laws and proof inputs before checking them. The syntax checks rely on
the pinned parsers, macros, elaborators, and tactics to preserve this input
boundary. They provide no operating-system sandbox. Live-input revalidation
compares the captured contents and resolution with fresh observations
before publication. It does not lock all source files against writers,
detect edits already restored to the captured contents, or guarantee that
inputs remain current after the comparison.

**Guarantee.** Lean checked the reported propositions for the exported
checked Zeo functions in the reported input snapshot and under the listed
assumptions. The result applies to the selected source semantics and laws.
It relies on the Zeo loader, resolver, checker and comptime evaluator, the
exporter and its semantic definitions, validation and dependency auditing,
and the pinned Lean kernel, libraries and trusted elaboration environment.
Using the result to reason about a native executable additionally trusts Zeo
C lowering, the C compiler and linker, ABI, runtime, and execution environment
to preserve those semantics. The theorem does not certify a native binary,
foreign caller, machine resource bound, or adequacy of the specification.

The optional [C translation validation](../source-verification.md#validate-selected-emitted-c-functions)
compares actual emitted function definitions against the checked program over
a bounded scalar domain. It records coverage and artifact digests separately
from Lean's audits. It trusts the reviewed C helper contracts and leaves
native compilation and execution trusted.

The optional [restricted x86-64 backend](../source-verification.md#prove-a-restricted-x86-64-backend)
adds a separate Lean audit for one raw leaf function. It binds the
checked function and concrete instruction bytes to a symbolic preservation
theorem over the entire admitted input domain. The target and calling
convention are explicit. Loading and executing the bytes under that
convention are assumptions outside the source-law and backend proofs.

## Examples and qualification

Both `bump` and `reading` are eligible as roots in this source. The conditional
version of the example law could use precondition `True` and permit overflow
at 127. The total law as written requires a successful return for every `x`
less than 127. Changing the postcondition to `toInt result = toInt x + 2` makes
the total law false, with `x = 0` as a counterexample.

```zeo
struct Point {
    x: i8,
    y: i8,
}

enum Reading {
    Missing,
    Number(i8),
    PointValue(Point),
}

fn bump(x: i8) -> i8 {
    return x + 1;
}

fn reading(value: Reading) -> i8 {
    var result: i8 = 0;
    match value {
        Reading.Missing => {
        }
        Reading.Number(x) if x < 127 => { result = bump(x); }
        Reading.Number(x) => { result = x; }
        Reading.PointValue(p) => { result = p.x; }
    }
    return result;
}

fn main() -> i32 {
    if reading(Reading.Number(3)) == 4 && reading(Reading.PointValue(Point { x: 4, y: 5 })) == 4 {
        return 0;
    }
    return 1;
}
```

This source can be checked and run with Zeo. A law can select `count_down`
directly with a loop certificate. Export rejects the call from `with_loop`
even when the caller always passes zero. It also rejects a law on `recursive`
without a recursion measure and the type of `index_value`.

```zeo
fn count_down(n: u8) -> u8 {
    var left = n;
    while left > 0 {
        left -= 1;
    }
    return left;
}

fn with_loop() -> u8 {
    return count_down(0);
}

fn recursive(n: u8) -> u8 {
    if n == 0 {
        return 0;
    }
    return recursive(n - 1);
}

fn index_value(n: isize) -> isize {
    return n;
}

fn main() -> i32 {
    if with_loop() == 0 && recursive(3) == 0 && index_value(7) == 7 {
        return 0;
    }
    return 1;
}
```

Native comparison has a known limit. MSVC rejects the generated C equality
comparison for wide integer literal patterns on `zeo_wide` values. Check
these matches at the source level and omit them from native comparison
until the backend supports them.

Qualify the numeric library against checked Zeo native execution and emitted
C, covering `i1`/`u1`, nonstandard narrow widths, and 64, 65, and 128 bits.
Include signed division with both signs, signed-minimum division versus
remainder, signed right shift, negative and width-sized counts, value
overflow on a valid shift, and exact, truncating, and asserted conversions.
Distinguish a checked-result `None` from a runtime failure. Test evaluation
order with competing failures and short circuiting, and control flow with
guarded patterns, scoped updates, and early returns.

Qualify the exporter with deterministic output, name collisions, transitive
unsupported operations and types, recursion, and foreign boundaries. Qualify
validation with both law modes, a false law, an unsatisfiable precondition,
signature mismatch, missing and shadowed theorems, transitive `sorry` and
unauthorized axioms, and invalidation after changes to each input class.
Exercise failed and incomplete validation and changes during checking. The
release qualification includes the real CLI with the pinned installation from
a fresh checkout and an ordinary build in an environment without Lean.
