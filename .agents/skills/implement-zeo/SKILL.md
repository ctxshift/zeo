---
name: implement-zeo
description: Run a substantive Zeo compiler or language implementation through a single-writer Sol High implementer and independent Astra High reviewer. Invoke explicitly when the extra model cost is justified.
---

# Implement Zeo

Use a sequential two-model workflow. The coordinator owns scope, Bees state,
worktree safety, handoffs, and final acceptance. Agents share the workspace, so
only one implementation or repair agent may write at a time.

Use `gpt-5.6-sol` with `high` for implementation and `gpt-6-astra` with `high`
for review. Model diversity is part of this workflow's contract. If either model
is unavailable, stop and report the constraint instead of substituting a model.

Keep a timestamped phase ledger from pickup through final acceptance. Record
boundary, implementation, qualification, review, and repair durations. For each
verification command record the tree identity, elapsed time, outcome, and what it
covers. Preserve persistent Zeo, Cargo, and native toolchain caches; clear a cache
only when the issue's test case explicitly requires a cold state.

## Establish the boundary

1. Record the pickup time. Read `AGENTS.md`, run `mise exec -- bees prime`, and
   load the repository skills required by the issue and affected subsystem.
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
contracts, implementation seams, required checks, performance method if any,
pickup time, and pre-existing dirty paths are explicit. Derive missing technical
details from repository contracts; pause for user input only when the remaining
choice changes Zeo behavior or materially expands scope.

## Sol High implementation

Spawn one implementation agent with `model: "gpt-5.6-sol"`,
`reasoning_effort: "high"`, and `fork_turns: "none"`. Give it only the context
needed to work independently:

- repository path, issue ID, objective, acceptance criteria, and governing docs;
- fixed baseline SHA and pre-existing dirty paths;
- the stage/contract map and evidence-backed implementation seams;
- the focused checks, final qualification, and benchmark method;
- an instruction to read `AGENTS.md` and every repository skill it triggers;
- authority to implement, test, update/close the Bees issue with evidence, and
  create the issue-scoped commit;
- an instruction to preserve unrelated work and not push.

The implementer should make the smallest coherent change that satisfies the Zeo
contract. Preserve exact integer semantics, the selected checked or explicitly
unchecked runtime policy, explicit ownership and cleanup rules, deterministic
diagnostics, C11/native boundaries, and cache soundness wherever they are in
scope. Optimization alone never turns checks off. A speedup that reuses an
unproven artifact, compares different runtime-check modes, changes the timed work,
or weakens the oracle is not an accepted optimization.

Use a narrow-to-broad verification ladder. During implementation, run the
smallest `mise run test -- ...` selection that can falsify the current edit. Once
the tree is stable, compiler changes require both `mise run test` and
`mise run precommit`; the latter does not run tests. Run separate Python,
editor/LSP, profile, native interop, or benchmark checks only when the normal
commands omit required coverage. Native compiler commands go through
`mise run toolchain --`. Build the Rust compiler and configure MSVC outside Zeo
benchmark timings, use a new benchmark output directory, and record the required
operator notes.

Generate performance samples and expensive shipping-path evidence only after the
relevant tree is stable. Reuse a passing result while its source, generated inputs,
configuration, and environment remain unchanged. If a later edit invalidates a
result, rerun the affected narrow checks and final qualification on the final tree.

Wait for the Sol agent rather than editing concurrently. Follow up until the
implementation is coherent, verified, closed in Bees, and committed. Its handoff
must name the commit, checks run, unavailable coverage, remaining risks, and the
phase/check ledger. Confirm that the commit descends from the baseline and that
unrelated worktree state is unchanged. Keep the agent available for repairs.

## Astra High independent review

Spawn a fresh review agent with `model: "gpt-6-astra"`,
`reasoning_effort: "high"`, and `fork_turns: "none"`. Preserve independence: do
not pass the implementer's summary, reasoning, confidence, timing ledger, or test
claims. Provide only:

- repository path, issue/spec, baseline SHA, implementation commit SHA, and exact
  baseline-to-commit diff command;
- the governing Zeo docs, ADRs, repository standards, and acceptance criteria;
- an instruction to read `AGENTS.md` and the governing repository standards,
  using the supplied Bees issue/spec rather than rediscovering tracker setup;
- a read-only brief to review Standards and Spec separately, with severity,
  precise changed locations, violated requirements, and actionable findings;
- the Sol agent's canonical task name, reserved for accepted repair findings.

For Standards, review repository conventions, cache/toolchain integrity,
diagnostic quality, C/native portability, test shape, and benchmark validity where
applicable. For Spec, review the issue acceptance criteria and observable Zeo
semantics, including safety checks, ownership/lifetime behavior, invalidation
fan-out, generated artifacts, and profile-specific behavior touched by the diff.

Review is complete when Astra explicitly passes or fails both Standards and Spec,
and every finding cites a changed location plus the violated standard or
requirement. Astra remains read-only during independent review. It may inspect
code, Bees metadata, generated artifacts, and run non-mutating checks, but treats
implementation notes and claimed verification as untrusted.

## Repair loop

Triage findings before mutation. Documented-standard and spec defects are
must-fix. Accept judgment calls when they simplify the change or strengthen
evidence without changing requested behavior. Ask the user before accepting a
finding that changes Zeo's requested semantics or materially expands scope.

Have Astra send accepted findings directly to the existing Sol agent as a
follow-up task. Each finding retains its location, violated requirement, evidence,
and expected result. Instruct Sol to:

1. reopen the owning Bees issue and record the repair plan, or mark it in progress
   if it is still open;
2. add a red regression witness before fixing behavioral defects when a correct
   seam exists;
3. implement only accepted findings while preserving unrelated state;
4. run affected narrow checks, then both required final commands on the stable
   tree plus only omitted required coverage;
5. close the issue with evidence and create an issue-scoped repair commit;
6. inspect the full resulting diff and leave the repository unpushed.

Return the same Astra agent to read-only review after each repair. Provide the
fixed baseline, new `HEAD`, and exact full-range diff command, while withholding
the repair summary and claimed checks. Astra must re-review Standards and Spec,
explicitly disposition every prior finding, and report new findings. Repeat until
both axes pass.

The Sol agent is stuck only after it reports a concrete blocker with evidence or
one targeted repair follow-up leaves an accepted finding unresolved. Stop its turn
and confirm no writer is active before allowing Astra to repair the unresolved
finding. Astra then follows the same Bees, regression-witness, qualification,
commit, and no-push requirements. Record that final review is no longer
independent. Escalate blockers Astra cannot resolve, product decisions, and
authority expansions to the user.

Skip the repair loop when the first review passes.

## Final acceptance

Inspect the complete baseline-to-`HEAD` range, commit list, Bees record, generated
or benchmark evidence, and worktree status. Run only checks still missing for the
final tree. Confirm that:

- the implementation satisfies the issue and the governing Zeo contracts;
- the latest Astra review passes Standards and Spec, or reviewer takeover is
  clearly recorded as non-independent;
- every accepted finding is fixed and every prior finding is dispositioned;
- `mise run test`, `mise run precommit`, and required extra coverage passed or are
  explicitly unavailable;
- benchmark claims compare identical work and preserve raw failures, environment,
  cache state, compiler hash, and timing boundaries;
- commits contain only issue-scoped code, tests, docs, and Bees transitions;
- pre-existing user changes remain untouched.

Apply the `bees-commits` boundary before delivery. Consolidate consecutive,
unshared implementation and repair commits for the same leaf issue into one
closed issue commit. Keep separate commits for distinct completed child issues,
and never rewrite shared history.

Report the final commit SHA, both review-axis outcomes, repair rounds, any reviewer
takeover, fixes made, checks, benchmark results where relevant, residual risks,
and elapsed time from pickup through final acceptance. Distinguish measured
phase/check durations from timestamp estimates. Push only when the user requested
it.
