# Check ordinary generics against declared constraints

Ordinary generic bodies are checked against declared constraints independently of their uses, with specialized machine code generated and cached when required. This favors explicit contracts and reusable checking over discovering every requirement from each instantiated body. Comptime-dependent values and types can require per-specialization evaluation and checking, so this is not a universal single-check guarantee.

Constraints use named interfaces with explicit implementations. Dispatch is static by default; runtime interface dispatch must be explicit. Implementations obey package-level ownership and non-overlap as specified in ADR 0017; detailed generic implementation conditions and lookup remain open.

Keep the checking boundary explicit: ordinary generics are checked abstractly against interfaces, while comptime-dependent generators may inspect concrete types and produce types or functions whose code is checked for each distinct relevant instantiation and cached. Reflection does not acquire a fictional guarantee of complete checking before its concrete inputs are known.

Interfaces support associated types, associated constants, and default methods. Native higher-kinded type parameters are deferred; generic functions/types and comptime value parameters remain supported. No overlapping implementation specialization is introduced by these features.
