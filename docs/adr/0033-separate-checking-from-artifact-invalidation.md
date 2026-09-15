# Propagate changed query results instead of every recheck

Keep contracts, checked bodies, comptime results, specializations, generated C, objects, and links as separately reusable dependency queries. Rechecking propagates only changes to observed outputs, so a necessary safety recheck need not rebuild unchanged machine code. Accept the dependency bookkeeping and persistent-cache complexity to preserve correct reuse across compiler restarts and optimized iteration.
