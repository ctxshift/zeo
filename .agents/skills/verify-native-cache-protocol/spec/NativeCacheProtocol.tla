------------------------ MODULE NativeCacheProtocol ------------------------
EXTENDS Naturals

VARIABLES
    phase,             \* Protocol stage within the current build or idle
    attempt,           \* Monotonic build number in 0..2
    hdr,               \* Active shared header version on disk (1 or 2)
    cache_u1,          \* Cached object + .sha256 sidecar state for unit 1
    u1_reused,         \* TRUE when unit 1 hit cache during SelectObjects
    sel_u1_hdr,        \* Shared header version baked into unit 1 for this build
    sel_u2_hdr,        \* Shared header version baked into unit 2 for this build
    cand_gen,          \* Build generation linked into the incremental slot
    slot_pdb_gen,      \* Generation stored at links/slot-<slot_key>.pdb
    out_gen,           \* Generation published at the user's output path
    out_u1_hdr,        \* Header version baked into published output for unit 1
    out_u2_hdr,        \* Header version baked into published output for unit 2
    prev_out_gen,      \* Saved previous output generation while slot PDB publishes
    prev_out_u1_hdr,   \* Saved previous unit 1 header for output rollback
    prev_out_u2_hdr,   \* Saved previous unit 2 header for output rollback
    reused_unverified  \* Latches TRUE if a cached object is reused without sidecar

vars == <<
    phase, attempt, hdr, cache_u1, u1_reused,
    sel_u1_hdr, sel_u2_hdr, cand_gen, slot_pdb_gen,
    out_gen, out_u1_hdr, out_u2_hdr,
    prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr,
    reused_unverified
>>

Phases == {
    "idle", "selected", "compiled", "linked",
    "validated", "obj_renamed", "cache_ready", "output_published"
}

CacheStates == {
    "none", "v1_unverified", "v1_verified", "v2_unverified", "v2_verified"
}

TypeOK ==
    /\ phase \in Phases
    /\ attempt \in 0..2
    /\ hdr \in {1, 2}
    /\ cache_u1 \in CacheStates
    /\ u1_reused \in BOOLEAN
    /\ sel_u1_hdr \in 0..2
    /\ sel_u2_hdr \in 0..2
    /\ cand_gen \in 0..2
    /\ slot_pdb_gen \in 0..2
    /\ out_gen \in 0..2
    /\ out_u1_hdr \in 0..2
    /\ out_u2_hdr \in 0..2
    /\ prev_out_gen \in 0..2
    /\ prev_out_u1_hdr \in 0..2
    /\ prev_out_u2_hdr \in 0..2
    /\ reused_unverified \in BOOLEAN

Init ==
    /\ phase = "idle"
    /\ attempt = 0
    /\ hdr = 1
    /\ cache_u1 = "none"
    /\ u1_reused = FALSE
    /\ sel_u1_hdr = 0
    /\ sel_u2_hdr = 0
    /\ cand_gen = 0
    /\ slot_pdb_gen = 0
    /\ out_gen = 0
    /\ out_u1_hdr = 0
    /\ out_u2_hdr = 0
    /\ prev_out_gen = 0
    /\ prev_out_u1_hdr = 0
    /\ prev_out_u2_hdr = 0
    /\ reused_unverified = FALSE

\* Models toolchain.validate_closures for unit 1's stored object closure.
ObjectMatchesHeader ==
    \/ (hdr = 1 /\ cache_u1 \in {"v1_unverified", "v1_verified"})
    \/ (hdr = 2 /\ cache_u1 \in {"v2_unverified", "v2_verified"})

\* Models verified_digest(&cached) reading cached .obj + .sha256 sidecar (objects.rs:98-101, 267-283).
HasVerifiedSidecar ==
    cache_u1 \in {"v1_verified", "v2_verified"}

CanReuseU1 ==
    ObjectMatchesHeader /\ HasVerifiedSidecar

\* Step 1: prepare_objects closure validation + cache object selection (objects.rs:71-116).
\* Unit 2 models the dirty/edited compilation unit so it compiles in CompileMissed (compiled_any = TRUE).
SelectObjects ==
    /\ phase = "idle"
    /\ attempt < 2
    /\ attempt' = attempt + 1
    /\ phase' = "selected"
    /\ IF CanReuseU1
       THEN /\ u1_reused' = TRUE
            /\ sel_u1_hdr' = hdr
            /\ reused_unverified' = (reused_unverified \/ ~HasVerifiedSidecar)
       ELSE /\ u1_reused' = FALSE
            /\ sel_u1_hdr' = 0
            /\ reused_unverified' = reused_unverified
    /\ sel_u2_hdr' = 0
    /\ cand_gen' = 0
    /\ UNCHANGED <<hdr, cache_u1, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr>>

\* Step 2: toolchain.compile_many compiles uncached units using live disk headers (objects.rs:200-245).
CompileMissed ==
    /\ phase = "selected"
    /\ sel_u1_hdr' = IF u1_reused THEN sel_u1_hdr ELSE hdr
    /\ sel_u2_hdr' = hdr
    /\ phase' = "compiled"
    /\ UNCHANGED <<attempt, hdr, cache_u1, u1_reused, cand_gen, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 3: link_artifacts links into incremental slot and targets links/slot-<slot_key>.pdb (link.rs:159-275).
LinkSlot ==
    /\ phase = "compiled"
    /\ cand_gen' = attempt
    /\ phase' = "linked"
    /\ UNCHANGED <<attempt, hdr, cache_u1, u1_reused, sel_u1_hdr, sel_u2_hdr, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 4a: publish_artifacts BeforeFinalValidation checks both captured and reused closures when any unit compiled (publish.rs:30-59).
FinalValidatePass ==
    /\ phase = "linked"
    /\ sel_u1_hdr = hdr
    /\ sel_u2_hdr = hdr
    /\ phase' = "validated"
    /\ UNCHANGED <<attempt, hdr, cache_u1, u1_reused, sel_u1_hdr, sel_u2_hdr, cand_gen, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 4b: publish_artifacts aborts when newly captured or reused closures changed mid-build (publish.rs:37-53).
FinalValidateFail ==
    /\ phase = "linked"
    /\ (sel_u1_hdr /= hdr \/ sel_u2_hdr /= hdr)
    /\ phase' = "idle"
    /\ u1_reused' = FALSE
    /\ sel_u1_hdr' = 0
    /\ sel_u2_hdr' = 0
    /\ cand_gen' = 0
    /\ UNCHANGED <<attempt, hdr, cache_u1, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 5: install_cached renames object into cache before writing .sha256 sidecar (publish.rs:146-154).
InstallObjRename ==
    /\ phase = "validated"
    /\ IF ~u1_reused
       THEN cache_u1' = IF sel_u1_hdr = 1 THEN "v1_unverified" ELSE "v2_unverified"
       ELSE cache_u1' = cache_u1
    /\ phase' = "obj_renamed"
    /\ UNCHANGED <<attempt, hdr, u1_reused, sel_u1_hdr, sel_u2_hdr, cand_gen, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 6a: process crash between object rename and .sha256 sidecar write (publish.rs:155-157).
CrashBeforeSidecar ==
    /\ phase = "obj_renamed"
    /\ phase' = "idle"
    /\ u1_reused' = FALSE
    /\ sel_u1_hdr' = 0
    /\ sel_u2_hdr' = 0
    /\ cand_gen' = 0
    /\ UNCHANGED <<attempt, hdr, cache_u1, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 6b: install_cached writes .sha256 sidecar and publish_image snapshots prior output (publish.rs:157, 254-261).
WriteSidecar ==
    /\ phase = "obj_renamed"
    /\ cache_u1' =
        IF cache_u1 = "v1_unverified" THEN "v1_verified"
        ELSE IF cache_u1 = "v2_unverified" THEN "v2_verified"
        ELSE cache_u1
    /\ phase' = "cache_ready"
    /\ UNCHANGED <<attempt, hdr, u1_reused, sel_u1_hdr, sel_u2_hdr, cand_gen, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 7a: publish_image replaces output before standalone/slot PDB publication (publish.rs:274-281).
PublishOutputOk ==
    /\ phase = "cache_ready"
    /\ prev_out_gen' = out_gen
    /\ prev_out_u1_hdr' = out_u1_hdr
    /\ prev_out_u2_hdr' = out_u2_hdr
    /\ out_gen' = cand_gen
    /\ out_u1_hdr' = sel_u1_hdr
    /\ out_u2_hdr' = sel_u2_hdr
    /\ phase' = "output_published"
    /\ UNCHANGED <<attempt, hdr, cache_u1, u1_reused, sel_u1_hdr, sel_u2_hdr, cand_gen, slot_pdb_gen, reused_unverified>>

\* Step 7b: publish_image fails replacing output (e.g. locked binary); slot PDB was never modified (publish.rs:274-278).
PublishOutputFail ==
    /\ phase = "cache_ready"
    /\ phase' = "idle"
    /\ u1_reused' = FALSE
    /\ sel_u1_hdr' = 0
    /\ sel_u2_hdr' = 0
    /\ cand_gen' = 0
    /\ UNCHANGED <<attempt, hdr, cache_u1, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Step 8a: publish_image writes links/slot-<slot_key>.pdb and its .sha256 sidecar (publish.rs:284-309).
PublishSlotPdbOk ==
    /\ phase = "output_published"
    /\ slot_pdb_gen' = cand_gen
    /\ prev_out_gen' = 0
    /\ prev_out_u1_hdr' = 0
    /\ prev_out_u2_hdr' = 0
    /\ phase' = "idle"
    /\ u1_reused' = FALSE
    /\ sel_u1_hdr' = 0
    /\ sel_u2_hdr' = 0
    /\ cand_gen' = 0
    /\ UNCHANGED <<attempt, hdr, cache_u1, out_gen, out_u1_hdr, out_u2_hdr, reused_unverified>>

\* Step 8b: slot PDB or sidecar publish fails; rollback_published restores prior output and PDB (publish.rs:285-308).
PublishSlotPdbFailRollback ==
    /\ phase = "output_published"
    /\ out_gen' = prev_out_gen
    /\ out_u1_hdr' = prev_out_u1_hdr
    /\ out_u2_hdr' = prev_out_u2_hdr
    /\ prev_out_gen' = 0
    /\ prev_out_u1_hdr' = 0
    /\ prev_out_u2_hdr' = 0
    /\ phase' = "idle"
    /\ u1_reused' = FALSE
    /\ sel_u1_hdr' = 0
    /\ sel_u2_hdr' = 0
    /\ cand_gen' = 0
    /\ UNCHANGED <<attempt, hdr, cache_u1, slot_pdb_gen, reused_unverified>>

\* Environment: concurrent external edit to shared.h while build is not yet done.
MutateHeader ==
    /\ hdr = 1
    /\ ~(phase = "idle" /\ attempt = 2)
    /\ hdr' = 2
    /\ UNCHANGED <<phase, attempt, cache_u1, u1_reused, sel_u1_hdr, sel_u2_hdr, cand_gen, slot_pdb_gen, out_gen, out_u1_hdr, out_u2_hdr, prev_out_gen, prev_out_u1_hdr, prev_out_u2_hdr, reused_unverified>>

\* Terminal stuttering step once max build attempts finish cleanly.
Done ==
    /\ phase = "idle"
    /\ attempt = 2
    /\ UNCHANGED vars

Next ==
    \/ SelectObjects
    \/ CompileMissed
    \/ LinkSlot
    \/ FinalValidatePass
    \/ FinalValidateFail
    \/ InstallObjRename
    \/ CrashBeforeSidecar
    \/ WriteSidecar
    \/ PublishOutputOk
    \/ PublishOutputFail
    \/ PublishSlotPdbOk
    \/ PublishSlotPdbFailRollback
    \/ MutateHeader
    \/ Done

Spec == Init /\ [][Next]_vars

\* Property 1: No build ever reuses a cached object lacking a valid .sha256 sidecar.
NoUnverifiedCacheReuse == ~reused_unverified

\* Property 2: Every published executable builds all units against one consistent header snapshot.
SingleSnapshotOutput == (out_gen > 0) => (out_u1_hdr = out_u2_hdr)

\* Property 3: At idle with a published incremental output, the slot PDB generation matches that output.
SlotPdbMatchesOutput == (phase = "idle" /\ out_gen > 0) => (slot_pdb_gen = out_gen)

=============================================================================
