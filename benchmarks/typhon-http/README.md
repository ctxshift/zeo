# Run Typhon's HTTP benchmark through Cranelift

The benchmark runs the canonical Elixir guest and Typhon's BEAM interpreter
in a freestanding core Wasm module. An optional adapter implements nine
socket imports using WASI 0.2. Neither the compiler nor `zeo-build` links to
the adapter.

Run these commands from the Zeo root. Supply a Zeo executable on PATH, the
locked Typhon packages, Elixir's `elixirc`, uv, Wasmtime and the Rust
`wasm32-wasip2` target. The benchmark driver uses Typhon's existing Python
client (tested at `647926a`) and its usual compiled Elixir dependencies and
guest fixture checkout (tested at `bdd21f3`). It accepts their normal
environment overrides, including `TYPHON_ZEO_ROOT` and `TYPHON_ZIG_ROOT`.
Use a fresh destination for the patched VM source.

```sh
git clone --no-checkout --branch t3/freestanding-wasm-chain https://github.com/ctxshift/typhon-zeo.git build/typhon-http-src
git -C build/typhon-http-src checkout --detach 28e2fb5480f7edc1ee39123eae09c336bd97b7bd
git -C build/typhon-http-src apply ../../benchmarks/typhon-http/typhon-http.patch
zeo build build/typhon-http-src/package.toml --package-cache ../typhon-zeo/.zeo-packages --locked --target wasm32-http --profile shipping --backend direct-wasm -o build/typhon-http.wasm
cargo build --locked --release --target wasm32-wasip2 --target-dir build/typhon-wasi-adapter --manifest-path benchmarks/typhon-http/adapter/Cargo.toml
uv run benchmarks/typhon-http/adapter-check.py
uv run benchmarks/typhon-http/bulk-check.py
uv run benchmarks/typhon-http/wake-check.py build/typhon-http.wasm
uv run benchmarks/typhon-http/driver.py wasi build/typhon-http.wasm
```

Use `core` in place of `wasi` to exercise the same module with sockets provided
by the Python host. Use `native --native-bin PATH` to run a native Typhon CLI.
Each run recompiles the canonical guest with a fresh port and response token
and checks both routes on every request. Defaults match Typhon's four-client
benchmark using a single VM scheduler. Output includes one JSON record per
route and request mode.

### Interpreting a run

`wasi` runs Typhon and the trusted WASI socket component in one Python host,
using a single Cranelift engine and separate Wasmtime stores. The host calls
the fixed component exports through Wasmtime's C API and transfers byte
lists in bulk. This still copies data between memories. `wasi-dynamic` provides
a diagnostic control using the ordinary dynamic component bindings, which
convert payloads one byte at a time in Python. `wasi-pipe` runs the same component as a CLI command
in a separate process and transfers requests and bytes over pipes. For both
paths the adapter receives network access. The host restricts guest bind
requests to the selected port and the adapter binds only IPv4 loopback.

Use Wasmtime CLI **47.0.1** on PATH for the pipe control and adapter check.
The Python scripts pin the same embedding version. To compare throughput and
idle CPU separately, run:

```sh
python benchmarks/typhon-http/compare.py build/typhon-http.wasm --output build/typhon-http-pairs
uv run benchmarks/typhon-http/idle.py wasi-pipe build/typhon-http.wasm --seconds 10
uv run benchmarks/typhon-http/idle.py wasi build/typhon-http.wasm --seconds 10
```

The comparison alternates run order across four pairs, retains each run and
reports median requests per second per route and depth. Each run checks
80,000 responses. Add `--in-process wasi-dynamic` to measure the ordinary
bindings. Timing covers steady-state client traffic after warm-up.
The idle test samples user and system CPU time across the server process
tree after a validated readiness request. A reading of 100% means one fully
occupied logical core. Throughput runs report only the launched process's RSS.

The host provides bytes for named BEAM dependencies. Inside the guest, Typhon
interprets those modules, handles HTTP and schedules Erlang processes. Its
reactor uses nonblocking accept and receive while running. When it runs out
of work, the guest checks the runnable queue, sockets and next timer deadline
before asking the host to wait. The host interrupts a long wait to check for
shutdown at least every 100 ms. The idle test
measures the resulting CPU usage separately from throughput. Fairness under
sustained write backpressure remains unmeasured.

### Windows idle-wait verification

On Wasmtime 47.0.1, the in-process server consumed 0.047 CPU-seconds during
a ten-second idle interval (0.47% of a logical core). The pipe process tree
consumed 0.031 CPU-seconds (0.31%). Earlier ten-second samples with the
polling guest used 9.91 and 11.83 CPU-seconds respectively. Existing and
new connections, guest timers and shutdown woke the server on all four
socket transports.

Three alternating pairs compared the previous polling module and the new
idle-wait module with the same in-process host. Each run validated 80,000
responses. Medians across runs:

| Route and mode | Polling req/s | Idle wait req/s | Polling p99 batch (ms) | Idle wait p99 batch (ms) |
| --- | ---: | ---: | ---: | ---: |
| Plaintext, serial | 6,737 | 6,757 | 0.878 | 0.850 |
| JSON, serial | 6,611 | 6,551 | 0.873 | 0.871 |
| Plaintext, depth 16 | 56,194 | 56,006 | 1.542 | 1.533 |
| JSON, depth 16 | 49,673 | 49,899 | 1.599 | 1.798 |

### Windows loopback baseline before idle waiting

With Wasmtime 47.0.1, Typhon at `56cc511` plus the benchmark overlay, and
four alternating pairs, the median steady-state rates were:

| Guest route and request mode | Separate process (req/s) | In-process (req/s) |
| --- | ---: | ---: |
| Plaintext, serial | 4,184 | 5,575 |
| JSON, serial | 3,625 | 5,364 |
| Plaintext, depth 16 | 49,524 | 52,046 |
| JSON, depth 16 | 40,796 | 40,720 |

Each column covers 320,000 validated responses. One ten-second idle sample
per mode consumed 11.83 CPU-seconds across the pipe process tree and 9.91
CPU-seconds in the in-process tree. The reactor still occupied roughly one
logical core with no incoming traffic. The throughput measurements include
the Python HTTP client, the embedding callbacks and the guest scheduler.
