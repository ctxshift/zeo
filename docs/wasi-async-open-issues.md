# WASI async bridge: remaining work

The compiler currently bridges scalar `async func` exports to Zeo stackless task
frames and scalar `async func` imports to host subtasks. Independent C component
round trips pass on Windows x64 and WSL Linux x64. An export returns
`WAIT(waitable-set)` while an imported subtask is pending; its callback resumes
the Zeo frame when that subtask reports a terminal event. A cooperative Zeo
`std.task.suspend()` without a registered subtask uses a one-shot clock wakeup.

This does **not** complete `zeo-176` or the WASI 0.3 release gate:

- The WASI SDK's C thread-local storage identifies each exported frame across
  callbacks. After a host cancellation request, the adapter keeps the Zeo
  frame alive until normal completion runs its deferred releases, then calls
  Component Model `task.cancel` without returning the result. An independent C
  consumer cancels one of two overlapping exports and verifies that each owned
  value is released exactly once on Windows and WSL. This follows Zeo's native
  cooperative cancellation behavior: a task that never finishes can delay
  cancellation indefinitely.
- A pending async import currently completes on its own after its enclosing
  export is cancelled. The adapter then resumes the Zeo frame and releases
  import state. Prompt cancellation needs to propagate the request to the
  imported subtask and handle its cancelled terminal outcome.
- Scalar async imports currently require an active Zeo async export scope.
  Future and stream bindings, partial transfer, terminal errors, stable
  borrowed buffers, and concurrent cancellation remain unimplemented.
- The stdlib WASI reactor still owns a separate waitable set. Its timers and
  sockets need to use the component adapter's native subtask registration hook
  so host callbacks resume the exported task scope. A C subtask fixture proves
  that hook on both hosts. Repeated one-shot timers are only suitable for
  cooperative suspension, not as an I/O readiness strategy.

Next, propagate cancellation to outstanding imported subtasks, expose a
cooperative cancellation request to Zeo code, and add future/stream bindings
and two-host concurrent fixtures.
Keep the command template and HTTP service acceptance gates open until those
fixtures pass.

Sources: [Component Model concurrency semantics](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Concurrency.md),
[Canonical ABI callback and cancellation events](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md).
