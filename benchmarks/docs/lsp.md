# Language-server benchmark

Supply a prebuilt native release server. The measurement starts with the server
subprocess and excludes tool setup, building and VS Code startup.

```sh
mise exec -- node benchmarks/src/lsp/lsp.ts --server target/editor/release/zeo-lsp --samples 5 --notes "Describe host load and power conditions"
```

On Windows append `.exe` to the server path.
Use `--functions` to change the default corpus size of 1000 functions and
`--output` to select a report directory. By default the runner creates new
JSON files in `artifacts/benchmarks/lsp/`, including failed runs and their partial
samples. Selected baselines are linked from the
[measurement history](../evidence/observations/lsp.md).
Invalid command-line configuration fails before measurement. Version/metadata
probes have ten-second timeouts. Protocol waits have thirty-second timeouts.
Ctrl+C preserves partial results, while a forced process kill cannot. Check the
harness's failure-reporting contract with:

```sh
mise exec -- node --test benchmarks/tests/harness/test_lsp.ts
```

The deterministic corpus is one 56,851-byte unsaved document: a Unicode comment,
1000 typed functions and a main function, with CRLF line endings. Each sample
starts a fresh process, analyzes the valid corpus, measures current resident
memory, changes one return value to an unresolved name, waits for versioned
diagnostics, then requests and immediately cancels completion. It validates each
response and shuts the server down. The corpus isolates a loose editor buffer
from imports, packages, generated schemas and expensive comptime. The
[compilation corpus](acceptance.md) exercises those compiler workloads separately.

- Startup measures process creation through the initialize response. Filesystem
  caches stay in their normal state.
- Diagnostics measure the full-buffer change send through receipt of its diagnostics,
  including the server's debounce and protocol serialization.
- Cancellation measures the immediate cancellation send through the
  `RequestCancelled` acknowledgment. Use analysis and protocol tests for
  bounded active computation. This benchmark checks acknowledgment regardless
  of whether completion starts before cancellation.
- Memory is current Windows working set or Linux VmRSS after valid analysis,
  including shared resident pages. It covers the server process at one point.

Reports retain individual samples, medians, source/harness/binary SHA-256 hashes,
host and Node metadata, operator notes and the checkout revision/dirty flag.
Use the binary hash to identify the measured executable. Compare matching
corpus, harness, host and timing definitions, and inspect load notes. Windows
and WSL are separate series. The five-sample median describes this baseline.

See the [historical measurements](../evidence/observations/lsp.md).
