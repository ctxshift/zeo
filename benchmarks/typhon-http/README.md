# Run Typhon's HTTP benchmark through Cranelift

The benchmark runs the canonical Elixir guest and Typhon's BEAM interpreter
in a freestanding core Wasm module. An optional adapter implements eight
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
git clone --no-checkout ../typhon-zeo build/typhon-http-src
git -C build/typhon-http-src checkout --detach 56cc511
git -C build/typhon-http-src apply ../../benchmarks/typhon-http/typhon-http.patch
zeo build build/typhon-http-src/package.toml --package-cache ../typhon-zeo/.zeo-packages --locked --target wasm32-http --profile shipping --backend direct-wasm -o build/typhon-http.wasm
cargo build --locked --release --target wasm32-wasip2 --target-dir build/typhon-wasi-adapter --manifest-path benchmarks/typhon-http/adapter/Cargo.toml
python benchmarks/typhon-http/adapter-check.py
uv run benchmarks/typhon-http/driver.py wasi build/typhon-http.wasm
```

Use `core` in place of `wasi` to exercise the same module with sockets provided
by the Python host. Use `native --native-bin PATH` to run a native Typhon CLI.
Each run recompiles the canonical guest with a fresh port and response token
and checks both routes on every request. Defaults match Typhon's four-client
benchmark using a single VM scheduler. Output includes one JSON record per
route and request mode.

### Interpreting a run

The WASI path uses Wasmtime's Python embedding for Typhon and a second
Wasmtime process for the trusted socket adapter. The adapter receives the
CLI's broad network grant. The wrapper restricts guest bind requests to the
selected port and the adapter binds only IPv4 loopback. The separate
process lets this experiment use standard WASI sockets without changing core
Wasm code generation. Each socket operation crosses a pipe and stream data
is copied. Reported process RSS excludes the adapter.

The host provides bytes for named BEAM dependencies. Inside the guest, Typhon
interprets those modules, handles HTTP and schedules Erlang processes. Its
reactor retries nonblocking accept and receive on scheduler passes. Throughput
under load does not establish idle CPU consumption, fairness under write
backpressure or the cost of an in-process WASI host.
