# Self-hosted release cutover

**Cutover remains on hold.** Rust remains the default compiler and the
independent reference. Keep its sources, release path and historical seed
available through acceptance.

## Prepare and qualify a candidate

1. Record the full candidate commit and prepare one authenticated archive
   per supported host using the [source distribution guide](README.md).
   Keep each original archive alongside its trusted SHA-256.
2. Run the clean offline distribution replay from each archive. Keep the
   complete evidence directories. Windows hosted runs need both the worker
   and controller evidence. On Linux x64 also qualify the release runner
   environment when it differs from CI. Keep that run with the Linux x64
   evidence and include it in the release review.
3. Run [fixed-point qualification](fixed-point.md) after each offline
   install. Preserve the receipts and the raw controls and corpus outputs.
   The two rebuilt compiler generations must each satisfy the strict
   52-observation corpus and agree on the C units and deterministic metadata.
4. Rehearse the published Rust rollback and candidate reactivation on each
   host. Use the install from step 2. Keep the published Rust archive and
   the rehearsal evidence alongside the offline and fixed-point receipts.
5. Have an independent reviewer verify parity against the Rust reference on
   the same full candidate revision. Follow the
   [release gates](../../docs/development/self-hosting.md#release-gates-and-trust).
   Cover positive and negative cases, runtime, interop, verification,
   source tools, editor, SDK consumers, and clean and warm self-build
   performance. Resolve unexplained differences before acceptance.
   Record findings for each category, including supported host and target
   rows, reproducer commands, exact compiler versions and binary digests,
   and locations and digests for retained raw logs. The fixed-point corpus
   supplies convergence evidence for the self-hosted generations.
   Independently verify the Rust comparison and the remaining parity rows.

### Reproduce the native comparison

After fixed-point qualification, use a clean checkout of the archive revision.
Run `mise run release:compare -- REPLAY FRESH_OUTPUT` on each native host.
Linux needs GNU time at `/usr/bin/time`. macOS uses BSD time and Windows uses
the operating system's peak working set counter. Keep the output directory
outside the replay. The task builds the checkout Rust reference and compares
it with the installed Stage 2 compiler. The historical seed stays pinned.

Keep `FRESH_OUTPUT/evidence` for review. Hash each lane's `compiler` image
(`compiler.exe` on Windows) and compare it with `rust_sha256` in `inputs.json`
or `stage2_sha256` in the installation receipt, and with both build records.
Each lane retains the C units and hidden specialization manifests under
`corpus/STEP/emitted/` beside the corresponding `files.json` inventory.
Verify the retained bytes against that inventory before reviewing differences
in unit boundaries, declarations and executable behavior.
Both lanes run the release corpus
and build the same locked compiler sources in iteration mode. Each starts
with a fresh build cache and repeats the command without edits. Both lanes
use 2 GiB and 65,536 entries to keep the compiler working set resident.
This measures warm reuse with adequate capacity, not default eviction behavior. Elapsed
seconds include process startup. Peak resident memory in KiB measures the
compiler process on Windows and can include a child process peak on Unix.
Executable sizes are in bytes. On Linux Arm64 and macOS Arm64, the unchanged
Stage 2 build must reuse every generated object. Reusing generated C alone
does not satisfy this check. Review every difference in `comparison.json`,
including emitted C layout, before signing off. These measurements alone
cannot establish parity for the remaining categories.

After the comparison, keep the Rust binaries in place and run
`mise run release:integration -- REPLAY/active/bin LEAN FRESH_OUTPUT/evidence/integration`.
Supply the pinned Lean executable from the replay. This online maintainer
step needs Clang and libclang for interop and a graphical session for
the pinned VS Code smoke test. On headless Linux use `xvfb-run -a` before
the mise command. Both lanes build and execute C and C++ consumers,
check a law with Lean, exercise the language server over stdio and activate
the packaged extension. Only the self-hosted server provides formatting.
Review the locked standard library consumer and its folded output alongside
the integration records.

Copy each comparison's evidence directory to `EVIDENCE/HOST/comparison`.
After authenticating the index, run
`mise run release:parity -- EVIDENCE INDEX_SHA256` to assemble all categories
for independent review. For performance alone use
`mise run release:performance -- EVIDENCE INDEX_SHA256`. Each command needs
fresh output paths under `parity/`. Neither supplies a review verdict.

Only the C toolchain, SDK and the distribution's documented build tools
belong in the audited bootstrap and install. The compiled tools ship
without a bundled or required Python or Lua interpreter. Use the [repository Node environment](../README.md#installation-boundary) for the maintainer-side rehearsal, fixed-point
qualification and aggregation commands after the audited work.

## Rehearse rollback on a native host

Obtain the host archive from the [published v0.3.5 release](https://github.com/ctxshift/zeo/releases/tag/v0.3.5).
Authenticate it against the published checksum manifest
(`SHA256SUMS` SHA-256
`9168ad65a99737680b5048c8b0dd3561f192e6630c39fb505f720ff138ce9c9f`).
The rehearsal also checks the archive bytes against its checked-in pin.

| Archive | SHA-256 |
| --- | --- |
| `zeo-v0.3.5-linux-arm64.tar.gz` | `101153efcd2d713b0481a33d78f10e7db892b83831a0a5383562d25f2f6c51bd` |
| `zeo-v0.3.5-linux-x64.tar.gz` | `8b8cc70d1038ac9b0949cb1ae689ea0f9002af063138e74a38c4eade18cf412a` |
| `zeo-v0.3.5-macos-arm64.tar.gz` | `3e67e6dcf54822c115eb0a6988c110004acb85fc92989c94f2ff1ddbff32eef6` |
| `zeo-v0.3.5-windows-arm64.zip` | `5d60aece7995e959070f06656df83f2f601173a719e8bb6896fe1d04dd2b7444` |
| `zeo-v0.3.5-windows-x64.zip` | `5ce4e37824ae97016a899cec976b92ed1f2c96891280b71383f10f3c1bff2f8b` |

From the repository root, initialize the host native toolchain. Use
`mise run toolchain --` as below for a local run. On macOS set `SDKROOT`
to the current SDK path using `xcrun --sdk macosx --show-sdk-path`.
Supply the audited source archive digest and the installed candidate's
expected LSP version. Keep the rehearsal on a native filesystem.

```sh
node scripts/dev.ts release rehearse-rollback --host HOST --revision REVISION --archive-sha256 SOURCE_SHA256 --install REPLAY/active --rust-archive PATH_TO_PUBLISHED_ARCHIVE --lsp-version VERSION --output target/rollback-rehearsal
```

The command verifies the installed receipt and binary digests, then copies
the installation into a fresh disposable prefix. It switches that prefix
to the published Rust archive and back. Each image must pass the CLI
check, native build, fixture exit 42, and LSP initialize and shutdown.
At each step it checks the CLI and LSP versions against the expected release
and verifies the installed file inventory. LSP initialization and shutdown each
receive a reply while stdin is open. Keep the whole `evidence` directory
from a format 3 rehearsal, including the interactive transcript, original
JSON-RPC frames, command outputs, and the compiled witness image and its
source for each phase. The shutdown reply must echo a fresh request ID,
and the server must exit after the exit notification while stdin stays open.
The retained image must have a native executable header and a mapped entry
point for that host architecture.
A missing or failed run leaves the gate on hold. Diagnostic outputs from a
failed run remain under the fresh directory.

For an operational rollback, keep a verified Rust prefix and the candidate
prefix side by side. Follow the same smoke checks using the verified Rust
CLI and LSP under their absolute paths. Point the launcher and editor at
that Rust prefix, restart the editor server and verify which executable
each client loaded. Keep the candidate prefix for investigation and repeat
the same checks when reactivating it.

## Assemble and check the evidence

Use this layout and place one directory for each of `linux-arm64`,
`linux-x64`, `macos-arm64`, `windows-arm64`, and `windows-x64` under
`EVIDENCE`.

```text
EVIDENCE/
  index.json
  HOST/
    source.tar
    offline/                     # entire replay/evidence directory
    host-evidence/               # hosted Windows controller directory
    fixed-point.json             # from fixed-point/evidence/
    zeo-v0.3.5-HOST.EXT          # original published Rust archive
    rollback/                    # entire rollback rehearsal evidence directory
  parity/
    review.json
    CATEGORY.json                # structured coverage for all five hosts
    CATEGORY/HOST/CASE/
      candidate.json
      rust.json
```

Retain the rest of the fixed-point evidence with the run for review.
When downloading CI artifacts, preserve the worker and controller
directories separately. Keep the original bytes of receipts, inventories,
and command outputs. The Windows mixed-process checks follow the archived
audit profile, including console controls for archives that declare them.
Run the checker from a repository with the candidate Git commit and its
fixture blobs available locally.

Keep `offline/install.stdout` with the CMake configure command, compiler
identification, and detected compiler path for `stage0`, `stage-bridge`,
`stage1` and `stage2`. All four stages
must agree on the resolved compiler and Ninja. Record the configured and
executed compiler paths in the native tool inventory. If the configured
path is an alias, its inventoried digest must match the resolved compiler.
A bare Linux `CC` such as `cc` or `gcc` describes the compiler choice
in the fixed-point environment. Linux command receipts must positively
select the execution and process events used by the audit. Retain Linux
`replay.exec.txt` and Windows `replay.stderr` through the build so each
shows the inventoried compiler and Ninja executing. macOS retains the
Seatbelt policy and the per-stage configuration evidence.

Create `index.json` from the trusted archive identities and the collected
qualification receipts. The top-level fields are `format` (integer `1`),
`revision` (full Git SHA), and `hosts` (object keyed by the five host names).
Each host row has the following lowercase SHA-256 values.

| Field | Authenticated input |
| --- | --- |
| `archive_sha256` | Candidate source archive digest from the trusted preparation channel |
| `offline_result_sha256` | `offline/result.txt` |
| `installer_receipt_sha256` | `offline/receipt.txt` |
| `native_tools_sha256` | `offline/native-tools.sha256` |
| `fixed_point_sha256` | `fixed-point.json` |
| `host_result_sha256` | `host-evidence/result.txt` with hosted Windows qualification |
| `rollback_sha256` | `rollback/result.json` |
| `parity_rust_sha256` | Independently verified Rust parity reference compiler binary for this host |
| `parity_rust_revision` | Rust reference source revision when recording the historical seed limit |

The independent reviewer supplies `parity/review.json` and its digest
through an authenticated review channel. The review carries `format`
(integer `2`), `revision`, `index_sha256`, `verdict` (`"accepted"` on
approval), and `unresolved_differences` (an empty array on approval).
Its `hosts` object identifies each host's `archive_sha256`,
`installer_receipt_sha256`, `candidate_sha256` from the installer Stage 2
digest, and `rust_sha256` from the authenticated index. A change in the
index or compiler identities requires a new review even at the same
source revision. The `checks` object is keyed by category, each with
`passed` and the `sha256` of the corresponding category JSON.

Each category JSON carries `format` (integer `1`), `revision`,
`category` and `hosts`. Under each host, map the case name to the
shared `input_sha256`, integer `expected_exit`, and
`candidate_record_sha256` and `rust_record_sha256` of the respective
command records. Include all required cases and retain any additional
coverage the independent review needs.

| Category | Required cases on each host |
| --- | --- |
| `positive` | `compile` |
| `negative` | `diagnostics` |
| `runtime` | `execution` |
| `interop` | `c`, `cpp` |
| `verification` | `export`, `proof` |
| `source-tools` | `cli`, `lsp` |
| `editor` | `activation` |
| `sdk` | `consumer` |
| `self-build-performance` | `clean`, `warm` |

Each command record contains the executed `argv` array, `compiler_sha256`,
`input_sha256`, integer `exit`, and the captured `stdout` and `stderr`
strings. Required successful workloads must exit zero. Performance records
also contain `elapsed_seconds` and the resulting `image_sha256`. A build by
the historical Rust seed that reaches its 256-specialization limit records
a separate reason for holding the gate. A comparable successful self-build
is still required. The reviewer checks the command records and retained inputs and resolves
differences in outputs, coverage or performance before accepting.
The gate checks correspondence and completeness of those records. It
does not rerun the parity workload. Authenticate the index checksum
and independent parity review checksum through their trusted channels
before using them.

```sh
node scripts/dev.ts release check-cutover --evidence EVIDENCE --revision REVISION --index-sha256 INDEX_SHA256 --parity-review-sha256 INDEPENDENT_REVIEW_SHA256 --report target/cutover-report.json
```

The command checks all indexed hosts and writes a machine-readable report
to a fresh path. Missing, mismatched or failed evidence yields `hold`
and exit 1. Omit the review argument for an interim hold report while
the independent review is pending. `evidence-complete` means the receipts
and independent review satisfy the automated checks. A separately
recorded maintainer decision controls the compiler default. The hosted
Windows and Linux Arm64 workflows retain rollback evidence alongside
the existing offline and fixed-point artifacts. Native compiler CI runs
the focused evidence checker tests.

## Preserve the seed and trust records

The historical Rust seed is
`b5e698e39a356f5495461ce2b74c758d22140e81`. Its
`Cargo.lock` blob is `7c333fa3b42b2f2ec35a03626caa6dd79917714b`.
Keep the source, Cargo lock and registry checksums, and the Rust and
host toolchain identities. In a fresh seed checkout at the exact SHA,
verify the lock blob with `git rev-parse HEAD:Cargo.lock`, then build
with `cargo build --release --locked --bins`. For reconstruction after
dependency preparation, add `--offline` with the verified locked cache.
Keep the published rollback release `v0.3.5` (commit
`d1699a710474c234e16ef85348c30c487fae3fea`) distinct from the historical
seed and archive its checksum manifest and binaries. See
[reference inputs](../../docs/development/rust-reference.md#historical-seed-inputs) for the
seed's remaining pins.

The initial generated C depends on the seed lineage, Zeo and support
source inputs, and the recorded C toolchain, linker, SDK and build
utilities. Qualification also trusts the evidence tools, host isolation,
and authenticated provenance. A shared defect can survive a fixed point.
Independent trust requires a separately verified source-to-binary chain.

### Recorded qualification

Candidate `218e2c1bb4d86b5702a44760839a20aa76eca682` passed offline installation,
fixed-point qualification and published Rust rollback with reactivation on
all five hosts. Both Windows architectures and Linux Arm64 ran in
[hosted qualification](https://github.com/ctxshift/zeo/actions/runs/53015750524).
Linux x64 ran in WSL2 and macOS Arm64 ran natively. Each rebuilt stage
passed 52 observations per host. The independent Rust comparison remains
open. A new candidate requires fresh receipts.

| Host | Source archive SHA-256 |
| --- | --- |
| Linux Arm64 | `b5736cee333216e278d99a1f30bf90e34378872efaf68e80cfb456e9d83d1257` |
| Linux x64 | `6318ccf2e95f319d30fdc5bd1f2558b2cfa33e3c6874e1cf0ef1e0989b2bafce` |
| macOS Arm64 | `8de8ad66975648984c61c38155a33c25955c05afed1d6262d59c1ce833d0ffba` |
| Windows Arm64 | `881ad7bf702d8e072a1f364e26aaffe620293cf89d0dcc03d259ef496cd9ef00` |
| Windows x64 | `9a6b2787c8495e3b603e2f50108e5506d025e287aaa2a0407699fc49886d4157` |
