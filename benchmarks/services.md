# Scoped service workload

```sh
python benchmarks/generate.py services --output build/services-fixture --modules 2 --size 1024
python benchmarks/runtime.py --compiler target/release/zeo.exe --fixture build/services-fixture --output build/services-runtime --rounds 1000 --samples 5 --notes "Describe load/power"
python benchmarks/run.py --compiler target/release/zeo.exe --fixture build/services-fixture --output build/services-build --profiles iteration --samples 1 --notes "Describe load/power"
python benchmarks/storage.py --compiler target/release/zeo.exe --fixture build/services-fixture --output build/services-storage
```

Each request borrows a validated three-byte `Text` and a three-byte response
buffer. Even seeds complete the body successfully; odd seeds return an early
error and request cancellation. The simulated I/O operation suspends and then
returns an owning response, including after cancellation. The scope retains it,
checks the copied bytes, awaits shielded shutdown and then releases the resource
exactly once. No socket, external service, allocator or implicit global executor is
required. This measures deterministic scheduling and lifetime behavior, not
network throughput or latency.

Two explicitly stored CPU jobs increment a shared atomic arrival count and wait
until both have entered before advancing independent wrapping linear recurrences.
Both workers are started before either is joined. Failed admission releases the
barrier, joins any started worker and fails the oracle. The harness timeout bounds
a broken barrier. Every job completes and every executor is shut down per request.
Thread startup and teardown are deliberately inside the timed work; the OS owns
thread stacks. Their cost and scheduling noise are part of this fixture.

Each module processes one request per round: five local task instances (permission
probe, scope, body, I/O, shutdown) and two CPU task instances. Two caller-owned local slots and
two caller-owned CPU slots bound live executor storage. Child frames are embedded
in their parent. Input/output byte buffers, small locals, C call stacks and OS
thread stacks are separate from the reported task-layout sizes.

The Python oracle independently composes the recurrence's multiplier and offset,
then combines expected body status, response bytes and cleanup counts. A seed
cycle includes both success and cancellation. Changing `--size` changes CPU steps
per job; changing `--modules` emits distinct services and their allocating callers,
all invoked by the program. All Zeo workload source is generated; the generator is
handwritten.

## Edits and storage evidence

The private edit preserves the recurrence. The frame edit adds a field to a
request held across suspension, requiring the allocating caller to observe the
new frame. An additional future holds only a request across suspension and returns
its value. The permission edit makes that request thread-affine without changing
its layout; local execution remains legal. This future is initially transferable,
unlike the service scope containing cancellation tokens. A separate rejection case
requires this future to be transferable in the successful baseline, then must
produce a `thread-affine` diagnostic after making the request local. Rejection time is reported separately and has
no executable-launch sample.

The storage probe compiles the backend's exact type declarations with the selected
native compiler and prints `sizeof` for frames, worker bookkeeping and CPU slots.
It records source/probe hashes and commands. It relies on the backend declaration
boundary and fails explicitly if that boundary changes. Sizes are native ABI
measurements, not estimates of optimized stack usage. Parent frame sizes include
children and must not be added to those child sizes again.

## Initial Windows evidence

The [runtime report](results/services-runtime-windows.json) records five samples
of 1,000 rounds, two modules, 1,024 recurrence steps per job: 14,000 task instances,
4,000 worker starts and 4,096,000 CPU steps per sample. Median runtime is 0.264265 s
iteration and 0.299000 s shipping. Thread scheduling dominates enough that this
small difference is not evidence of a consistent optimization advantage.

The [build report](results/services-build-windows.json) retains each edit's
checking, compilation and reuse evidence. The [storage report](results/services-storage-windows.json)
lists the native layout sizes by stable generated type name.

On the measured x64 ABI, the permission slot is 44 bytes, the service slot
(including nested tasks) is 1,312 bytes, and each CPU slot is 160 bytes including
40 bytes of worker bookkeeping. Two local slots plus two CPU slots total 1,676
bytes of declared executor storage per request, excluding the other storage above.
The frame edit recompiles two of five objects. The permission edit reports a
changed transfer dependency, rechecks the program and reuses all five objects.
The assertion-bearing baseline succeeds before the local-type edit is rejected.
