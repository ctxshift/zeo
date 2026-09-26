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
- Concurrent exported tasks need a reliable way to identify which Zeo frame
  receives a cancellation callback. The Component Model's cancellation event
  carries `(TASK_CANCELLED, 0, 0)`, so the callback's waitable field cannot
  identify the task. `context.get/set 0` is used by WASI libc for its shadow
  stack pointer. A probe using `context.set 1` failed validation with the
  pinned, currently latest `wasm-tools 1.259.0`: `context.set immediate must be
  zero: 1`. Treating the stack pointer's address range as a task ID would
  depend on an undocumented allocation layout.
- Scalar async imports currently require an active Zeo async export scope.
  Future and stream bindings, partial transfer, terminal errors, stable
  borrowed buffers, and concurrent cancellation remain unimplemented.
- The stdlib WASI reactor still owns a separate waitable set. Its timers and
  sockets need an adapter that registers real I/O waitables with the exported
  task scope. Repeated one-shot timers are only suitable for cooperative
  suspension, not as an I/O readiness strategy.

Next, establish a supported per-task identity for callback cancellation or a
different callback ABI that carries one. Then add explicit frame teardown and
cancel/drain logic, followed by future/stream bindings and two-host concurrent
fixtures. Keep the command template and HTTP service acceptance gates open
until those fixtures pass.

Sources: [Component Model concurrency semantics](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Concurrency.md),
[Canonical ABI callback and cancellation events](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md).
