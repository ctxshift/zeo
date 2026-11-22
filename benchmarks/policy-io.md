# Single-module read-only policy cost

The policy preflight took a median of **337 µs on Windows and 254 µs on
Ubuntu under WSL2**. This is the sum of manifest loading, import validation,
and grant/entry checks in each policy sample. Both hosts then use the same
read-only Wasmtime preopen and run the same guest code. For both I/O metrics
on both platforms, the middle half of paired differences crossed zero.

| Host | Metric | Plain median | Policy median | Median paired change [25th, 75th percentile] |
| --- | --- | ---: | ---: | ---: |
| Windows | Startup (ms) | 2.107 | 2.498 | +0.353 [+0.177, +0.519] |
| WSL2 | Startup (ms) | 4.221 | 4.522 | +0.199 [−0.399, +0.631] |
| Windows | Small files (µs/file) | 148.06 | 149.76 | +1.15 [−4.41, +5.27] |
| WSL2 | Small files (µs/file) | 184.95 | 183.57 | −3.35 [−12.79, +8.48] |
| Windows | Sequential read (MiB/s) | 529.10 | 528.98 | −9.81 [−53.70, +13.30] |
| WSL2 | Sequential read (MiB/s) | 248.52 | 254.90 | +4.97 [−7.48, +15.61] |

### Reproduction

From the repository root, with the selected Wasm SDK and release compiler:

```sh
zeo build benchmarks/policy-io/package.toml --backend direct-wasm --profile shipping -o build/policy-io.wasm
uv run --python 3.12 tools/zeo-policy/benchmark.py build/policy-io.wasm build/policy-results.json
```

Use a fresh JSON output filename for each run. The report preserves raw timings
and artifact identity. Each pair runs plain Wasmtime and the policy path, alternating
order for 40 measured pairs after two warmup pairs. Startup covers the timed
in-process stages through instantiation with a fresh engine and module compile.
It excludes Python process launch and guest entry invocation. The runner times
the actual policy functions. Both cases share compilation, store configuration,
and fuel and memory limits. The recorded run predates the policy runner's
explicit three-function linker; new runs include its cost in instantiation.

Each export warms up once before its measured call. The small workload opens,
reads through EOF, and closes 128 distinct 64-byte files. Reported latency
is the elapsed batch time divided by 128. The large workload opens one 8 MiB
file and reads it through EOF in 16 KiB chunks. Both verify the byte count.
These are warm filesystem-cache workloads using host-local temporary files.

Both runs used Wasmtime 51.0.0 and the same 957-byte guest
(`2d9a8ae03b24ff78f3ede9118eab624785897cdeca74f1fa4838e8a1b285669d`).
Windows 11 used Python 3.12.14 and WSL2 used Python 3.12.9. Runs were
sequential on one machine with ordinary background load. Compare the two arms
within each host. The quartiles describe sample variability.

Keep one linked guest for code sharing the same grants. These measurements
support paying for preflight once at launch and using scoped handles thereafter.
Native execution, isolated instances, memory footprint, and costs of future
per-request network checks need separate measurements.
