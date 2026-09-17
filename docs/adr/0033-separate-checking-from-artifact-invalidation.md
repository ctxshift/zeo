# Propagate changed query results instead of every recheck

Keep contracts, checked bodies, comptime results, specializations, generated C, objects, and links as separately reusable dependency queries. Rechecking propagates only changes to observed outputs, so a necessary safety recheck need not rebuild unchanged machine code. Accept the dependency bookkeeping and persistent-cache complexity to preserve correct reuse across compiler restarts and optimized iteration.

Checked semantic state includes the Zeo executable identity because internal
representations and safety behavior can change with any compiler revision.
Native objects and linked images instead use explicitly versioned backend key
formats containing exact generated C or verified object contents plus the
complete native profile, artifact, debug-location, toolchain, and link inputs.
The Zeo executable identity is not independently a native dependency: a
codegen-neutral compiler revision may reuse those verified artifacts, while a
changed backend output or native input still changes its key.
