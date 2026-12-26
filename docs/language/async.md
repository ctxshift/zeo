# Caller-owned async tasks

`async fn` constructs an unstarted task value. Calls do not execute its body.
The application supplies storage and chooses when to poll or run it:

```zeo
use intrinsic;

async fn answer(base: i32) -> i32 {
    await intrinsic.task.suspend();
    return base + 2;
}
fn main() -> i32 {
    const pending = answer(40);
    const moved = move pending;
    var storage = intrinsic.task.storage(answer);
    const running = intrinsic.task.start(&mut storage, move moved);
    return intrinsic.task.run(move running);
}
```

`intrinsic.task.start` transfers captures into the supplied storage and returns a running
handle. It does not poll. `intrinsic.task.poll(&running)` advances execution until the next
suspension or completion and returns whether the result is ready.
`intrinsic.task.run(move running)` is a deliberately small local test executor: it polls
until completion, consumes the handle, and returns the result. There is no global
scheduler, automatic worker thread, implicit allocation, or fairness promise.
Applications can select their own polling loop. A noncooperating operation may
block that loop.

Generic async functions specialize at concrete calls. A generic task driver
uses the built-in `AsyncTask` bound and its `T.Output` type. `intrinsic.task.storage_for`
derives caller-owned storage from `&name` of an unstarted task. When a driver
must create the task after opening borrowed state, `intrinsic.task.create` takes an
explicit expected `Task<function>` type and the function's arguments:

```zeo
fn drive<T: AsyncTask>() -> T.Output {
    const state = open_state();
    const pending: T = intrinsic.task.create(&state);
    var storage = intrinsic.task.storage_for(&pending);
    const running = intrinsic.task.start(&mut storage, move pending);
    const output = intrinsic.task.run(move running);
    close_state(move state);
    return move output;
}
```

The compiler checks the concrete root's arguments and result at each
specialization. A task type argument such as `Task<root>` preserves the root's
frame layout and borrow lifetime; no task boxing or runtime dispatch occurs.
The `open_state` and `close_state` calls above stand for the caller's resource
operations. Hosted commands can use `std.reactor.run` or `run_with` to own this
sequence, including reactor wakeups and close reporting.

Within an async body, `await intrinsic.task.suspend()` yields once to its poll caller.
`await child(arguments)` runs a child in storage embedded in the parent's frame.
Locals, expression temporaries, and child storage remain at stable addresses.
Loops, branches, matches, typed errors, and synchronous deferred cleanup retain
their ordinary behavior across suspension. Each poll reestablishes any required
floating-point environment before resuming.

## Storage and completion

`Task<function>`, `TaskStorage<function>`, and `RunningTask<function>` name the
unstarted value, opaque caller slot, and running handle respectively. Borrowing
task values and handles can include a leading lifetime argument such as
`Task<'a, function>`; their signature lifetime must justify every captured origin.
Async results cannot yet borrow. Unstarted values move explicitly; their captures
can be discarded with `intrinsic.task.discard(move pending)` only if they contain no owners.
Captures containing pending `Result` values are currently rejected.

Starting a task borrows its slot exclusively until the running handle is consumed.
The compiler rejects copying, moving, overwriting, or reclaiming that storage
while it remains borrowed. Captured storage also stays borrowed. Handles can move
without changing the frame address. A started handle has a completion obligation:
it cannot be dropped or leaked, including through a closure, aggregate, or another
task. `intrinsic.ownership.assume_released` cannot waive completion.

Task results retain their ordinary cleanup or error-handling obligations. `defer`
and `errdefer` remain synchronous; they cannot await or drive an executor. Explicit
shutdown must finish before resource release. Worker scheduling is explicit.

## Cooperative cancellation

`intrinsic.cancel.source()` creates local `CancelSource` storage. `intrinsic.cancel.token(&source)`
returns a copyable borrowed `CancelToken` (or `CancelToken<'a>` in a signature).
`intrinsic.cancel.request(&source)` sets a persistent request. These are local, single-thread
capabilities; the signal is not atomic. A source value may move before it is
borrowed, but a source cannot be shared and tokens cannot cross worker threads.
The source must remain alive and cannot be replaced while a token is in use.
Copying a source creates independent signal storage; copying a token shares its
existing source. The built-in request operation is an audited interior mutation
through a shared source reference. Other writes still require exclusive access.

`intrinsic.cancel.check(token)` is the cancellation point. It returns `Result<void,
Cancelled>`: `Result.Ok` or `Result.Err(Cancelled.Requested)`. A task can propagate
it with `try` or handle it to perform explicit asynchronous shutdown. Checking does
not itself suspend. `await intrinsic.task.suspend()` and ordinary awaits do not check a token
implicitly. Long CPU loops must check explicitly. A request made before the first
poll is observed at the task's first check; it never destroys the unpolled frame.

`intrinsic.cancel.shield(token)` produces a borrowed token whose checks succeed even while a
request is pending. Pass this view to the shutdown operation and await completion
before synchronous final release. Shielding is explicit token flow, with no global
or thread-local cancellation state. `intrinsic.cancel.requested(token)` observes the raw
request even on a shielded token. The original token still reports cancellation;
requests are never cleared. Shielding provides no deadline or completion bound.

A noncooperating operation must finish before its task's borrowed memory can be
reclaimed. Cancellation does not waive completion or the cleanup obligations of
an owning success result. [The cancellation example](../../examples/cancellation.zeo)
requests cancellation before polling, awaits shielded shutdown, and then releases
the resource. Multiple-failure aggregation and deadlines remain outside this API.

## Scoped children

`await intrinsic.task.scoped(body_task, child_task, ..., &cancel_source)` groups one body
and one to seven children. All unstarted tasks must return `Result` values. The
helper returns a tuple of outcomes in argument order after every task completes.
The caller must handle every outcome, including owning successes or errors. Any
task error (body or child) requests cancellation through the supplied source;
tasks should capture tokens from that source. A task that ignores the request
still has to finish.

The helper polls each task once per turn and suspends while any task is pending.
This is cooperative concurrency on one thread. If a task fails, the request is
set before subsequent task polls in that turn or the next. No outcome is discarded or
replaced with the other outcome. There is no hidden completion on scope exit:
the helper requires an explicit `await` and cannot run in deferred cleanup.

All frames are embedded in the awaiting caller's compiler-sized frame. Capacity
is reserved when the caller's storage is provided, before tasks are transferred
to the helper. Starting this bounded helper is infallible and performs no heap
allocation. Borrowed captures stay valid through completion; caller storage
cannot be reclaimed while the enclosing task runs. More than seven children,
dynamic child counts, and fallible executor admission are separate capabilities.
The bootstrap compiler
lowers this helper directly; no generic async-library ABI is implied.

The hosted `std.reactor` loop provides wakeable timers and TCP operations for
these tasks. A pending operation yields to the loop instead of repeatedly
polling a native handle. Cancelling an operation with a borrowed buffer requests
native cancellation and keeps its task frame alive until native completion is
observed; only then may the caller reuse or release the buffer. The independent
stdlib consumer exercises timers, a three-task scope, TCP exchange, and
cancellation on Windows x64 and Linux x64.

On Windows x64, Zeo links executables with an 8 MiB stack reserve so a bounded
server can keep dozens of caller-owned task frames live. This reserves virtual
address space; committed stack pages still grow on demand. Large scopes still
consume stack, so applications should bound their worker count deliberately.

[The scoped-task example](../../examples/scoped_tasks.zeo) preserves an owning child
success despite a body error and reuses the borrowed buffer after completion.

[Thread-transfer permissions](thread-permissions.md) describes local-only values,
inferred task portability, and explicit `portable async fn` promises.
The [hosted CPU executor](../reference/cpu-executor.md) adds explicitly selected parallel workers.

## Frame dependencies and current scope

The compiler emits a concrete C frame layout for each allocating caller. Its size,
alignment, and embedded child frames are compilation dependencies. A private body
edit that preserves the emitted layout can reuse caller objects; changing frame
requirements rebuilds allocating callers. This is a compiler-controlled native
layout, not a stable external ABI or a frame-size optimization claim. The initial
lowering retains every local and temporary rather than optimizing their storage.

The current async surface accepts concrete standalone functions and generic async
functions specialized at concrete calls via `AsyncTask`. Recursive
caller-owned frame layouts require explicit indirection and are rejected. Async
interface methods and async C boundaries are not yet
supported. [The executable example](../../examples/async_frames.zeo) moves a task
before start and keeps a reference to a frame local across a nested await.
