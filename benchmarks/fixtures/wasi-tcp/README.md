# WASI socket and readiness control

An asynchronous WASI HTTP reactor needs a listening TCP socket, readiness notifications,
and byte streams. This independent Rust guest exercises those services through
WASI 0.2, including a denied bind. Run from the Zeo root with Wasmtime, Python,
and the Rust `wasm32-wasip2` target installed.

```sh
cargo build --locked --release --target wasm32-wasip2 --target-dir build/wasi-tcp-control --manifest-path benchmarks/fixtures/wasi-tcp/Cargo.toml
python benchmarks/fixtures/wasi-tcp/check.py build/wasi-tcp-control/wasm32-wasip2/release/http-wasi-probe.wasm
```

The first invocation expects `AccessDenied` from the default network policy.
The second gives the guest Wasmtime's broad `inherit-network` grant. The
guest chooses IPv4 loopback and an ephemeral port, polls socket and stream
readiness, and serves one HTTP response. The client checks its status and
body. This control isolates the standard host APIs from the BEAM interpreter.
