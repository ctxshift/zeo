# WASI async bridge: remaining work

The compiler currently bridges scalar `async func` exports to Zeo stackless task
frames and scalar `async func` imports to host subtasks. Independent C component
round trips pass on Windows x64 and WSL Linux x64. An export returns
`WAIT(waitable-set)` while an imported subtask is pending; its callback resumes
the Zeo frame when that subtask reports a terminal event. A cooperative Zeo
`std.task.suspend()` without a registered subtask uses a one-shot clock wakeup.

This does **not** complete `zeo-176` or the WASI 0.3 release gate:

- Cancellation of an export with an outstanding imported subtask is not yet
  handled. The current adapter fails explicitly instead of returning a value
  from incomplete storage. It also needs to release owned Zeo values exactly
  once before confirming cancellation, which is the remaining `zeo-175` gate.
- The WASI SDK's C thread-local storage now identifies each exported frame
  across callbacks. An independent C consumer starts two overlapping Zeo
  exports, cancels one, and receives the other's scalar result on Windows and
  WSL. The cancellation path detaches its timer waitable before cancelling it
  and calls Component Model `task.cancel` after draining the timer. This does
  not yet release owned values retained in a Zeo frame; cancellation must run
  explicit frame teardown before confirming it. The generated `_poll` function
  has a completion path but no cancellation entry point; freeing its C frame
  directly skips Zeo's deferred release code for values live at suspension.
- Scalar async imports currently require an active Zeo async export scope.
  Future and stream bindings, partial transfer, terminal errors, stable
  borrowed buffers, and concurrent cancellation remain unimplemented.
- The stdlib WASI reactor still owns a separate waitable set. Its timers and
  sockets need an adapter that registers real I/O waitables with the exported
  task scope. Repeated one-shot timers are only suitable for cooperative
  suspension, not as an I/O readiness strategy.

Next, add explicit frame teardown and cancellation of outstanding imported
subtasks, followed by future/stream bindings and two-host concurrent fixtures.
Keep the command template and HTTP service acceptance gates open until those
fixtures pass.

Sources: [Component Model concurrency semantics](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Concurrency.md),
[Canonical ABI callback and cancellation events](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md).
