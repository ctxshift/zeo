# Single-module read-only policy cost

See the [current benchmark procedure](../../docs/policy-io.md).

## Historical Wasmtime measurements

These measurements used the earlier Wasmtime runner. The reproduction
commands above use Node and measure the same workloads with its read-only host.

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

Both runs used Wasmtime 51.0.0 and the same 957-byte guest
(`2d9a8ae03b24ff78f3ede9118eab624785897cdeca74f1fa4838e8a1b285669d`).
Windows 11 used Python 3.12.14 and WSL2 used Python 3.12.9. Runs were
sequential on one machine with ordinary background load. Compare the two arms
within each host. The quartiles describe sample variability.
