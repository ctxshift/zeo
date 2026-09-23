# Generic storage, schema generation, and dispatch

The later [serializer iteration measurements](serializer-iteration.md) include
the frozen corpus, all other workload runtimes, and private-edit timings.

```sh
python benchmarks/generate.py containers --output build/containers-fixture --modules 2 --size 4
python benchmarks/runtime.py --compiler target/release/zeo.exe --fixture build/containers-fixture --output build/dispatch-runtime --rounds 30000000 --samples 5 --variants 0 1 2 3 --notes "Describe load/power"
python benchmarks/runtime.py --compiler target/release/zeo.exe --fixture build/containers-fixture --output build/serializer-runtime --rounds 100000 --samples 5 --variants 4 --notes "Describe load/power"
python benchmarks/generate.py containers --output build/containers-build-fixture --modules 2 --size 16
python benchmarks/run.py --compiler target/release/zeo.exe --fixture build/containers-build-fixture --output build/containers-build --profiles iteration --samples 1 --notes "Build smoke cases"
```

Each generated module has a distinct record schema, concrete implementations,
call sites, and dispatch functions in three source files. `--size` selects
1..128 fields. All modules execute. The generator is handwritten; emitted Zeo,
C baseline selectors, schemas, and input construction are generated and reported
as such. These are bounded synthetic workloads, not a claim of handwritten
application size.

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
compile in separate translation units from view construction; iteration builds
do not use LTO. Both layouts contain two pointers and perform no allocation.
Both callback adapters call separately compiled implementation functions.
The C baseline's arithmetic stays within i32 under the same validated input
bounds. Shipping enables LTO for both paths and may optimize dispatch further;
shipping timings are not an isolated indirect-call cost claim.

The generic slot uses `Option<T>` and returns both its replacement and previous
value, testing empty insertion and occupied replacement without dropping data.
Before timing, seeds 0, 255 and 999 verify every current and previous field in
its correct tuple position; summing both records alone would miss a swap.
Schema reflection generates record types and field projectors at comptime.
An explicitly generated encoder writes each integer into four little-endian
bytes in schema order. This is source generation plus comptime record/accessor
generation, not a new general serializer language intrinsic. An order-sensitive
rolling byte hash checks both the removed and current records against Python's
independent integer-to-bytes oracle.

Reports retain created-specialization counts, emitted specialization-unit counts,
schema/reflection work, source scale, binary sizes and each variant's raw runtime
samples. These counters differ: emitted units also include specialized methods;
scalar comptime-evaluator steps can be zero while schema generation does work.

Build cases change an ordinary implementation, a generic wrapper body, and a
schema field width with matching typed accessors/construction. The latter keeps
the tested wire bytes unchanged while changing the observed schema/type input.
The 16-field build fixture created six generic specializations, emitted 38
specialization units, and evaluated two schemas. Warm native reuse is reported
separately from frontend rechecking.

## Initial Windows evidence

Five-sample medians from the [dispatch report](results/containers-dispatch-windows.json),
with 30 million rounds, two modules and four fields per record (the separate
build-edit fixture has sixteen fields):

| Path | Iteration | Shipping |
| --- | ---: | ---: |
| Generic | 0.207959 s | 0.160573 s |
| Concrete | 0.205653 s | 0.160505 s |
| Dynamic | 0.229685 s | 0.161431 s |
| Manual table | 0.155914 s | 0.098221 s |

The [serializer report](results/containers-serializer-windows.json) uses 100,000
rounds: 0.475734 s iteration versus 0.304032 s shipping, about 56% slower in
iteration. This exceeds the provisional 5% target on this fixture; the report
does not hide that gap inside an average over dispatch modes.

MSVC iteration object disassembly for both dynamic and manual consumers is:

```text
mov rax, qword ptr [rcx+8]
mov rcx, qword ptr [rcx]
mov rdx, qword ptr [rax]
jmp rdx
```

This verifies an actual indirect transfer and identical consumer instructions,
not identical whole-program cost. The timings include view construction, caller
code, and arithmetic; they cannot attribute the remaining difference solely to
dynamic dispatch. Neither path allocates.

The [edit report](results/containers-build-windows.json) shows 73 objects reused
unchanged, one compiled after the private edit, two after the generic edit, and three after the
schema edit. Checking still reevaluates six specializations and two schemas when
source changes; native reuse is finer-grained than the current checked cache.

An occupied-slot mutation that swaps the returned positions compiled successfully
but exited with verification failure before timing. The unmodified fixture passes.
