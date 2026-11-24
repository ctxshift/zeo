---
name: implement-zeo
description: Default workflow for substantive Zeo compiler, language, runtime, stdlib, or tooling issues: single-writer Sol High implementer reused across repair rounds and independent adversarial Astra High reviewer with fresh scoped rechecks.
---

# Implement Zeo

Use a sequential two-model workflow in isolated worktrees. The coordinator owns
scope, Bees state, worktree isolation, handoffs, repair routing, and final
acceptance. Only one implementation or repair writer may modify a worktree at a
time.

Default to `gpt-6.2-sol` (`reasoningEffort: "high"`) for implementation and
`gpt-6.2-astra` (`reasoningEffort: "high"`) for review (or the current Sol High
and Astra High models in the active Codex catalog). Model diversity is part of
this workflow's contract: if two distinct Sol/Astra models are unavailable, stop
and report the constraint instead of collapsing both roles onto one model.

Single-reviewer Astra High is the default for leaf issues. Add a second
cross-vendor reviewer only when explicitly requested or at major ABI, parser, or
codegen milestones.

Preserve persistent Zeo, Cargo, and native toolchain caches; clear a cache only
when the issue's test case explicitly requires a cold state.

## Delegation & Windows guardrails

Apply these rules to every spawned delegate and repair prompt:

- **Isolated worktrees:** Spawn both Sol and Astra via `delegate_task` with
  `isolation: "worktree"` and `mode: "async"`. Keep `.bees/issues.jsonl` clean
  on the coordinator branch while worktrees branch off `HEAD` (never share a
  dirty `.bees/issues.jsonl` across worktrees).
- **Progress watchdog:** On long-running delegates, arm a 12-15 minute timer to
  check child thread activity, post concise progress updates, and restart stalled
  turns instead of blocking silently.
- **No PowerShell deletion commands in Codex:** NEVER run `Remove-Item`, `rm`,
  `del`, or `rmdir` in PowerShell inside Codex delegates (they trigger
  unapprovable interactive prompts even inside a worktree). Put scratch repros
  under gitignored `target/` and delete files/folders via Python
  (`python -c "import pathlib, shutil; ..."`).
- **Windows shell & `libclang`:** Chain dependent PowerShell 5.1 commands with
  `; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` (never `&&`). Set
  `$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'` before C/C++ interop
  commands if another `clang` is on `PATH`.
- **No repair loops in the coordinator:** Route accepted review fixes back to
  Sol's existing session; never run multi-turn edit/compile/Clippy loops in the
  coordinator thread. Keep one coordinator thread per leaf issue (or compact
  between issues).

## Establish the boundary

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

Use a narrow-to-broad verification ladder. During implementation, run the
smallest `mise run test -- ...` selection that can falsify the current edit. Once
the tree is stable, compiler changes require both `mise run test` and
`mise run precommit`; the latter does not run tests. Run separate Python,
editor/LSP, profile, native interop, `.agents/skills/verify-zeo/SKILL.md`, or
benchmark checks when the normal suite omits required coverage. Native compiler
commands go through `mise run toolchain --`. Build the Rust compiler and
configure MSVC outside Zeo benchmark timings, use a new benchmark output
directory, and record required operator notes.

Generate performance samples and expensive shipping-path evidence only after the
relevant tree is stable. Reuse a passing result while its source, generated inputs,
configuration, and environment remain unchanged. If a later edit invalidates a
result, rerun the affected narrow checks and final qualification on the final tree.

Wait for Sol rather than editing concurrently. Cherry-pick (or advance) Sol's
verified commit onto the coordinator branch, verify the diff descends cleanly
from baseline, and **keep Sol's child thread alive** for any repair rounds.

## Astra High adversarial review

Spawn a fresh read-only Astra High delegate (`isolation: "worktree"`) against
the landed candidate commit (`wip(<issue>)`). Preserve independence on round 1:
do **not** pass Sol's summary, reasoning, or test claims. Provide only:

- issue/spec summary, baseline SHA, candidate commit SHA, and exact diff command
  (`git show <sha>` or `git diff <base>..<sha>`);
- governing Zeo docs, ADRs, repository standards, and acceptance criteria;
- an instruction to stay read-only (`git status --short` clean on finish) and to
  follow the Windows/Python guardrails (no `Remove-Item`);
- an adversarial brief covering **Standards** and **Spec**:
  - Build the `zeo` binary once (or drive via `.agents/skills/verify-zeo/SKILL.md`)
    and actively try to break the change with real `zeo check`, `zeo emit-c`,
    `zeo build`, compiled execution, `zeo fmt`, and `zeo-lsp` repros in
    gitignored `target/`.
  - Check `check`/`emit-c`/`build` parity, internal-path diagnostic leaks (e.g.
    `.cpp-generated.zeo`), cache invalidation, ownership/lifetime rules, and
    profile-specific behavior touched by the diff.
  - **Skip re-running the full baseline `mise run test` suite** inside Astra
    (Sol and the coordinator run it); spend review budget on targeted probes and
    edge cases. If a transient Windows file lock blocks Cargo inside a review
    worktree, verify directly against the built `zeo`/`zeo-lsp` binaries over
    CLI/stdio rather than blocking.
  - Every behavioral/Spec finding must be proven by a reproducible failing test,
    repro files under `target/`, exact command, observed output, and expected
    contract output. Keep Standards findings strictly to violated documented
    contracts/standards; drop unverified guesses, style preferences, or
    hypothetical risks requiring future changes.

If review passes on round 1 (`PASS`), skip the repair loop.

## Repair loop (warm Sol repairs + fresh scoped Astra rechecks)

Triage Astra's findings before mutation. Documented-standard and spec defects are
must-fix. Accept judgment calls when they simplify the change or strengthen
evidence without changing requested behavior. Ask the user before accepting a
finding that changes Zeo's requested semantics or materially expands scope.

Keep Sol's session and worktree warm across repair rounds so prompt caches,
codebase familiarity, and Cargo `target/` artifacts stay hot, while spawning a
fresh, diff-scoped Astra delegate for each recheck (matching T3 orchestration
rules and preserving review independence):

1. **Send accepted findings to Sol's existing thread** via `t3_thread_send`
   (`mode: "auto"`, `freshContext: false`). Include each finding's title,
   repro path/command, observed vs. expected output, and exact repair scope,
   instructing Sol to:
   - add red regression test(s) for each behavioral defect;
   - fix only accepted findings in its existing worktree while keeping
     `.bees/issues.jsonl` untouched;
   - on intermediate repair rounds, run affected narrow and regression tests
     (`mise run test -- ...`), `mise run fmt`, and `mise run precommit`,
     skipping a redundant full `mise run test` run (reserving the full suite for
     round 1 and final coordinator qualification on `main`, unless the repair
     alters shared core compiler infrastructure);
   - commit the repair cleanly and report the new commit SHA and observed check
     counts.
2. **Advance the coordinator branch** with Sol's repair commit.
3. **Spawn a fresh read-only Astra High delegate** via `delegate_task`
   (`isolation: "worktree"`, `mode: "async"`). Pass the baseline SHA, previous
   candidate SHA, and repaired candidate SHA (`git diff <prev>..<new>` in the
   context of the issue diff), the prior findings with exact repro specs and
   commands (plus any reusable paths under `target/`), and instructions to build
   `zeo` once, re-run the prior repros, probe adjacent bypasses or regressions,
   and re-evaluate Standards and Spec (skipping full `mise run test`, and using
   built `zeo`/`zeo-lsp` binaries over CLI/stdio if a Windows Cargo file lock
   blocks a harness). Continue withholding Sol's summary, reasoning, and claimed
   check outputs.
4. Repeat until Astra explicitly passes both Standards and Spec.

If Sol reports a concrete blocker with evidence or two repair rounds leave an
accepted finding unresolved, stop Sol's turn and confirm no writer is active
before allowing Astra to apply the unresolved repair cleanly (and note in final
acceptance that final review was no longer independent). Escalate product
decisions or scope expansions to the user.

## Final acceptance

Run final qualification on the coordinator branch after all repairs land (if not
already run identically on the exact final tree):

- Confirm `mise run test`, `mise run precommit`, and any extra required coverage
  (examples, LSP, `.agents/skills/verify-zeo/SKILL.md`, or benchmarks) pass on
  the final tree with zero failures.
- Close the Bees issue with verified evidence (`bees close <id> --reason "..."`,
  and return any parent epic with remaining open children to `open`).
- Apply the `bees-commits` boundary: consolidate `wip` + repair commits +
  `.bees/issues.jsonl` for the leaf issue into ONE clean issue-scoped commit on
  top of the fixed baseline (`git reset --soft <baseline> && git add -A && git commit ...`).
  Keep separate commits for distinct issues and never rewrite shared history.
- Confirm `git status --short` is empty and no stray untracked files or scratch
  directories remain outside gitignored paths.

Report concisely: final commit SHA, Standards and Spec outcomes, repair rounds
(and any reviewer takeover), fixes landed with regression tests, exact observed
test/verification counts, benchmark results where relevant, and any residual
risks. Push only when the user explicitly requests it.
