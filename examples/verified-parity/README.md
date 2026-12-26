# Qualify native contracts and law discovery

This package encodes a Boolean flag as a two-bit wire code. False uses 1
and true uses 2. The ordinary application exercises both round trips and
both branches of a return inside a nested array element.

| Declaration | What the proof checks |
| --- | --- |
| `next_code` in [the encoder](src/encode/flag.zeo) | An input satisfying the explicit `requires(value <= 1)` exists. For every admitted input, checked execution returns successfully and satisfies `ensures(result == value + 1)`. |
| Call to `next_code` in `encode.flag` | The actual argument satisfies the callee's requirement on every path reaching the call. |
| `inline_bit_is_binary` | The inline law checks the range of the file-private `bit` for both Boolean inputs. |
| `paired_true_bit` | The [paired file](src/encode/flag_law.zeo) can call that same file-private function. |
| `flag_round_trip` | The [roundtrip target](src/laws/roundtrip/check.zeo) explicitly imports the encoder and decoder and calls their public functions for both flag values. |
| `flag_wire_codes` | The [wire target](src/laws/wire/check.zeo) checks both wire codes against a [verification-only specification module](src/wire_spec/codes.zeo), using the same public encoder and decoder. |

## Run from a clean checkout

Install the repository's [development prerequisites](../../docs/contributing.md).
Build Zeo from this checkout using the default Cargo target directory. Start
with Lean off `PATH`.

```sh
mise trust
mise install
mise run build:release
```

The qualification script uses the Node version pinned by mise. It first
typechecks the app, builds with runtime checks on, executes the built binary,
and runs the package tests. It also
checks the production module graph and compares all emitted C units byte
for byte against a copy stripped of contracts, laws and the proof-only
module. It exports laws and contracts without Lean. Install the
[pinned Lean 4.24.0 distribution](../../docs/source-verification.md#export-supply-a-proof-and-check-it)
and pass its `bin` directory for the second stage. The script adds that
directory to the child environment after the ordinary checks and exports.

On POSIX, with `LEAN_BIN` set to the extracted distribution's `bin`:

```sh
mise run toolchain -- node examples/verified-parity/qualify.ts --zeo target/release/zeo --out target/verified-parity --lean-bin "$LEAN_BIN"
```

On Windows, set `$leanBin` to that directory and run:

```powershell
mise run toolchain -- node examples/verified-parity/qualify.ts --zeo target/release/zeo.exe --out target/verified-parity --lean-bin "$leanBin"
```

Choose a new output directory for each run. Omit `--lean-bin` for the native
and export stages alone. Add `--crlf` to replay qualification with CRLF
package inputs. Command logs and the verifier's manifests, reports and Lean
artifacts stay in the output directory.

## Read the evidence

- The executable exits 0 and three named tests pass. The array probe
  returns 17 and 0 from the two branches of its first element. The
  remaining elements index past a one-element array. Checked native
  execution confirms both early returns bypass those accesses.
- The ordinary target loads only `app`, `encode` and `decode`. The three C
  units match the stripped copy, including the implementation that had
  the contract. The proof-only specification and both law target roots
  are absent from the production graph.
- `checked-laws/report.json` records four distinct laws and eight audited
  theorems, one property and one input witness per law. The default suite
  discovers each declaration once from the selected app and the two law
  targets. `checked-contracts/report.json` records three audited theorems
  for the requirement witness, the total guarantee and the direct call.
- The control copy first changes the round-trip equality to inequality.
  Lean rejects the false law and Zeo locates its `ensures` clause. The
  other control passes 2 directly to `next_code`, so Lean rejects the
  caller obligation and Zeo points to that call. Both commands exit 1
  with a failed report.

The script stages the [saved proof terms](proofs/) under the filenames
derived from the exported logical source and declaration identities. The
generated names are listed in `manifest.json`. The verifier emits the exact
obligations in `Obligations.lean`.

## Scope and trust

The checker uses the written requirements and guarantees. It does not infer
contracts or add native runtime contract checks. The direct-call obligation
covers call sites in the selected checked program. A caller outside that
program gets no guarantee from this run. The example uses checked hosted
native semantics, acyclic scalar calls and a total contract. The full
[verified subset](../../docs/adr/0043-checked-source-verification.md#supported-checked-constructs)
and its resource limits govern other programs. Each proof check has a
120-second Lean deadline and a 128 KiB output limit per captured stream.

The proof audit in `theorem_axioms` checks the source obligations. The
separate `translation_theorem_axioms` audit certifies ten law definitions
and three contract definitions. It compares covered scalar
definitions against the independent checked IR interpreter, over at most
eight total input bits per function. The manifest lists coverage and any
excluded definitions. The returning-array probe is a native regression
outside the exported proof closure. The scalar certificates cover the
checked IR to Lean translation. The native executions provide concrete
evidence about the C path.

The conclusions rely on Zeo's checker, resolver, compile-time evaluation,
exporter and semantic library, the input and theorem audits, and the
pinned Lean kernel and elaboration environment. Applying source results
to native execution additionally relies on Zeo's C generation, the C
compiler and linker, ABI, runtime and host environment.
