# Execute comptime with target semantics and controlled inputs

Comptime uses target widths and layout through a controlled evaluator with tracked inputs and configurable execution limits. Initially disallow arbitrary native foreign calls inside comptime and use separate declared build steps for native tools, accepting a host-integration boundary to preserve predictable cross-compilation and caching. Evaluator implementation, detailed floating-point equivalence, and build-step protocols remain open.
