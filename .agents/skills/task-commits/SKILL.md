---
name: task-commits
description: Make small, task-focused commits while implementing a sequence of changes. Read before starting multi-task work or separating accumulated changes into commits.
---

# Task-focused commits

Make each commit a reviewable step toward one task. Keep its implementation,
tests, and directly related documentation together. Follow the repository's
verification rules and read [commit-messages](../commit-messages/SKILL.md)
when writing the message.

1. Choose a bounded task and its completion criteria before editing. Split
   large work into independently reviewable steps with clear dependencies.
2. Implement and verify that step. Each commit should build and pass the
   relevant checks without relying on later uncommitted changes.
3. Inspect the working tree and stage only changes belonging to that step.
   Check the staged diff, including partial files and new files. Use bulk
   staging only after confirming every included change belongs to this step.
4. Commit at the completed step boundary, before implementing the next task.
   Several commits may serve one task when each is coherent; keep unrelated
   tasks in separate commits.

A small commit is defined by one purpose, not a line-count limit. A necessary
prerequisite refactor may land separately when it preserves behavior and can
be reviewed independently.

When changes have accumulated, preserve the work, separate it by task and
dependency order, and verify each reconstructed commit on its own. Keep other
contributors' changes out of the staged diff. Resume new implementation once
the completed work has been committed.
