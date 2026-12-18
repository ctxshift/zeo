# Checked Zeo semantics in Lean

This Lake package implements the value semantics in [ADR 0043](../../docs/adr/0043-checked-source-verification.md). It uses Lean `leanprover/lean4:v4.24.0` and has no external Lake packages. The source revision pins the library itself. The ordinary Zeo build and test tasks do not invoke Lean.

## Library

Import `Zeo` and open the `Zeo` namespace to use the model.

- `IntType.i` and `IntType.u` describe logical widths from 1 through 128. `Word ty` holds exactly that many bits. `toInt` decodes the signed or unsigned value for use in laws. `Word.ofInt` encodes modulo the width, so callers must establish range and type when using it for checked literals. `Word.toInt_fits` and `Word.toInt_ofInt` relate the encoding to the type bounds.
- `Word.binary`, `Word.neg` and `Word.shift` take an overflow mode. The corresponding `checkedBinary`, `checkedNeg` and `checkedShift` take already evaluated values and return `Option`. Use `Word.exact`, `Word.assertExact` and `Word.truncate` for integer conversions. For folded conversions use the already checked destination value and flag. Comparisons return `Bool`, and bit operations preserve the input type.
- Use Lean `Bool`, `Unit`, `Option`, records and inductives for the plain values. Record projection and record update implement field access. Lean pattern matching implements variant selection and payload binding. `Option.isSome` and `Option.getD` implement numeric option inspection and selection after operand evaluation.
- `Eval` sequences operands left to right with `bind`. Store types may change as writes initialize fields. Use `Cell.empty` for an uninitialized leaf and `Cell.ready` after a write. `Cell.read` requires the initialized type. Put partially initialized fields in their own slots and construct the whole record once its fields are available. The translated program chooses slot and field identities and supplies getters, setters, and scope entry and exit mappings.
- `Eval.branch`, `andThen` and `orElse` evaluate only the selected computation. If the two paths have different local initialization states, use `branch` with continuations that produce a common store type. Use `matchOn` to evaluate the scrutinee once, then Lean patterns and `guarded` to choose arms. Pass the same scrutinee to later arms when a guard is false. Keep outer writes in the store leaving the guard or scope.
- `Eval.run` seals a function body into an `Outcome`, preserving the first checked failure and accepting either a normal completion or an explicit return. For a call, sequence arguments with `bind`, invoke the callee with those values, then lift its sealed outcome into the caller. A return or failure during argument evaluation bypasses the call.
- `Law.Satisfies` defines the conditional and total obligations. Use the separate `Law.HasInput` obligation to prove that the precondition can hold. Use ordered products for multiple arguments and `Unit` for a nullary function. [Law examples](tests/Laws.lean) include a total law, a witness for its precondition, and a checked failure that refutes a total law.

## Reproduce the checks

From this directory, run `lake build` with the pinned Lean toolchain on PATH or selected by Elan. To also compare the model with hosted native execution, run the following from the repository root with Python 3 on PATH.

```sh
mise run build:release
mise run toolchain -- python verification/lean/check.py --zeo target/release/zeo
```

On Windows, pass `target/release/zeo.exe`. The check runs the Lean proofs and evaluates the [Lean witnesses](tests/Witnesses.lean). It uses the resulting values and failure categories to check [matching Zeo programs](tests/witnesses.zeo) with runtime checks explicitly enabled. It retains the sources, emitted C, executables and logs under `target/lean-witnesses-*/`.

The comparison covers the hosted native iteration profile. It tests selected boundaries and evaluation orders under that configuration. The model and proofs concern the source semantics defined in the package. Native agreement depends on Zeo's lowering, native toolchain and runtime.

## Check generated models

From the repository root, generate models through the Rust exporter and run them with the same pinned Lean toolchain.

```sh
mise run test -- --lib verification::tests::generate_comparison_models -- --ignored
mise run toolchain -- python verification/lean/check.py --zeo target/release/zeo --exported target/lean-export-tests
```

Use `target/release/zeo.exe` on Windows. The exporter writes models and a provenance manifest under `target/lean-export-tests/`. The comparison checks the generated numeric witnesses against native execution and exercises records, variants, guarded matches, and early return. Its stress program covers twenty guarded literal arms, a hundred nested checked updates, and a thousand straight-line checked updates.
