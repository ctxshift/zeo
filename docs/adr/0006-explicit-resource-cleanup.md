# Require explicit resource cleanup

Resource cleanup is expressed by the programmer, including explicit calls scheduled with defer, instead of implicit destruction of owning values. This retains visible cleanup decisions while preserving the requirement for checked ownership and borrowing. Designated resource-owning types must be cleaned up, transferred, or explicitly leaked on normal exits; missing obligations are compile errors, and defer may discharge an obligation. Arena details and cleanup during cancellation remain open; explicit release does not imply automatic reclamation of leaked resources.

An unconditional deferred release prevents transferring its owner out of scope while still permitting valid use and borrowing before cleanup. Use errdefer for release on failure and ownership transfer on success. Deferred cleanup is not silently cancelled when ownership moves.

Resource-owning types are explicitly designated, and aggregates containing owners inherit their obligations. Aggregate cleanup functions must release or transfer the relevant fields; generic/comptime helpers may generate cleanup code, but invocation remains explicit. Defer and errdefer remain synchronous in the initial design.

An explicit leak does not waive lifetime validity. In particular, leaking a task handle cannot permit reclaiming stack storage or other memory still used by the task. Completion obligations and ordinary resource-release obligations must remain distinguishable.
