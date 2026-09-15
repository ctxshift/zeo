---
name: commit-messages
description: Write or review conventional commit messages with concise imperative subjects and no AI attribution.
---

# Commit messages

Use `type(scope): subject`. Scope is optional unless the repository or tracker
requires it; otherwise name the area touched.

- Type: `feat`, `fix`, `refactor`, `perf`, `style`, `test`, `docs`, `build`,
  `ci`, or `chore`.
- Subject: lowercase, imperative, no trailing period, 50 characters or fewer.
  Describe the resulting behavior or concrete change.
- Default to one line. Add a body only to explain a non-obvious reason or
  constraint that the diff cannot convey. Omit change inventories, test
  reports, and conversational history.
- No AI attribution, co-author trailers, tool or model names, session links,
  or emoji.

```text
feat(resources): expose buffer memory requirements
fix(device): preserve the adapter name
docs(build): explain dependency downloads
```
