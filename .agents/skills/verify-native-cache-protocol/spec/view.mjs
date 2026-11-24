export const title = "Native Build Cache, Incremental Link Slot, and Output Publication";

export const colors = {
  idle: "tan",
  build: "blue",
  publish: "yellow",
  done: "teal",
  broken: "pink",
};

function isTornSnapshot(v) {
  return v.out_gen > 0 && v.out_u1_hdr !== v.out_u2_hdr;
}

function isPdbMismatch(v) {
  return v.phase === "idle" && v.out_gen > 0 && v.slot_pdb_gen !== v.out_gen;
}

function hasVerifiedCache(v) {
  return v.cache_u1 === "v1_verified" || v.cache_u1 === "v2_verified";
}

export function group(v) {
  if (v.reused_unverified || isTornSnapshot(v) || isPdbMismatch(v)) return "broken";
  if (v.phase === "idle" && v.out_gen > 0) return "done";
  if (v.phase === "idle") return "idle";
  if (v.phase === "obj_renamed" || v.phase === "cache_ready" || v.phase === "pdb_published") {
    return "publish";
  }
  return "build";
}

export function state(v) {
  if (v.reused_unverified) return "Error: unverified object reused";
  if (isTornSnapshot(v)) return "Bug: output mixes old and new headers";
  if (isPdbMismatch(v)) return "Bug: output points to overwritten slot PDB";

  if (v.phase === "idle") {
    if (v.cache_u1 === "v1_unverified" || v.cache_u1 === "v2_unverified") {
      return "Idle (unverified object after crash)";
    }
    if (v.out_gen > 0) return "Published output matches slot PDB and cache";
    if (hasVerifiedCache(v)) return "Idle (verified cache, no output)";
    return "Idle (cold cache)";
  }

  if (v.phase === "selected") {
    if (v.u1_reused && v.sel_u1_hdr !== v.hdr) {
      return "Objects selected (reused unit older than header)";
    }
    if (v.u1_reused) return "Objects selected (hit cached unit)";
    return "Objects selected (cold miss)";
  }

  if (v.phase === "compiled") {
    if (v.sel_u1_hdr !== v.sel_u2_hdr) return "Dirty unit compiled (units saw different headers)";
    return "Units compiled";
  }

  if (v.phase === "linked") {
    if (v.sel_u1_hdr !== v.sel_u2_hdr) return "Linked in slot (mixed unit headers)";
    return "Linked in incremental slot";
  }

  if (v.phase === "validated") {
    return v.sel_u1_hdr !== v.sel_u2_hdr
      ? "Final check passed (missed reused unit skew)"
      : "Final check passed";
  }

  if (v.phase === "obj_renamed") {
    return v.sel_u1_hdr !== v.sel_u2_hdr
      ? "Cache object renamed (mixed build)"
      : "Cache object renamed (sidecar pending)";
  }

  if (v.phase === "cache_ready") {
    return v.sel_u1_hdr !== v.sel_u2_hdr
      ? "Cache verified (mixed build)"
      : "Cache verified";
  }

  if (v.phase === "pdb_published") {
    if (v.sel_u1_hdr !== v.sel_u2_hdr) return "Slot PDB published (mixed build)";
    return v.out_gen > 0 && v.slot_pdb_gen !== v.out_gen
      ? "Slot PDB overwritten (prior output still on disk)"
      : "Slot PDB published";
  }

  return v.phase;
}

export function step(action, from, to) {
  switch (action) {
    case "SelectObjects":
      if (to.u1_reused) return "select cached unit";
      return from.cache_u1 === "v1_verified" && from.hdr === 2
        ? "stale header misses cache, queue compile"
        : "miss cache, queue compile";
    case "CompileMissed":
      return "compile uncached unit";
    case "LinkSlot":
      return "link in incremental slot";
    case "FinalValidatePass":
      return "final check passes";
    case "FinalValidateFail":
      return "final check rejects changed header";
    case "InstallObjRename":
      return "rename object into cache";
    case "CrashBeforeSidecar":
      return "crash before writing checksum sidecar";
    case "WriteSidecar":
      return "write checksum sidecar";
    case "PublishSlotPdb":
      return "overwrite slot PDB";
    case "PublishOutputOk":
      return "publish output";
    case "PublishOutputFail":
      return "output publish fails (locked binary)";
    case "MutateHeader":
      return "shared header edited";
    case "Done":
      return "done";
    default:
      return action;
  }
}
