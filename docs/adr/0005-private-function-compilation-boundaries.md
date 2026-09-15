# Keep ordinary private function bodies out of caller dependencies

Optimized iteration builds preserve callers' compiled code after an ordinary private implementation edit, rebuilding the affected implementation and updating the executable. Cross-boundary inlining is explicit, accepting an optimization boundary to make reuse predictable; shipping builds may optimize more broadly. Generic implementations and functions executed at comptime remain real implementation dependencies, and the runtime-performance budget must be validated.

Caller-owned async storage exposes its size, alignment, and other observed frame requirements as compilation dependencies. A private edit changing those requirements may rebuild allocating callers even without a handwritten signature change; preserve heap-free tasks rather than hiding this dependency. Explicitly allocated opaque task interfaces may provide a stable alternative boundary.
