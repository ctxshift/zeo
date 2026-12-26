# Lean verification benchmark

Supply Rust `zeo` and self-hosted `zeo-dev` binaries built from the revision
under measurement. Use the pinned Lean installation and run from the repository
root on an idle host. Append `.exe` to both compiler paths on Windows.

```sh
mise run lean:setup
mise run bench:verify-lean -- --rust target/release/zeo --self-hosted target/zeo-dev --output target/lean-timing --samples 3 --notes "Describe background load and power conditions"
```

The task uses the existing Lean resolver, including `ZEO_LEAN_BIN` when set.
It checks the [occupancy example](../../examples/verified-occupancy) with the same
Lean executable and the checked-in property proof and witness on every run.
The verification profile is `iteration` with runtime checks enabled.
Each sample requires a successful `verify check`, matching hashes for the
compiler, Lean executable, source, law set and proofs, and the Lean audit
entries for both source theorems and the translation theorem.
The task accepts a new output directory and defaults to one pair per compiler.
`--timeout` sets the deadline per compiler invocation in seconds (default 300).

Every pair gets its own empty `TMPDIR`, `TMP`, and `TEMP` directory. Cold starts
with no support cache there. Warm repeats the check in a new process using the
same temporary directory and a new proof output directory. The support reuse
counter records whether the warm process found and used cached modules. An
installation with an `Init.olean` smaller than 65,536 bytes uses the
self-hosted snapshot path and compiles support modules on both runs. The task preserves the
temporary and proof output directories. OS page caches remain in their normal
state. The wall clock covers the verifier process
through exit and cleanup. Compiler builds, native toolchain setup, Lean pin
resolution and the benchmark's check of the published report run outside it.

The Rust reference snapshots the Lean installation. The self-hosted verifier
uses a full installation in place and uses a snapshot for small installations
or paths containing the host's path-list delimiter. Inspect snapshot bytes and
the support reuse counter before comparing the warm results.

The task sets `ZEO_VERIFY_TIMINGS=1`. Completed phases emit
`zeo.verify.timings.v1` JSON lines on stderr with elapsed nanoseconds and
phase-specific counters.

| Phase | Measurement |
| --- | --- |
| `snapshot_copy` | Time spent creating the private Lean installation copy and its logical bytes written. The in-place path reports zero bytes. |
| `installation_hash`, `installation_revalidate` | Initial installation scan and file hashing, and the final rescan and hashing. The Rust initial digest reads the copied files. The self-hosted scan combines enumeration and hashing. |
| `support_compile` | Accumulated time for Lean support compile calls, with counts of compiled and reused modules. Rust compile calls also stage their source and check the output. |
| `generated_inputs` | Staging and compiling the generated `Model` and `Obligations` modules. |
| `source_proof`, `translation_proof` | Checking and auditing the source proofs and checked-IR translation proofs, respectively. The translation phase includes compiling its generated input modules. |

The report retains wall times, phase times, counters, executable and fixture
hashes, host metadata and medians by compiler and cache state. Diagnostics and
the actual proof reports are in each sample directory. Wall time also covers
work outside the listed phases, including generating the Lean inputs,
validating the pin, manipulating cache files and publishing verification
artifacts. Compare the phase and wall times on each host with its own baseline.
