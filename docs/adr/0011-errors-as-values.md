# Return recoverable errors as typed values

Use typed error returns and concise propagation, with defer for ordinary scope exits and errdefer for error exits. Recoverable errors do not use exception unwinding, preserving explicit cleanup and a freestanding execution model. Panic uses the no-unwinding policy in ADR 0015 and acknowledged cancellation is a typed error under ADR 0016.

Errors may have structured payloads. Public functions declare their error type or set while local inference is allowed; callers handle, propagate, or explicitly discard errors. Resource-owning payloads retain ordinary cleanup obligations. Exact error-set representation and composition remain open.

Deferred code handles fallible operations locally and cannot propagate an error out of the enclosing function. Recoverable cleanup errors use ordinary control flow; preserve operation and cleanup failures together or choose an explicit priority policy. Cleanup signatures distinguish consuming ownership on failure from returning ownership for retry, and helpers cannot silently discard owning values.
