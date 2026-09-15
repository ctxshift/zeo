# Preserve allocator identity in owning containers

Owning containers retain the allocator capability needed for release unless the allocator is statically fixed, and allocator state must outlive dependent owners. Accept visible owner-metadata cost to avoid relying on callers to remember the original allocator, without imposing universal hidden per-allocation headers. Allocation failure returns a typed error; a panic-on-failure allocation policy must be explicit. Exact allocator interfaces and representation elision remain open.
