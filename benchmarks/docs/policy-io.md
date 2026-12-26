# Read-only Wasm policy benchmark

## Reproduction

From the repository root, with a release Zeo executable on PATH and the
pinned Node tools:

```sh
zeo build benchmarks/fixtures/policy-io/package.toml --backend direct-wasm --profile shipping -o build/policy-io.wasm
mise exec -- node benchmarks/src/runtime/policy_io.ts build/policy-io.wasm build/policy-results.json
```

Use a fresh JSON output filename for each run. The report preserves the raw
timings, the guest's size and digest, and the Node and V8 versions. Each pair
uses the same Node engine, read-only host, and resource limits. The policy
sample also reads the request, validates imports, and checks the grant and
entry signatures. Runs alternate order for 40 measured pairs after two warmup
pairs. Use `--pairs` to select a different positive even count.

Startup is the sum of the timed stages through instantiation. It includes
`compile_us` and `instantiate_us` in both samples, plus `manifest_us`,
`imports_us`, and `launch_check_us` in the policy sample. Reported startup
excludes Node process launch and the measured invocation. Instruction fuel
requires a fuel-metering engine.

Each export warms up once before its measured call. The small workload opens,
reads through EOF, and closes 128 distinct 64-byte files. Reported latency
is the elapsed batch time divided by 128. The large workload opens one 8 MiB
file and reads it through EOF in 16 KiB chunks. Both verify the byte count.
These are warm filesystem-cache workloads using host-local temporary files.

See the [historical measurements](../evidence/observations/policy-io.md).
