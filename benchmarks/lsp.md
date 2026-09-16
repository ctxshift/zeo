# Language-server performance history

Measure the prebuilt, native release server directly, outside mise, Cargo, VS Code
and C toolchain startup. From the repository root, after packaging the extension:

```sh
python benchmarks/lsp.py --server target/editor/release/zeo-lsp --samples 5 --notes "Describe host load and power conditions"
```

On Windows append `.exe` to the server path. Python 3.10+ is only a measurement
dependency. `--functions` changes corpus size (default 1000); `--output` changes
the report directory. Every run creates a new exclusive JSON file under
`benchmarks/lsp-history/`, including failed runs and their partial samples.
Never overwrite earlier reports. Commit new reports and extend the table below
when measuring a change; regressions belong in history too.
Invalid command-line configuration fails before measurement. Version/metadata
probes have ten-second timeouts; protocol waits have thirty-second timeouts.
Ctrl+C preserves partial results, while a forced process kill cannot. Check the
harness's failure-reporting contract with:

```sh
python -m unittest discover -s benchmarks -p test_lsp.py
```

The deterministic corpus is one 56,851-byte unsaved document: a Unicode comment,
1000 typed functions and a main function, with CRLF line endings. Each sample
starts a fresh process, analyzes the valid corpus, measures current resident
memory, changes one return value to an unresolved name, waits for versioned
diagnostics, then requests and immediately cancels completion. It validates each
response and shuts the server down. There are no imports, packages, generated
schemas or expensive comptime in this corpus; it is a first editor baseline,
not a substitute for the compilation acceptance corpus.

Definitions:

- **Startup:** process creation through the initialize response. Filesystem/OS
  caches are not flushed; this is fresh-process startup, not cold-disk startup.
- **Diagnostics:** full-buffer change send through receipt of its diagnostics,
  including the server's debounce and protocol serialization.
- **Cancellation:** immediate cancellation send through `RequestCancelled`
  acknowledgment. This does not establish when a worker stopped, nor distinguish
  queued from already-running completion. Bounded active computation is covered
  separately by analysis/protocol tests.
- **Memory:** current Windows working set or Linux VmRSS after valid analysis,
  including shared resident pages; not peak memory or whole VS Code memory.

Reports retain individual samples, medians, source/harness/binary SHA-256 hashes,
host/Python metadata, operator notes and the checkout revision/dirty flag.
A prebuilt executable's provenance is its hash; the checkout revision alone
does not prove its source. Compare only matching corpus, harness, host and timing
definitions, and inspect load notes. Windows and WSL are separate series.
Five samples establish a baseline, not statistical confidence or a speed trend.

## Baseline: 0.2.0, 2026-09-16

Same physical desktop, AC power, editor open, no concurrent builds or smoke tests.
Windows exposes 16 logical CPUs; this WSL instance exposes 4. Values are medians.

| Host / raw report | Startup ms | Diagnostics ms | Cancel acknowledgment ms | Resident MiB |
| --- | ---: | ---: | ---: | ---: |
| [Windows 11 x64](lsp-history/2026-09-16T17-21-26.349466+00-00-0aecd9852d8b.json) | 12.13 | 320.09 | 0.129 | 10.97 |
| [Ubuntu 22.04 / WSL2](lsp-history/2026-09-16T17-21-54.284308+00-00-fe9b7a34edc9.json) | 1.39 | 405.18 | 0.345 | 15.98 |
| [Windows, bounded metadata probes](lsp-history/2026-09-16T17-24-40.152679+00-00-3f7e32b898e8.json) | 12.80 | 334.61 | 0.136 | 10.98 |
| [Windows, interruption handling](lsp-history/2026-09-16T17-25-29.812510+00-00-2c1c0a9eb5ba.json) | 12.17 | 331.09 | 0.141 | 10.96 |
| [Ubuntu / WSL2, interruption handling](lsp-history/2026-09-16T17-25-47.777573+00-00-321c0dd93810.json) | 1.54 | 459.99 | 0.253 | 15.84 |
| [Windows, final harness](lsp-history/2026-09-16T17-27-27.802475+00-00-d1bb8fd25841.json) | 13.05 | 324.48 | 0.136 | 10.98 |
| [Ubuntu / WSL2, final harness](lsp-history/2026-09-16T17-27-56.206246+00-00-265a28d7e78c.json) | 1.75 | 467.66 | 0.256 | 15.96 |

All rows measure the same platform binaries and corpus. The harness changed
only to retain metadata/missing-executable failures and interrupted samples; retain those original
runs but start future comparisons from the final harness hash. Differences
between these short repeats are measurement variation, not a compiler change.

The server currently reanalyzes the document after edits. These measurements
make that cost visible; no incremental-analysis performance budget is claimed.
