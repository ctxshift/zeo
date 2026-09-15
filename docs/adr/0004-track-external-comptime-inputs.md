# Track external inputs to compile-time execution

Require constrained generics, compile-time values, reflection, and type construction, with declared and tracked external inputs. Reliable compilation reuse takes precedence over immediately offering unrestricted compile-time side effects; those effects remain deferred until their cache behavior is defined. This decision does not yet settle reflection visibility, generic checking, specialization, or the execution environment.
