---
name: implement-zeo
description: Use for substantive Zeo compiler, language, runtime, stdlib, and tooling issues. Coordinate one Sol High writer, independent parallel Astra High reviews, consolidated repairs, and issue-scoped delivery.
---

# Implement Zeo

The coordinator owns scope, Bees state, worktree isolation, handoffs, repair
routing and acceptance. Use one implementation writer per issue. Reviewers
work independently on the same committed candidate in separate worktrees.

Use the current Sol High model for implementation and Astra High for review
(`reasoningEffort: "high"`). If distinct Sol and Astra models are unavailable,
report the constraint before proceeding.

Preserve persistent Zeo, Cargo, and native toolchain caches; clear a cache only
when the issue's test case explicitly requires a cold state.

## Delegation & Windows guardrails

Apply these rules to every spawned delegate and repair prompt:

- **Isolated worktrees:** Use `delegate_task` with `isolation: "worktree"` and
  `mode: "async"` for each writer and reviewer. Start from the intended commit
  and verify the SHA. Keep local Bees changes in the coordinator checkout.
- **Completion:** Follow the orchestrator's delivery instructions. When completion
  wakes the coordinator, continue independent work without polling or timers.

- **No PowerShell deletion commands in Codex:** NEVER run `Remove-Item`, `rm`,
  `del`, or `rmdir` in PowerShell inside Codex delegates (they trigger
  unapprovable interactive prompts even inside a worktree). Put scratch repros
  under gitignored `target/` and delete a known scratch directory with
  `node -e "require('node:fs').rmSync('target/SCRATCH', {recursive: true, force: true})"`.
- **Windows shell & `libclang`:** Chain dependent PowerShell 5.1 commands with
  `; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` (never `&&`). Set
  `$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'` before C/C++ interop
  commands if another `clang` is on `PATH`.
- **One writer:** Keep substantive repairs with the existing Sol session.
  Handle small follow-ups directly when required by the active harness.
  Never edit concurrently with the writer. Compact between leaf issues.

## Establish the boundary

Apply the [implementation language rule](../../../AGENTS.md#implementation-language)
before choosing files. For each proposed handwritten C addition, identify
the exact operation that must remain native and why. For performance, compare
equivalent Zeo and C implementations with the same safety settings against
the required budget. Keep the calling policy and portable logic in Zeo.

1. Read `AGENTS.md`, run `mise exec -- bees prime`, and load the repository
   skills required by the issue and affected subsystem (including
   `.agents/skills/verify-zeo/SKILL.md` for end-to-end CLI/LSP verification or
   `.agents/skills/verify-native-cache-protocol/SKILL.md` for native cache,
   closure-revalidation, link-slot, or publication protocol changes).
2. Resolve the Bees issue and its acceptance source. When the user names an issue
   that does not resolve, stop and ask rather than inventing a replacement. For
   untracked work, create or attach the issue with `bees-commits`, including epic
   ancestry, before implementation.
3. Record the current `HEAD` as the fixed baseline and inventory pre-existing
   worktree changes. Preserve those changes. If required work overlaps a dirty
   path and ownership cannot be established confidently, stop and ask the user.
4. Trace the requested behavior through the relevant Zeo stages: source loading
   and parsing, checking and diagnostics, comptime/generic specialization,
   generated C, persistent cache and invalidation, native toolchain, runtime, LSP,
   or benchmark harness. Read the applicable language docs, ADRs, tests, and
   `CONTEXT.md` vocabulary. State whether the issue changes the language contract,
   compiler implementation only, or tooling behavior.
5. Map every acceptance item to an implementation seam, a focused regression
   witness, final qualification, and any coverage outside the normal suite. For
   cache or incremental-build changes, include stale-artifact and invalidation
   tests. For codegen or runtime changes, include relevant profiles with checks on
   by default and cover the explicit unchecked mode from ADR-0035 when affected.
   For performance work, read `benchmarks/README.md` and fix the workload, cache
   state, timing boundary, oracle, runtime-check mode, and comparison baseline
   before measuring.

The boundary is complete when the issue/spec, baseline SHA, affected language
contracts, implementation seams, required checks, performance method if any, and
pre-existing dirty paths are explicit. Derive missing technical details from
repository contracts; pause for user input only when the remaining choice changes
Zeo behavior or materially expands scope.

## Incremental compilation review

Apply the [incremental compilation decision](../../../docs/adrs/0044-incremental-compilation.md)
at scope, review and acceptance. Include the expected invalidation boundary
in the writer brief. Assign a reviewer to compare expected and observed work
and verify the owning ADR still matches the design. For a narrow change the
same reviewer can cover this alongside correctness.

Record the workload, compiler identity, host, profile, cache state, command,
clean oracle, reused and recomputed work, and timings in Bees. Use the smallest
representative fixture. Check both a stable result and a changed dependency.
Reject evidence from a harness that bypasses the path being measured. If
reuse is unaffected, record the reason and skip performance runs.

## Sol High implementation

Spawn one Sol High implementation delegate in an isolated worktree starting from
a clean baseline (`fresh` context, no parent review hints beyond the boundary
brief). Give it only the context needed to work independently:

- repository path, issue ID, objective, acceptance criteria, and governing docs;
- fixed baseline SHA and affected subsystem files/seams;
- the stage/contract map, required regression tests, final qualification, and
  benchmark method;
- instructions to read `AGENTS.md` and triggered repository skills (plus the
  Delegation & Windows guardrails above);
- authority to implement, verify, and create clean commit(s) on its worktree
  branch without touching `.bees/issues.jsonl` or pushing.

The implementer should make the smallest coherent change that satisfies the Zeo
contract. Preserve exact integer semantics, the selected checked or explicitly
unchecked runtime policy, explicit ownership and cleanup rules, deterministic
diagnostics, C11/native boundaries, and cache soundness wherever they are in
scope. Optimization alone never turns checks off. A speedup that reuses an
unproven artifact, compares different runtime-check modes, changes the timed work,
or weakens the oracle is not an accepted optimization.

Use a self-hosted compiler built from the candidate revision. Run
`mise run test -- --compiler PATH --case NAME` for relevant smoke cases during
implementation and repair. Add focused CLI, LSP, profile, native interop,
Node or benchmark checks for the affected surface. Use `mise run test:rust -- ...`
for focused Rust-reference cases when the change affects Rust or needs parity
evidence. Use `mise run fmt` for Rust formatting and choose the applicable
[precommit scopes](../../../docs/development/test-suites.md#precommit).
Use `mise run toolchain --` for direct native compiler commands and keep
toolchain setup outside benchmark timings.

Generate performance samples and expensive shipping-path evidence only after the
relevant tree is stable. Reuse a passing result while its source, generated inputs,
configuration, and environment remain unchanged. If a later edit invalidates a
result, rerun the affected narrow checks and final qualification on the final tree.

Wait for Sol rather than editing concurrently. Cherry-pick (or advance) Sol's
verified commit onto the coordinator branch, verify the diff descends cleanly
from baseline, and **keep Sol's child thread alive** for any repair rounds.

## Independent parallel review

For self-hosting and other broad issues, launch three fresh read-only Astra
High reviewers in parallel. Split the acceptance criteria by risk and assign
each item a primary reviewer. For a type checker, use these assignments.

| Review | Questions |
| --- | --- |
| Language semantics | Are inference, conversions, expressions, ordinary calls and patterns correct on valid and invalid inputs? |
| Cross-feature behavior | Do generics, interfaces, specialization, layouts and visibility interact correctly? Which declarations do calls select? |
| Verification and coverage | Does the differential harness detect incorrect outputs, diagnostics and skipped checks? What does the compiler corpus actually exercise? |

Adapt the assignments to the subsystem. A narrow issue with one risk area
needs one reviewer. If capacity is limited, run the independent assignments
in batches before starting repairs.

Give each reviewer the issue, standards, governing docs, baseline and candidate
SHAs, exact diff command, assigned risks and applicable guardrails. Withhold
the writer's reasoning, claimed results and other reviewers' conclusions.
Use distinct ignored scratch directories. Reviewers may reuse read-only binaries
after checking provenance, configuration and digests. Otherwise build once.
Assign expensive checks once and keep full-suite runs with the coordinator.

Use targeted real CLI, native, formatter and LSP probes as applicable. Check
command parity, internal path leaks, cache invalidation, ownership and profiles
where affected. Require separate **Standards** and **Spec** verdicts from each
reviewer. Cite documented rules for standards violations. For behavioral
findings retain the minimal input, exact command, observed and expected results,
source location and contract basis. Report any untested criteria.

## Consolidate and recheck

1. Collect every assigned verdict for the same candidate. If a review is
   incomplete, cover its outstanding criteria before acceptance. Deduplicate
   findings by root cause, retaining distinct repros and passing controls.
   Verify disputed evidence against the governing contract. Fix confirmed
   in-scope defects. Track deferred work separately in Bees. Escalate decisions
   that would change requested semantics or materially expand scope.
2. Send one consolidated repair brief to the existing Sol session using
   `t3_thread_send` with `mode: "auto"` and `freshContext: false`. Include exact
   repros and scope. Require failing regression witnesses, focused checks,
   formatting, precommit and a clean local repair commit. Skip this step when
   no repairs are needed.
3. Advance the coordinator branch. For each affected assignment, launch a
   **fresh** reviewer via `delegate_task` in parallel. Supply the issue baseline,
   previous and new SHAs, repair diff and relevant repros. Replay failures and
   passing controls and probe neighboring behavior. Reopen any other assignment
   whose evidence the change invalidates. Retain unaffected verdicts with
   their reviewed SHA and rationale.
4. Repeat only for outstanding findings. If the same defect survives two
   repairs, reassess the cause and scope before another edit. If a writer
   handoff is necessary, stop the previous writer first and assign independent
   verification to a fresh reviewer. Require Standards and Spec passes for
   every applicable assignment before acceptance.

## Final acceptance

Run `mise run test -- --compiler PATH` on the stable self-hosted candidate,
or reuse its passing self-hosted precommit run on the same tree. Run the
full `mise run test:rust` suite for Rust changes and when reference qualification
requires it. Apply the CI and release gates for affected workflows. Confirm
applicable precommit scopes and additional checks passed on that same tree.
Reuse identical evidence and rerun checks invalidated by later changes.

Close the verified Bees issue with evidence and update its parent according
to `bees-commits`. Consolidate local implementation and repair commits with
only the matching tracker records into one issue-scoped commit. Inspect the
staged diff and final status against the original inventory. Preserve unrelated
changes and never rewrite shared history.

Report concisely: final commit SHA, Standards and Spec outcomes, repair rounds
(and any reviewer takeover), fixes landed with regression tests, exact observed
test/verification counts, benchmark results where relevant, and any residual
risks. Push only when the user explicitly requests it.
