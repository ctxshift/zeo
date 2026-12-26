# Language-server performance history

See the [current benchmark procedure](../../docs/lsp.md).

## Baseline: 0.2.0, 2026-09-16

Same physical desktop, AC power, editor open, no concurrent builds or smoke tests.
Windows exposes 16 logical CPUs; this WSL instance exposes 4. Values are medians.

| Host / raw report | Startup ms | Diagnostics ms | Cancel acknowledgment ms | Resident MiB |
| --- | ---: | ---: | ---: | ---: |
| [Windows 11 x64](../named-reports/lsp/2026-09-16T17-21-26.349466+00-00-0aecd9852d8b.json) | 12.13 | 320.09 | 0.129 | 10.97 |
| [Ubuntu 22.04 / WSL2](../named-reports/lsp/2026-09-16T17-21-54.284308+00-00-fe9b7a34edc9.json) | 1.39 | 405.18 | 0.345 | 15.98 |
| [Windows, bounded metadata probes](../named-reports/lsp/2026-09-16T17-24-40.152679+00-00-3f7e32b898e8.json) | 12.80 | 334.61 | 0.136 | 10.98 |
| [Windows, interruption handling](../named-reports/lsp/2026-09-16T17-25-29.812510+00-00-2c1c0a9eb5ba.json) | 12.17 | 331.09 | 0.141 | 10.96 |
| [Ubuntu / WSL2, interruption handling](../named-reports/lsp/2026-09-16T17-25-47.777573+00-00-321c0dd93810.json) | 1.54 | 459.99 | 0.253 | 15.84 |
| [Windows, final harness](../named-reports/lsp/2026-09-16T17-27-27.802475+00-00-d1bb8fd25841.json) | 13.05 | 324.48 | 0.136 | 10.98 |
| [Ubuntu / WSL2, final harness](../named-reports/lsp/2026-09-16T17-27-56.206246+00-00-265a28d7e78c.json) | 1.75 | 467.66 | 0.256 | 15.96 |

All rows measure the same platform binaries and corpus. The harness changed
only to retain metadata/missing-executable failures and interrupted samples; retain those original
runs but start future comparisons from the final harness hash. Differences
between these short repeats are measurement variation, not a compiler change.

The server currently reanalyzes the document after edits. These measurements
make that cost visible; no incremental-analysis performance budget is claimed.
