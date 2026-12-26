---
name: zeo-docs
description: Assess documentation impact, maintain Zeo's topic index, and write or reconcile living guides, references and architectural decisions.
---

# Maintain the Zeo documentation

Start at the [topic index](../../../docs/README.md). For each changed
behavior, find the page that owns it and search for competing instructions
in the README, site, examples, contributor material and agent skills.
Check claims against the self-hosted implementation, root mise tasks and
focused tests. Label Rust reference coverage explicitly. A proposal or a
passing Rust check alone cannot establish shipped behavior.

## Choose one owner

Use the following outlines for new pages. Link to the owner when another
page needs the same detail. Keep the index organized by reader task.

| Directory under `docs/` | Question | Page outline |
| --- | --- | --- |
| `guides/` | How do I accomplish a task? | Goal, prerequisites, steps, expected output, troubleshooting |
| `language/` | What does this construct mean? | Rule, valid example, rejected case, related rules |
| `reference/` | What inputs and outputs are supported? | Contract, defaults, options, diagnostics, platform limits |
| `development/` | How do I change and verify Zeo? | Prerequisites, root mise commands, evidence, failure recovery |
| `architecture/` | How do components interact? | Responsibilities, data flow, invariants, links to decisions |
| `adrs/` | Why keep this boundary or trade-off? | Use the decision template below |
| `research/` | What has been evaluated? | Question, assumptions, method, results, limitations, sources |
| `releases/` | What shipped in this version? | Features, fixes, breaking changes, compatibility |

Keep the index, core values and machine-consumed bootstrap manifest at
the root. Reserve `archive/` for frozen material with lasting historical
value. Retire superseded checklists after reconciling any remaining facts.
Track pending work in Bees. Keep proposals clearly labeled in research.

## Choose a durable reference

- Never link an ADR to code, including source files, implementation
  directories, snippets hosted elsewhere or specific lines. Explain the
  invariant in the decision and link to related decisions or contracts.
- In guides and references, describe behavior and use a named operation or
  example when readers need a starting point. Avoid line references such as
  a source path followed by a line number. Research may cite lines in a
  fixed third-party revision when the exact excerpt is evidence.
- If a detail matters only at one operation, put the reason beside that
  operation. First ask whether an agent reading the code could easily infer
  it. If so, omit the comment. Prefer a clearer name or expression where
  possible. A hidden lifetime constraint or platform workaround can merit
  a short explanation. Do not turn removed links into routine comments.

## Decision template

Use a stable four-digit number and descriptive slug. Update the decision
in place when its rationale or boundary changes. Explain the constraint
that a reader cannot infer from code. Keep commands in guides, measurements
in benchmark reports, and delivery history in release notes or Bees.
Exclude commit hashes, PRs, tracker IDs, dates of changes and migration
narratives. A decision can require behavior beyond current coverage.
Describe implementation limits in the relevant reference.

```markdown
---
status: accepted
---

# <Decision in plain language>

## Context

<Constraint and applicable core values>

## Decision

<Chosen boundary, its invariant and why it wins over alternatives>

## Consequences

<Costs, limits and how to verify the invariant>
```

## Verify the change

1. Follow inbound links, including heading fragments. Preserve externally
   consumed paths or migrate their consumers together. Regenerate derived
   pages from their sources where a generator exists.
2. Exercise changed examples through root mise tasks with the documented
   compiler. Check expected failures for the intended diagnostic. Identify
   prerequisites and untested hosts explicitly.
3. In the review, report the topics and evidence checked or explain why
   the change leaves public behavior, contributor steps and design intact.
