---
name: verify-native-cache-protocol
description: >-
  Formally verify Zeo's native object reuse, incremental link slot, and atomic
  cache/output publication protocol using TLA+ / TLC. Use whenever changing
  native object caching, dependency closure revalidation, incremental slot PDB
  handling, or atomic output publication in src/workspace/cache/native/,
  crates/zeo-build/src/artifact.rs, or incremental-slot wiring in
  src/workspace/toolchain.rs.
---

# Verify native cache & publication protocol

This skill checks ordering and crash-interleaving properties of Zeo's native build cache, incremental link slot, and output publication protocol with the TLA+ model checker **TLC**.

**Last confirmed in sync with commit:** `63e64c2` (`sync_commit`)

## Check triggers & covered code

Run this check whenever a change touches any file in the coverage table below. First check whether covered files changed after the sync commit:

```sh
git diff 63e64c2 -- src/workspace/cache/native/ crates/zeo-build/src/artifact.rs src/workspace/toolchain.rs
```

| Repo file | Covered functions / logic | Model representation |
| :--- | :--- | :--- |
| `src/workspace/cache/native/objects.rs` | `prepare_objects` (closure check, `verified_digest` check, `compile_many`, `captured_compile_closures`), `verified_digest` | `ObjectMatchesHeader`, `HasVerifiedSidecar`, `CanReuseU1`, `SelectObjects`, `CompileMissed` |
| `src/workspace/cache/native/link.rs` | `link_artifacts` (incremental slot staging, `/PDBALTPATH` target `links/slot-<slot_key>.pdb`, `standalone_pdb`) | `LinkSlot` |
| `src/workspace/toolchain.rs` | `uses_incremental_slot`, `/PDBALTPATH` link argument wiring | `LinkSlot` + `PublishSlotPdb` |
| `src/workspace/cache/native/publish.rs` | `publish_artifacts` (`BeforeFinalValidation`, `install_cached`, `standalone_pdb` write before `publish_image`), `install_cached`, `publish_image` | `FinalValidatePass`, `FinalValidateFail`, `InstallObjRename`, `CrashBeforeSidecar`, `WriteSidecar`, `PublishSlotPdb`, `PublishOutputOk`, `PublishOutputFail` |
| `crates/zeo-build/src/artifact.rs` | `publish_with_permissions` (write temp file, `sync_all` for outputs, rename onto destination) | `WriteSidecar`, `PublishSlotPdb`, `PublishOutputOk`, `PublishOutputFail` |

## Properties checked

| Invariant | Plain-English promise | Harm prevented | Baseline at `63e64c2` |
| :--- | :--- | :--- | :--- |
| `NoUnverifiedCacheReuse` | No build ever reuses a cached object file that lacks a matching `.sha256` sidecar. | Reusing corrupt, truncated, or mid-crash object files after an interrupted build. | **HOLDS** (verified) |
| `SingleSnapshotOutput` | Every published executable links all compiled and reused units from one consistent snapshot of shared headers. | Silent ABI skew / torn executables mixing pre-edit reused objects with post-edit recompiled units. | **FAILS** (known finding) |
| `SlotPdbMatchesOutput` | When a build ends at idle with a published incremental executable on disk, `links/slot-<slot_key>.pdb` still matches that executable's build generation. | Overwriting the active PDB referenced via `/PDBALTPATH` when publishing the new executable fails (e.g., locked `.exe` on Windows), breaking debug symbol matching for the surviving binary. | **FAILS** (known finding) |

## Run the check

Run the full model check (all invariants + deadlock freedom):

```sh
node .agents/skills/verify-native-cache-protocol/scripts/check.mjs
```

Check a single invariant cleanly (for example, to confirm `NoUnverifiedCacheReuse` holds independently of known open findings):

```sh
node .agents/skills/verify-native-cache-protocol/scripts/check.mjs --invariant NoUnverifiedCacheReuse
```

The runner installs/uses pinned `tla2tools.jar@1.7.4` via `mise` (or `$TLA2TOOLS`) and Java 11+ (via `java` on `PATH`, `$JAVA`, or `mise` `java@temurin-25`). Run it with `--invariant` or default config in under a few seconds.

To read every TLC result and shortest counterexample path in plain words — or draw the full Mermaid statechart — inspect [NativeCacheProtocol.tla](spec/NativeCacheProtocol.tla) with `/statechart` (passing [NativeCacheProtocol.cfg](spec/NativeCacheProtocol.cfg) and [view.mjs](spec/view.mjs)).

## Scope, bounds, and assumptions

- **Bounded model:** Models two C compilation units (`U1` and an edited/dirty `U2`) sharing one header `hdr \in {1, 2}`, monotonic header mutation `1 -> 2` once per run, and up to two consecutive builds (`attempt \in 0..2`).
- **Crash & failure points modeled:** Crash between renaming `candidate -> objects/<key>.obj` and publishing `.sha256` inside `install_cached`; final closure revalidation failure; and failure to replace the final output executable (e.g., Windows sharing violation on a running `.exe`) after overwriting `links/slot-<slot_key>.pdb`.
- **Assumptions & exclusions:**
  - Assumes single-process filesystem renames on the same volume are atomic (`publish_with_permissions`).
  - Excludes concurrent multi-process Zeo builds racing in the same cache directory.
  - Excludes C preprocessor/depfile scanning correctness (`src/workspace/toolchain/closure/`) and linker binary internals (`link.exe`/`lld`).
  - Excludes OS page-cache power-loss reordering across `Publication::Cache` entries (`publish.rs` intentionally omits `sync_all` for rebuildable cache files).

## Telling real bugs from modeling errors

When TLC reports a counterexample:

1. Read the step sequence (use `/statechart` if you want a plain-English summary).
2. Map each step to the exact Rust code lines in the coverage table above and check if the guard conditions actually hold in the Rust implementation.
3. **Replay the exact path against the real code** using a targeted temporary test (for example via `build_with_events` in `src/workspace/cache/native/tests.rs` on `Event::ObjectHit` / Windows `share_mode(0)` lock).
   - If the real code reproduces the failure, **it is a real bug** — do NOT weaken the TLA+ invariant or prune transitions to hide it.
   - If the real code rejects or prevents a transition that the TLA+ spec allowed (for example after adding a new check in `publish_artifacts` or closing one of the open findings), then the model drifted from the implementation and should be updated.

## Updating the verification after intentional code changes

1. Update the covered Rust code cleanly.
2. Update [NativeCacheProtocol.tla](spec/NativeCacheProtocol.tla), [NativeCacheProtocol.cfg](spec/NativeCacheProtocol.cfg), and [view.mjs](spec/view.mjs) so every action still corresponds 1-to-1 with real code steps and keeps distinct states under 500 for `/statechart`.
3. Re-run `check.mjs` (and `/statechart`) to confirm the updated property passes AND remains able to fail if its guard is temporarily removed on a scratch copy.
4. Only after confirming the spec matches the new implementation, update the coverage table and move `sync_commit` at the top of this file forward to the verified commit.
