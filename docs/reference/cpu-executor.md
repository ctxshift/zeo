# Explicit CPU workers

The bootstrap hosted executor has one worker slot per caller-provided storage
value. `std.cpu.storage(job)` creates `CpuStorage<job>`, containing the job's concrete
frame and worker metadata. It does not start a thread. Providing two storage
values permits two jobs to run concurrently; no hidden pool or queue grows.

`std.cpu.start(&mut storage, future)` checks the unstarted task's transfer permission
and returns `Result<CpuTask<job>, Task<job>>`. On success the task runs on a new
hosted thread. On admission failure the error contains the original unstarted
task, including all owning captures. The caller must execute it elsewhere or
explicitly dispose of non-owning captures. Failure never discards an owner.

`await std.cpu.join(move worker)` suspends the awaiting task until the job has produced
its result, then joins the OS thread before returning that result. At a synchronous
boundary, `std.cpu.run(move worker)` blocks until the same completion. Owning results
retain their normal cleanup obligations. `std.cpu.shutdown(&mut storage)` confirms
the slot is inactive; it neither cancels nor joins a live worker. The slot can be
reused for another job after completion.

The running handle borrows both the executor storage and the job's captures.
Its completion obligation cannot be leaked, waived in unsafe code, or hidden in
deferred cleanup. Moving or overwriting executor storage and premature shutdown
are rejected while that borrow is live. Worker and frame addresses stay fixed
until the OS thread exits. The handle itself can move locally. Thread-affine
inputs, unsafely shared cells, and nonportable nested task frames are rejected.

## Hosted runtime contract

This API explicitly requests OS thread creation. Caller-provided storage holds
all Zeo task and executor state; the OS/CRT allocates the native thread stack and
thread bookkeeping. This is not a heap-free OS-thread claim or a microcontroller
executor. CPU workers are selected by calling `std.cpu.start`; ordinary `await` does
not choose them. Current workers poll a job until completion, with no I/O reactor,
work stealing, thread affinity control, or implicit cancellation.

Windows uses `_beginthreadex`, waits for the thread, and closes its handle.
[Microsoft thread lifecycle contract](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/beginthread-beginthreadex?view=msvc-170)
POSIX uses joinable `pthread_create`/`pthread_join` threads and compiles/links with
`-pthread`. [POSIX join contract](https://pubs.opengroup.org/onlinepubs/9799919799.2024edition/functions/pthread_join.html)
The done flag uses the reviewed sequentially consistent atomic primitive. Joining
also ensures the thread has stopped accessing caller storage, including after
publishing completion. Unexpected native join failures abort instead of returning
storage that may remain in use. Native startup failure is recoverable.

The target must declare lock-free 32-bit atomics and support the hosted backend.
Runtime-check settings do not remove atomic synchronization or thread joins.
These are operation semantics, not optional bounds checks. Linking a generated
static library into an external POSIX program also requires its thread flags.

[The parallel example](../../examples/parallel.zeo) starts two jobs before joining
either. Both jobs enter a bounded atomic rendezvous, demonstrating overlapping
execution rather than relying on timing measurements. Throughput and scaling have
not been benchmarked. The caller handles admission failure and releases both slots
only after completion.
