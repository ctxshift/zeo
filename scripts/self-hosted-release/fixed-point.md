# Current-release fixed-point qualification

Qualify each candidate revision on Windows x64, Windows Arm64, Linux x64,
Linux Arm64, and macOS Arm64. Start with a successful
[offline distribution replay](README.md#replay-the-distribution-gate) on each
host. Keep its build directory, active installation, and evidence together.
The frozen v1 snapshot has its own qualification procedure.

Use a checkout at the candidate revision with the original fixture bytes.
The hosted Windows checkout disables automatic line-ending conversion to
match the Unix checkouts. Execute from the repository root in the host native
toolchain environment. On Windows open a native MSVC developer shell. On
macOS set the SDK for the native linker with
`export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"`. On Linux use the
same native C compiler as the distribution replay.

```sh
python3 -B scripts/self-hosted-release/qualify-fixed-point.py \
  --replay replay --output fixed-point --host HOST \
  --revision REVISION --archive-sha256 SHA256
```

Use `python` on Windows. Supply Python 3.11 or newer on the maintainer
side. The installed compiler and the audited install and replay have their
own requirements and run before this Python evidence step.

The qualifier checks the declared revision and archive digest against the
installer receipt and identifies the actual producer executables by SHA-256.
It checks the retained installer commands, verifies their recorded file
inventories against the actual Stage 2 and Stage 3 outputs, and requires
both raw inventory files to match the SHA-256 in the installer receipt.
It compares the compiler C units, program header and deterministic
emission metadata.
The metadata binds the input revision, source archive, locked package bytes,
compiler manifest, target, profile, runtime checks and float mode. Each
producer's binary digest is recorded alongside its output inventory.
Separate controls change one C unit, the header, and one valid JSON metadata
field. Each change must be identified by the same comparison used for the
unmodified pair.

The qualifier runs the full strict compiler differential corpus once with
each producer. The fresh lanes use the same executable path, logical work
path, fixtures and installed runtime payload. The supplied cache contains
the offline packages already verified by the distribution. The corpus
uses its existing locked package commands and runs without package hydration.
Each compiler must independently produce all 52 observations with zero
oracle failures. The qualifier also requires strict agreement between the
two lanes. The summary records the raw corpus comparison. Each raw proof
manifest must contain its actual producer digest. Each report must carry
the SHA-256 of that raw manifest and repeat the manifest as its inputs.
The report's outer producer digest, when present, must also match the
actual producer. When the producers differ, the comparison allows only
those validated digest values to differ. All remaining JSON and Lean
bytes must agree. The raw proof outputs remain in evidence, alongside
controls that falsify provenance, change metadata, or alter JSON or Lean
bytes.

Keep `fixed-point/evidence/` alongside `replay/evidence/` for every host.
It contains the summary, per-command receipts, emitted files, proof exports,
and the corrupted files used as controls. Use a fresh output directory for
each attempt. `fixed-point.json` must show `passed: true` for all five
hosts at the candidate revision. Shared oracle failures count as failures
even if the stages agree. Older candidate compilers can return missing
observations when unsupported commands fail before runtime probes start.
The per-lane `corpus_failures` and raw stderr identify those compiler
failures. The harness records preparation and execution errors separately.
The distribution replay receipt must independently satisfy its gate.

The system linker can embed timestamps, build IDs, or other host and
toolchain details in executables. The gate records binary hashes for
provenance, compares native output names and behavior through the strict
corpus, and compares emitted C, headers and deterministic metadata on the
same host. A fixed point demonstrates convergence under the recorded
inputs. Both rebuilt compilers descend from the same frozen bootstrap
compiler and share a native toolchain. A defect or a compromised tool
can reproduce itself across generations and still reach that fixed point.
Independent trust requires evidence from an independently derived compiler
or toolchain and a separately verified source-to-binary chain.
