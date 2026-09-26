# WASI async bridge: remaining work

The compiler currently bridges scalar `async func` exports to Zeo stackless task
frames and scalar `async func` imports to host subtasks. Independent C component
round trips pass on Windows x64 and WSL Linux x64. An export returns
`WAIT(waitable-set)` while an imported subtask is pending; its callback resumes
the Zeo frame when that subtask reports a terminal event. A cooperative Zeo
`std.task.suspend()` without a registered subtask uses a one-shot clock wakeup.
Scalar async imports and exports also work through named WIT interfaces. An
independent C provider supplies both success and error `result<u32, u32>`
values after a host wait, and receives then returns an owned resource with one
destructor call after Zeo releases it. Concurrent async exports return scalar
results too.
Owned WIT resource parameters survive suspension and release once after either
normal completion or a host cancellation request.
An async interface export can also return `result<owned-resource, u32>`;
the successful handle transfers to an independent C component, while the
error arm preserves its code.

This does **not** complete the async bridge or the WASI 0.3 release gate:

- The WASI SDK's C thread-local storage identifies each exported frame across
  callbacks. After a host cancellation request, the adapter keeps the Zeo
  frame alive until normal completion runs its deferred releases, then calls
  Component Model `task.cancel` without returning the result. An independent C
  consumer cancels one of two overlapping exports and verifies that each owned
  value is released exactly once on Windows and WSL. This follows Zeo's native
  cooperative cancellation behavior: a task that never finishes can delay
  cancellation indefinitely.
- A cancelled export now requests cancellation of each pending imported
  subtask, waits for its terminal event, then resumes Zeo cleanup. A provider
  that ignores cancellation can still delay the enclosing task. A cancelled
  resource-valued import yields an explicit `WitAsyncError.Cancelled` outcome
  without reading its unset result handle; an independent C provider and
  consumer verify one destructor call on both hosts. Calls held in the
  `STARTING` state by provider backpressure retain their owned arguments until
  cancellation, then release them on the caller side without entering the
  provider; the same fixture verifies this path.
- Scalar async imports currently require an active Zeo async export scope.
  A freestanding `future<u32>` import now yields an owned Zeo future; its read
  waits on a host future event and releases the reader after completion.
  An imported `future<result<u32, u32>>` also preserves both success and error
  values after an asynchronous read. An unfulfilled future writer cannot be
  dropped under the current component runtime; failures need an explicit
  result payload.
  A freestanding `stream<u8>` import has an owned reader; reads retain the
  caller's mutable slice through a host callback, report partial counts and
  EOF, and release the borrow before returning. Zeo can also create a byte
  stream, transfer its reader through a freestanding import, and write from a
  borrowed slice; an independent C peer confirms the partial count and bytes.
  An independent C consumer also cancels an exported Zeo task while its byte
  stream read is pending; the generated adapter cancels the read and runs Zeo
  cleanup on both hosts. A separate `future<result<u32, u32>>` carries a
  terminal error after the byte stream reaches EOF in an independent C fixture.
  Two byte streams now read concurrently with separate borrowed buffers and
  partial counts, then both reach EOF in the independent C fixture. More
  future value shapes remain unfinished.
- The stdlib WASI reactor registers timers with the export's host waitable set
  and uses its own set for command components. The adapter can dispatch stream
  and future waitable events and forward host cancellation to a native backend;
  socket and file streams still need to register them. Repeated one-shot timers are only
  suitable for cooperative suspension, not as an I/O readiness strategy.

Next, expose a cooperative cancellation request to Zeo code and add typed
future/stream bindings with terminal outcomes and two-host concurrent fixtures.
Keep the command template and HTTP service acceptance gates open until those
fixtures pass.

Sources: [Component Model concurrency semantics](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Concurrency.md),
[Canonical ABI callback and cancellation events](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md).
