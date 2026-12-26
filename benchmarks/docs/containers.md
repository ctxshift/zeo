# Storage, serialization and dispatch workloads

```sh
mise exec -- node benchmarks/fixtures/generators/generate.ts containers --output build/containers-fixture --modules 2 --size 4
mise run toolchain -- node benchmarks/src/runtime/runtime.ts --compiler target/release/zeo.exe --fixture build/containers-fixture --output build/dispatch-runtime --rounds 30000000 --samples 5 --variants 0 1 2 3 --notes "Describe load/power"
mise run toolchain -- node benchmarks/src/runtime/runtime.ts --compiler target/release/zeo.exe --fixture build/containers-fixture --output build/serializer-runtime --rounds 100000 --samples 5 --variants 4 --notes "Describe load/power"
mise exec -- node benchmarks/fixtures/generators/generate.ts containers --output build/containers-build-fixture --modules 2 --size 16
mise run toolchain -- node benchmarks/src/build/run.ts --compiler target/release/zeo.exe --fixture build/containers-build-fixture --output build/containers-build --profiles iteration --samples 1 --notes "Build smoke cases"
```

Each generated module has a distinct record schema, concrete implementations,
call sites, and dispatch functions in three source files. `--size` selects
1..128 fields. All modules execute. The handwritten generator emits Zeo module
sources, C baseline selectors, schemas and input construction. The report
records their generated scale.

| Variant | Work |
| --- | --- |
| 0 | Generic static calls with two concrete specializations |
| 1 | Equivalent concrete functions calling the same implementations |
| 2 | Borrowed dynamic view of one of two runtime-selected implementations |
| 3 | C manual data-pointer/function-table representation of that dispatch |
| 4 | Generic one-slot insert/replace plus generated-record serialization |

Variants 0..3 perform the same operations and produce the same checksum. The
seed changes implementation selection at runtime. Variant selection occurs
outside the timed loop. All use the same Zeo outer loop, explicit wrapping
aggregation, and module call boundaries. Static concrete/generic wrappers call
the same implementation functions. Dynamic consumers and manual table consumers
compile in separate translation units from view construction. Iteration leaves
LTO disabled. Both layouts contain two pointers and perform no allocation.
Both callback adapters call separately compiled implementation functions.
The C baseline's arithmetic stays within i32 under the same validated input
bounds. Shipping enables LTO for both paths, so its timings include any
cross-unit dispatch optimization.

The generic slot uses `Option<T>` and returns both its replacement and previous
value, testing empty insertion and occupied replacement without dropping data.
Before timing, seeds 0, 255 and 999 verify every current and previous field in
its correct tuple position to catch swaps.
Schema reflection generates record types and field projectors at comptime.
An explicitly generated encoder writes each integer into four little-endian
bytes in schema order. This is source generation plus comptime record/accessor
generation. An order-sensitive rolling byte hash checks both the removed and
current records against the independent JavaScript integer-to-bytes oracle.

Reports retain created-specialization counts, emitted specialization-unit counts,
schema/reflection work, source scale, binary sizes and each variant's raw runtime
samples. Emitted units include specialized methods. Scalar comptime-evaluator
steps can be zero even when schema generation runs.

Build cases change an ordinary implementation, a generic wrapper body, and a
schema field width with matching typed accessors/construction. The latter keeps
the tested wire bytes unchanged while changing the observed schema/type input.
Reports distinguish warm native reuse from frontend rechecking.

See the [historical measurements](../evidence/observations/containers.md).
