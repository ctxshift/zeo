# Caller-owned async tasks

`async fn` constructs an unstarted task value. Calls do not execute its body.
The application supplies storage and chooses when to poll or run it:

```zeo
async fn answer(base: i32) -> i32 {
    await task.suspend();
    return base + 2;
}
fn main() -> i32 {
    const pending = answer(40);
    const moved = move pending;
    var storage = task.storage(answer);
    const running = task.start(&mut storage, move moved);
    return task.run(move running);
}
```

`task.start` transfers captures into the supplied storage and returns a running
handle. It does not poll. `task.poll(&running)` advances execution until the next
suspension or completion and returns whether the result is ready.
`task.run(move running)` is a deliberately small local test executor: it polls
until completion, consumes the handle, and returns the result. There is no global
scheduler, automatic worker thread, implicit allocation, or fairness promise.
Applications can select their own polling loop. A noncooperating operation may
block that loop.

Within an async body, `await task.suspend()` yields once to its poll caller.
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
can be discarded with `task.discard(move pending)` only if they contain no owners.
Captures containing pending `Result` values are currently rejected.

Starting a task borrows its slot exclusively until the running handle is consumed.
The compiler rejects copying, moving, overwriting, or reclaiming that storage
while it remains borrowed. Captured storage also stays borrowed. Handles can move
without changing the frame address. A started handle has a completion obligation:
it cannot be dropped or leaked, including through a closure, aggregate, or another
task. `ownership.assume_released` cannot waive completion.

Task results retain their ordinary cleanup or error-handling obligations. `defer`
and `errdefer` remain synchronous; they cannot await or drive an executor. Explicit
shutdown must finish before resource release. Cancellation and worker scheduling
are separate APIs rather than implicit destruction behavior.

## Frame dependencies and current scope

The compiler emits a concrete C frame layout for each allocating caller. Its size,
alignment, and embedded child frames are compilation dependencies. A private body
edit that preserves the emitted layout can reuse caller objects; changing frame
requirements rebuilds allocating callers. This is a compiler-controlled native
layout, not a stable external ABI or a frame-size optimization claim. The initial
lowering retains every local and temporary rather than optimizing their storage.

The current async surface accepts concrete standalone functions. Recursive
caller-owned frame layouts require explicit indirection and are rejected. Generic
async declarations, async interface methods, and async C boundaries are not yet
supported. [The executable example](../examples/async_frames.zeo) moves a task
before start and keeps a reference to a frame local across a nested await.
