# Keep overload resolution explicit and bounded

Initially permit one free-function signature per name in a scope, while distinct types can have same-named methods. Operators use named interfaces with explicit constraints, and ambiguous interface methods require qualification. Defer arbitrary overload-set searches and implicit-conversion-based selection, accepting naming and qualification work to keep lookup and diagnostics predictable.
