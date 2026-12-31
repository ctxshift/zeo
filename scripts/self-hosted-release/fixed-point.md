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
node scripts/dev.ts release qualify-fixed-point \
  --replay replay --output fixed-point --host HOST \
  --revision REVISION --archive-sha256 SHA256
```

Use the [repository Node environment](../README.md#installation-boundary) on the maintainer
side. The installed compiler and the audited install and replay have their
own requirements and run before this evidence step.

The qualifier checks the declared revision and archive digest against the
installer receipt and identifies the actual producer executables by SHA-256.
Keep the complete installer log. The qualifier checks that the frozen seed
builds the bootstrap emitter, the emitter produces Stage 1, and the two
full compilers produce Stages 2 and 3 in order. It verifies both generated
C trees against their inventories and requires both inventory files to
match the receipt's `fixed_point_sha256`. The Stage 1 and Stage 2 executable
digests identify the producers and can differ even when the C trees match.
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

## Five-host qualification record

At revision `91a971440a3353b1df87e717a76def1220267be4`, both rebuilt
compilers passed all 52 observations on each host. Within each host, both
raw inventories matched the installer receipt. All generated file bytes
and deterministic metadata agreed. Each run rejected separate changes to
a C unit, a header and the metadata. Both proof cases rejected all six
provenance and content mutations.

| Host | Generated files | Inventory SHA-256 |
| --- | ---: | --- |
| linux-arm64 | 87 | `c5a1718ea4749ea27cb65dec2f6cab2ed505ce5718b705342d19e6581222bcfd` |
| linux-x64 | 87 | `ac8cf45a3df6dd46fbf0f088b8217366e63dba3ae605d8e94d7bcf0e478e0500` |
| macos-arm64 | 87 | `8fcfc5ae637348ade1f8192d68b9f54e78ff49ebae696dacf30eadaa9b3cb713` |
| windows-arm64 | 88 | `7e1b428e41da48e8465fd0d92389378ee02c5cfd23c34767113293ad001e4ea2` |
| windows-x64 | 88 | `94c1c31cd12a8b54bf8a78f66f191460fefc00dbd5981611a8acce71d56c46be` |

Use these digests only for the recorded revision and host. Repeat the
qualification on the final release revision alongside the independent
Rust comparison and rollback rehearsal.
