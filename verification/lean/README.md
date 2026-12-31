# Checked Zeo semantics in Lean

This Lake package implements the value semantics in the [source verification contract](../../docs/reference/source-verification.md). The package uses the version in [lean-toolchain](lean-toolchain) and has no external Lake packages. The Node installer and the Rust reference checker both read the expected Lean commit from [lean-commit](lean-commit). The ordinary Zeo build and test tasks do not invoke Lean.

## Library

Import `Zeo` and open the `Zeo` namespace to use the model.

- `IntType.i` and `IntType.u` describe logical widths from 1 through 128. `Word ty` holds exactly that many bits. `toInt` decodes the signed or unsigned value for use in laws. `Word.ofInt` encodes modulo the width, so callers must establish range and type when using it for checked literals. `Word.toInt_fits` and `Word.toInt_ofInt` relate the encoding to the type bounds.
- `Word.binary`, `Word.neg` and `Word.shift` take an overflow mode. The corresponding `checkedBinary`, `checkedNeg` and `checkedShift` take already evaluated values and return `Option`. Use `Word.exact`, `Word.assertExact` and `Word.truncate` for integer conversions. For folded conversions use the already checked destination value and flag. Comparisons return `Bool`, and bit operations preserve the input type.
- Use Lean `Bool`, `Unit`, `Option`, records and inductives for the plain values. Record projection and record update implement field access. Lean pattern matching implements variant selection and payload binding. `Option.isSome` and `Option.getD` implement numeric option inspection and selection after operand evaluation.
- `FixedArray` stores a sequence with a statically fixed length. `ReadOnlySlice` stores the contents of a valid stable view and bounds its length by the target's `usize`. Their `get` operations, `FixedArray.set`, and `ReadOnlySlice.sub` return checked bounds failures. Slice laws can use `items` and `length`. See the [first-match proof](../../examples/verified-sequences/proofs/law-search.lean).
- `Memory.Allocation owner α` represents an initialized borrowed stack slot. Its owner index stays fixed when `replace` updates the contents. The checked Zeo bindings identify the live slots and authorize each access. See the [borrowed update proof](../../examples/verified-borrows/proofs/law-update.lean) and the [local borrow rules](../../docs/reference/source-verification.md#local-borrows-and-stack-storage).
- `Eval` sequences operands left to right with `bind`. Store types may change as writes initialize fields. Use `Cell.empty` for an uninitialized leaf and `Cell.ready` after a write. `Cell.read` requires the initialized type. Put partially initialized fields in their own slots and construct the whole record once its fields are available. The translated program chooses slot and field identities and supplies getters, setters, and scope entry and exit mappings.
- `Eval.branch`, `andThen` and `orElse` evaluate only the selected computation. If the two paths have different local initialization states, use `branch` with continuations that produce a common store type. Use `matchOn` to evaluate the scrutinee once, then Lean patterns and `guarded` to choose arms. Pass the same scrutinee to later arms when a guard is false. Keep outer writes in the store leaving the guard or scope.
- `Eval.run` seals a function body into an `Outcome`, preserving the first checked failure and accepting either a normal completion or an explicit return. For a call, sequence arguments with `bind`, invoke the callee with those values, then lift its sealed outcome into the caller. A return or failure during argument evaluation bypasses the call.
- `Law.Satisfies` defines the conditional and total obligations. Use the separate `Law.HasInput` obligation to prove that the precondition can hold. Use ordered products for multiple arguments and `Unit` for a nullary function. [Law examples](tests/Laws.lean) include a total law, a witness for its precondition, and a checked failure that refutes a total law.
- `Loop.Plan` holds the generated prefix, guard and body step, and false-guard continuation. `Loop.Plan.runs` relates an input to its finite outcome. `Loop.Valid` certifies invariant initialization and preservation and strict decrease on each back edge. `Loop.Valid.converges` derives a finite outcome using the certificate and an outcome predicate for terminal steps. See the [counting proof](../../examples/verified-loops/proofs/law-count.lean).

- `Recursion.Step` suspends the generated body at a checked self call and resumes it only after a successful result. `Recursion.Evaluates` relates a suspended computation to its finite outcome. `Recursion.Valid.terminates` uses a certificate of domain preservation and strict decrease to derive a finite outcome. See the [parity proof](../../examples/verified-recursion/proofs/law-odd.lean) and [decrease certificate](../../examples/verified-recursion/proofs/law-odd.recursion.lean).

## Reproduce the checks

From the repository root, install the pinned toolchain and run the live proof
suites with the Node version pinned by mise.

```sh
mise run lean:setup
mise run verify:lean
```

The witness suite runs the Lean proofs and evaluates the [Lean witnesses](tests/Witnesses.lean). It uses the resulting values and failure categories to check [matching Zeo programs](tests/witnesses.zeo) with runtime checks explicitly enabled. It retains the sources, emitted C, executables and logs under `target/lean-witnesses-*/`.

The comparison covers the hosted native iteration profile. It tests selected boundaries and evaluation orders under that configuration. The model and proofs concern the source semantics defined in the package. Native agreement depends on Zeo's lowering, native toolchain and runtime.

## Check generated models

From the repository root, run the witness and law suites with an existing
self-hosted compiler and the pinned Lean toolchain.

```sh
mise run verify:lean -- --zeo PATH --only witnesses,laws --self-hosted-models
```

Omit `--only witnesses,laws` to include the live CLI, integer and parity
suites with the same compiler. Keep `--self-hosted-models` to run without
Cargo. The checkout supplies the Lean semantics unless you override
`ZEO_VERIFY_SEMANTICS`.

The witness suite selects each root with an external law and takes the exported
definitions and names from the model and manifest. It checks the generated
numeric witnesses against native execution and exercises records, variants,
guarded matches, and early return. Its stress program covers twenty guarded
literal arms, a hundred nested checked updates, and a thousand straight-line
checked updates. The suite retains the Zeo inputs, exports, and logs under
`target/lean-export-*/` and `target/lean-witnesses-*/`.

The law suite exports the original demo and each mutated workload, checks the
supplied proof terms through Zeo, and runs the separate totality refutation
against its exported model and obligations. It requires the original rejection
phase and diagnostic for each negative case. Its evidence is under
`target/lean-law-evidence-*/`.

Run `mise run verify:lean -- --only witnesses,laws` for the Rust reference
generators. The reference comparison retains its models and manifest under
`target/lean-export-tests/`.

For focused runner controls, set `ZEO_TEST_COMPILER` to the absolute path
of the self-hosted compiler and run from the repository root. The task builds
the Lean library before checking the exported models.

```sh
mise run test:lean-models
```

## Check laws against generated Zeo definitions

Follow the [source verification guide](../../docs/guides/source-verification.md) for
a runnable example, the pinned installation, and successful and failing checks.
Use the CLI with the same source or package target you would pass to `zeo build`.
Both commands default to the `iteration` profile and require checked, hosted
native semantics. Use `--target` to select a package target and
`--runtime-checks on` to override a profile that disables checks.

```sh
zeo verify export INPUT --laws LAWS.toml -o OUT
zeo verify check INPUT --laws LAWS.toml --proofs DIR -o OUT
```

Use a dedicated output directory. Export writes `Model.lean`,
`Obligations.lean`, the independent translation artifacts, `manifest.json`,
and `report.json` with state `exported`.
It works without a Lean installation. For checking, run `zeo verify check`
through `node scripts/dev.ts lean exec --` or put the pinned distribution
first on PATH. Zeo uses the
distribution's bundled libraries and the semantic modules embedded in its own
binary. It uses a private import directory and discards inherited Lean search
paths. Verify only law and proof inputs you trust to elaborate locally.

The checker regenerates the model and obligations, elaborates every proof and
precondition witness, and checks the expected theorem identities and Lean
assumptions. It also checks the [scalar translation certificates](../../docs/guides/source-verification.md#check-the-translation-of-scalar-definitions)
against `Zeo.CheckedIR`, whose interpreter imports no exporter semantics.
The report records the selected roots and laws, checked closure,
resolved options, module and input hashes, trust boundaries, and axioms used
by the checked theorems. A successful check sets the report state to
`verified`. An operation error exits 1 and records `failed` when the output
directory is usable. Invalid invocation syntax exits 2. After taking ownership
of the output directory, an operation replaces the prior report with
`in_progress` before validation. An interruption can leave that state on disk.

The checker limits discovery and elaboration to 120 seconds in total and
rejects subprocess output larger than 128 KiB per stream. Set
`ZEO_VERIFY_TIMEOUT_MS` to a positive value up to 120000 to shorten the limit.
Run `mise run test:verify` for no-Lean CLI coverage and
`mise run test:verify-lean` to check proof success and rejection with the
pinned distribution.

The [law demo](tests/law-inputs/demo.toml) selects checked Zeo functions by logical source and declaration name. Each signature lists the argument types in order and the result type using the canonical spellings in ADR 0043. The law chooses unique ASCII identifier names for its Lean arguments. `result` is available in `ensures`. Each clause is one Lean term elaborated as `Prop`. The verifier reads each proof term from `law-<id>.lean` and its precondition witness from `law-<id>.witness.lean`. These terms can use Lean's `by` tactics.

For a package target, use the complete logical source identity in the resolved project, including the package key. This also applies to the source portion of a named type such as `<logical-source>#Value`. Preserve package scopes and source filename punctuation. A type `Value` in a standalone `in#put.zeo` is written `in#put.zeo#Value`. Editable package keys are derived from the package name and its path relative to the root package, so moving an unchanged checkout preserves them. Published package keys include the registry and version in their identity. If resolution changes a key, update the law to select the intended source in the new graph.

Review the law and its proofs together. For a nullary function, the witness proves `requires` directly. For other functions, it proves that at least one argument list satisfies the precondition. Check that the precondition also includes the intended inputs and that the postcondition expresses the required result. Conditional laws constrain successful returns, so the demo's division law can hold even though the admitted input always fails. Total laws also require successful completion. Review the definitions and assumptions used in the law and proof under the trust contract in ADR 0043.

From the repository root, use the pinned Lean toolchain and run the reference generated-law checks.

```sh
mise run verify:lean -- --only laws
```

The checks compile the generated model, obligations, and proofs as separate modules. The genuine proofs cover fixed-width arithmetic, a nullary function returning `void`, an enum selected by a multi-argument function, and a conditional law over checked division. Negative cases exercise a false postcondition, a changed Zeo implementation, an unsatisfiable precondition, an ill-typed clause, an unintended binder reference, and trailing input after a clause or proof term. A separate Lean proof refutes the total division law at the input that causes checked failure. The ordinary Rust tests cover bad signatures, unresolved roots, and missing proof inputs without invoking Lean.

The Rust entry points are `Laws::parse`, `export_laws`, and `LawExport::proofs`.
Export produces `Model.lean` and `Obligations.lean` without Lean or a proof
directory. Proof collection produces `Proofs.lean` and retains the exact UTF-8
proof inputs. `LawExport::laws` lists the expected fully qualified proposition
and theorem names. The CLI captures the inputs used by the checker and
revalidates their contents and resolution before publishing success, as
described in ADR 0043.
