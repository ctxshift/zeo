---
name: bees-commits
description: Organize and commit Bees work with epic ancestry and issue-scoped closure. Read when creating, starting, pausing, handing off, or committing a Bees issue.
---

# Committing Bees work

Read [task-commits](../task-commits/SKILL.md) for the shared implementation,
verification, and staging workflow. Run `bees prime` for the current CLI
workflow. Apply these tracker-specific rules within that workflow.

## Never manually edit the issue JSONL

**Never manually edit or rewrite `.bees/issues.jsonl`.** Use Bees CLI commands
for every tracker change and let Bees generate its export. Read-only inspection
is allowed.

This prohibition includes scripts, patches, reserialization, encoding or ordering
normalization, and copying Git versions over the working file. Do not modify the
Bees database directly as a workaround. If corruption is suspected, preserve the
evidence and diagnose it; use supported Bees commands for any repair.

**Selective staging and committing are allowed** when splitting accumulated
changes into issue-scoped commits. Use Git patch/hunk staging to select existing
Bees-generated changes, preserving complete JSONL records and their exact text.
Leave unrelated changes unstaged and the working file untouched. Selecting
existing changes does not permit inventing or modifying record contents,
reserializing records, or reordering the file or staged records. Inspect the
staged diff before committing.

## Epic ancestry

Every non-epic issue must reach an epic through `parent-child` links, including
follow-ups and closed or deferred work. Select an appropriate existing epic or
descendant before creating an issue; create a suitably scoped epic first when
none fits. Immediately attach each new issue before starting other work:

```text
bees dep add <issue-id> <parent-id> -t parent-child
```

Include the parent link with the issue's tracked changes. Before committing or
handing off, verify that every non-epic record reaches an epic without missing
parents or cycles. Blocking and related links do not establish ancestry.

## Commit scope

Use the issue ID as the conventional-commit scope:

```text
feat(<issue-id>): bind indirect draws and dispatches
fix(<issue-id>): wait for the final present
```

Keep concrete Bees issue IDs in tracker records and commit messages. Persistent
documentation (README, ADRs, research, and other docs), code, and comments must
describe behavior or decisions without issue numbers. Link to relevant
documentation sections when context is needed; use placeholders in workflow
examples.

For each issue:

1. Mark it in progress when starting.
2. Close the issue before staging the final implementation commit. Include
   its tracked Bees changes, including the closure, alongside the code,
   tests, and documentation that complete it.
3. Inspect the staged tracker diff as well as the source diff. Follow the
   JSONL rule above when organizing issue-scoped commits. Keep generated
   databases and indexes untracked.
4. Commit with `type(issue-id): subject`, then begin the next issue.

## Active work and commit boundaries

`in_progress` means an owner is actively implementing or verifying the work.
It does not mean assigned, partly implemented, or planned for later. A leaf
issue has no child issues; apply these rules recursively to larger tasks.

- **Leaf issues:** the completed implementation commit includes the issue's
  closure. Starting work may change the local tracker to `in_progress`, but
  that intermediate status does not need its own commit.
- **Several steps:** if steps are independently useful and reviewable, make
  them child issues before committing. Each child closes with its own
  implementation commit, using that child's ID as scope. If the steps only
  make sense together, keep them as one leaf issue and one commit.
- **Temporary commits:** consecutive local commits for the same leaf may
  temporarily record `in_progress` while work continues immediately. Before
  sharing the completed series, consolidate them into one completed commit
  or organize them as completed child issues. If interrupted before that is
  possible, apply the pause rule below and identify the local series as
  unfinished in the handoff. Do not rewrite shared history without
  authorization.
- **Parents and epics:** may be committed as `in_progress` while at least one
  descendant is actively being worked. Unfinished children alone are not
  enough. Close the parent with the final completing child's commit once
  all children and the parent's acceptance criteria are satisfied. Represent
  any remaining integration or verification work as a child issue.
- **Pausing or switching work:** return unfinished issues owned by this worker
  to `open`, with a short note describing completed work, the next step, and
  any blocker or dependency. Update affected parents if no descendant remains
  active. A handoff may preserve `in_progress` only when another owner is
  actually continuing it. Do not reset another worker's active issues.

Before each commit and handoff, check that every included `in_progress`
record has an active owner and satisfies the leaf or parent rules above.
Keep pause notes and parent transitions with the related task changes;
they are not a reason to create routine tracker-only commits. If work pauses
before a coherent commit exists, preserve the partial work and corrected
tracker state locally and report it in the handoff. Do not close incomplete
work just to produce a clean commit.

A completed issue's closure belongs in its implementation commit, never in
a separate tracker-only follow-up commit. If a commit attempt fails, retain
the closure with the implementation changes and retry them together.
