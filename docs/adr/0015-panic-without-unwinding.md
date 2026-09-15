# Terminate or halt on panic without promising cleanup

An initial panic invokes a non-returning handler and terminates or halts without promising scope cleanup or unwinding. Recoverable failures use typed errors, accepting that fatal failures may leave resource cleanup undone to keep unwinding machinery out of the initial runtime. Platform-specific handlers and the set of operations that may panic remain open.
