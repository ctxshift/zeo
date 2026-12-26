# Verify signed clamp and unsigned average

The [Zeo functions](src/app/algorithms.zeo) and [Lean laws](laws.toml) cover two
checked integer algorithms.

| Function | Admitted inputs | Properties |
| --- | --- | --- |
| `clamp(value, lower, upper)` | Every `i32` triple with `lower ≤ upper` | Successful return equal to `min upper (max lower value)`, within the closed interval. Clamping the result again with the same bounds returns the same value. |
| `average(left, right)` | Every `u32` pair | Successful return equal to `⌊(left + right) / 2⌋`, between the inputs. Swapping the inputs returns the same value. |

The exact-result specifications use decoded, unbounded Lean integers. In
Zeo, the average orders the inputs, subtracts the lower value from the upper
one, divides the difference by two, and adds the lower value back. The
[proof](proofs/law-average.lean) establishes that each intermediate fits in
`u32` and that the result equals the unbounded specification. The
[clamp proof](proofs/law-clamp.lean) checks both branches and the unchanged
interior. The algebraic postconditions call the generated definitions on the
new inputs so that they also require a successful outcome. Each law has a
separate precondition witness.

## Run the native examples

From the repository root, put the Zeo compiler from this checkout on
`PATH` using the [source verification guide](../../docs/guides/source-verification.md).
These commands use the native toolchain and work without Lean.

```sh
mise run toolchain -- zeo run examples/verified-integers/package.toml
mise run toolchain -- zeo test examples/verified-integers/package.toml
```

The demo exits 0 and the test command reports four passing tests. The tests
exercise signed extrema, equal bounds, both sides of an interval, an
interior value, maximum unsigned operands, and rounding in both operand orders.

## Check the proof corpus

From the repository root, install the pinned toolchain and select the integer
suite with the Node version pinned by mise.

```sh
mise run lean:setup
mise run verify:lean -- --only integers
```

The driver runs the real `zeo verify check` command five times. It retains
logs and verifier reports under a new `target/verified-integers-*/` directory.
It prints the directory and returns exit 0 only when both positive checks and
all three rejection checks behave as expected. Use `--zeo` to select a compiler
binary. When invoking `check.ts` directly, use `--output-dir` to place
the run directory elsewhere. To check just the two total laws directly, run
the following command with Zeo on PATH.

```sh
node scripts/dev.ts lean exec -- zeo verify check examples/verified-integers/src/app/algorithms.zeo --laws examples/verified-integers/laws.toml --proofs examples/verified-integers/proofs -o target/verified-integers-total
```

The conditional check proves the exact-result law for every successful return
from the naive `(left + right) / 2`. Its witness admits the pair of maximum
`u32` values, whose addition overflows. The driver changes only the law mode
to `total` for the first rejection.

| Rejection | Checked refutation |
| --- | --- |
| Total naive average | The generated function returns `integerOverflow` on the admitted maximum pair, so there is no successful result. |
| Wrong clamp boundary | Changing the upper comparison from `value > upper` to `value > lower` returns 5 at `clamp(0, -10, 5)`. The specification requires 0. |
| Vacuous average domain | Replacing `True` with `False` leaves the total property provable but makes the witness impossible. |

Each negative term constructs a refutation of its generated obligation and
supplies it where the verifier requires a proof of the original obligation.
The driver requires exit 1, a `failed` report, and a single Lean error showing
that exact type mismatch. An unrelated setup or proof error fails the driver.

The proofs concern the checked source model for the reported host target.
The [verification trust contract](../../docs/guides/source-verification.md#scope-and-trust)
covers source checking, export and Lean. The native runs independently sample
the compiled program's behavior on the host.
