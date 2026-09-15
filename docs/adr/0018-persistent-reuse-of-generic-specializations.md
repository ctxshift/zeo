# Coordinate and persist reusable generic specializations

The build orchestrator identifies equivalent generic specializations within a build graph and compiles them into reusable artifacts instead of recompiling a copy per importing module. Persist checked compiler data, generated C, and object files across process exits, accepting build-wide coordination to reduce repeated work. Reuse respects actual dependencies, compiler identity, target, and options; exact artifact keys and independent dynamic-library behavior remain open.

Equivalence must include canonical definition/type/value and selected implementation identities with their observed dependencies. Generic code retains its defining lookup and privacy context; changing imports or artifact placement cannot change meaning. This is a consequence of preserving semantics during deduplication, not a source-module ownership restriction.
