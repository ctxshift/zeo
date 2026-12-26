# Scoped service workload

```sh
mise exec -- node benchmarks/fixtures/generators/generate.ts services --output build/services-fixture --modules 2 --size 1024
mise run toolchain -- node benchmarks/src/runtime/runtime.ts --compiler target/release/zeo.exe --fixture build/services-fixture --output build/services-runtime --rounds 1000 --samples 5 --notes "Describe load/power"
mise run toolchain -- node benchmarks/src/build/run.ts --compiler target/release/zeo.exe --fixture build/services-fixture --output build/services-build --profiles iteration --samples 1 --notes "Describe load/power"
mise run toolchain -- node benchmarks/src/runtime/storage.ts --compiler target/release/zeo.exe --fixture build/services-fixture --output build/services-storage
```

Each request borrows a validated three-byte `Text` and a three-byte response
buffer. Even seeds complete the body successfully. Odd seeds return an early
error and request cancellation. The simulated I/O operation suspends and then
returns an owning response, including after cancellation. The scope retains it,
checks the copied bytes, awaits shielded shutdown and then releases the resource
exactly once. The fixture isolates deterministic scheduling and lifetimes from
network services, dynamic allocation and any implicit global executor.

Two explicitly stored CPU jobs increment a shared atomic arrival count and wait
until both have entered before advancing independent wrapping linear recurrences.
Both workers are started before either is joined. Failed admission releases the
barrier, joins any started worker and fails the oracle. The harness timeout bounds
a broken barrier. Every job completes and every executor is shut down per request.
Thread startup and teardown are inside the timed work. The OS owns
thread stacks. Their cost and scheduling noise are part of this fixture.

Each module processes one request per round: five local task instances (permission
probe, scope, body, I/O, shutdown) and two CPU task instances. Two caller-owned local slots and
two caller-owned CPU slots bound live executor storage. Child frames are embedded
in their parent. Input/output byte buffers, small locals, C call stacks and OS
thread stacks are separate from the reported task-layout sizes.

The JavaScript oracle independently composes the recurrence's multiplier and offset,
then combines expected body status, response bytes and cleanup counts. A seed
cycle includes both success and cancellation. Changing `--size` changes CPU steps
per job. Changing `--modules` emits distinct services and their allocating callers,
all invoked by the program. The handwritten generator emits all Zeo workload
source.

## Edits and storage evidence

The private edit preserves the recurrence. The frame edit adds a field to a
request held across suspension, requiring the allocating caller to observe the
new frame. An additional future holds only a request across suspension and returns
its value. The permission edit makes that request thread-affine without changing
its layout. Local execution remains legal. This future is initially transferable,
unlike the service scope containing cancellation tokens. A separate rejection case
requires this future to be transferable in the successful baseline, then must
produce a `thread-affine` diagnostic after making the request local. Rejection time is reported separately and has
no executable-launch sample.

The storage probe compiles the backend's exact type declarations with the selected
native compiler and prints `sizeof` for frames, worker bookkeeping and CPU slots.
It records source/probe hashes and commands. It relies on the backend declaration
boundary and fails explicitly if that boundary changes. Sizes describe declared
native ABI storage. Parent frame sizes already include children.

See the [historical measurements](../evidence/observations/services.md).
