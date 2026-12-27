# Self-hosting development and qualification

The compiler in [compiler/src](../../compiler/src/) is the implementation under
development. Cargo builds the independent Rust reference and the binaries used
by the existing release workflow. See [bootstrap architecture](../architecture/bootstrap.md)
for the stages and [Rust reference inputs](rust-reference.md) for the pinned
historical comparison input.

## Develop with a self-hosted compiler

Start with an installed candidate from the [offline source distribution guide](../../scripts/self-hosted-release/README.md).
Use the driver and language server from that installation together. Record
their `--build-info` output and retain separate paths for candidate and
reference binaries. See the [compiler package manifest](../../compiler/package.toml)
and [lock](../../compiler/package.lock) for the source inputs.

Run `mise run test -- --compiler PATH` with the existing self-hosted candidate.
Start focused work with the workload that exercises the changed subsystem. The [test
catalog](test-suites.md) identifies the compiler exercised by each lane. Use
the [black-box differential](compiler-differential.md) for CLI, runtime,
interop, WASI, editor and verification comparisons. Start with a focused
suite and filter. Check positive controls and confirm that each negative
case fails with the expected diagnostic.

## Host and output matrix

The [bootstrap index](../bootstrap-snapshot-v1.json) binds the versioned
source inputs and archive identities. Its native distribution hosts are
Windows x64 and Arm64, Linux x64 and Arm64, and macOS Arm64. Linux under WSL2
uses the Linux archives and its own C toolchain and filesystem.

The host matrix qualifies offline native installation. For guest output and
hosted cross builds, use the separate [WASI component](../reference/wasi-components.md)
and [Zig cross-build](../guides/native-cross.md) contracts.

## Release gates and trust

1. Verify each host archive and build offline with exactly its recorded
   source and toolchain inputs. See the [source distribution guide](../../scripts/self-hosted-release/README.md).
2. Use the [fixed-point procedure](../../scripts/self-hosted-release/fixed-point.md)
   to compare the C output and deterministic metadata of the rebuilt stages,
   run the strict corpus, and verify that a deliberate mismatch is detected.
3. Compare the same candidate revision with Rust on the applicable host and
   target rows. Cover positive and negative behavior, runtime, interop,
   verification, source tools, editor and SDK consumers. Measure clean and
   warm self-builds using the [compiler self-build benchmark](../../benchmarks/docs/compiler-builds.md#compiler-self-build).
4. Follow the [cutover and rollback runbook](../../scripts/self-hosted-release/cutover.md)
   to collect authenticated evidence and rehearse the release switch.

Pin the source, package, archive and tool identities for each run. Preserve
raw outcomes alongside normalized comparisons. A successful fixed point
establishes agreement under those inputs. The Rust comparison exercises an
independent implementation, and the rollback rehearsal exercises installation
and launcher selection. Each contributes different evidence.
