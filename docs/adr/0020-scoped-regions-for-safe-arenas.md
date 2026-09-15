# Start safe arenas with scoped allocation regions

Prioritize named or inferred scoped allocation regions permitting multiple live disjoint allocations, with bulk reset only after their borrows end. Use handles for independently removable objects when stable borrows cannot be maintained, accepting a constrained region model to keep lifetime checking tractable. Defer unrestricted region relationships until worked examples establish practical rules; this decision does not waive cleanup obligations for resource-owning values placed in an arena.

Plain data may use region-bound references. Arena-backed resource-owning values produce explicit region-owner handles, which may be held in an owning collection and must discharge ordinary resource obligations. Reset reclaims storage without implicitly closing the resources stored there; exact region/handle typing still needs worked examples.
