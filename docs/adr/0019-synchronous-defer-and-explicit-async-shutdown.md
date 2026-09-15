# Keep deferred cleanup synchronous initially

Defer and errdefer do not suspend in the initial language design. Express asynchronous shutdown directly in control flow and await it before final resource release, accepting explicit result handling so scope exit does not gain implicit suspension. Shutdown may explicitly shield ambient cancellation as specified in ADR 0016; multiple-failure and deadline details remain open.
