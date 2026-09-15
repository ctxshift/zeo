# Request cancellation and wait for task completion

Cancellation requests cooperative task completion, allowing cleanup before reclaiming task storage or memory borrowed by the task. Accept potentially delayed cancellation to support orderly shutdown and preserve borrowed-storage validity; a request is not a guarantee of immediate termination. This is a policy choice, not a claim that synchronous defer could never run during frame destruction.

Acknowledged cancellation is a typed error at documented cancellation-aware operations, with explicit checks available to long CPU loops. Awaiting arbitrary foreign work does not make it safe to abandon: it must finish or expose an explicit cancellation contract. Explicit asynchronous shutdown precedes synchronous final release.

Necessary asynchronous shutdown may use an explicit scope shielding it from ambient task cancellation. Requests remain pending rather than being erased; shielding does not guarantee bounded completion or permit reclaiming storage still in use. Exact token, nested-deadline, and multiple-failure behavior remains open.

Provide an explicitly awaited standard-library scoped-task helper that runs its body and completes or cancels-and-completes its tasks before returning, including on early errors. This encapsulates lifetime-preserving completion without adding implicit suspension to unrelated scope exits.
