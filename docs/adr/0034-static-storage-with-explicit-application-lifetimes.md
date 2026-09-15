# Keep static initialization separate from resource lifecycles

Static storage uses comptime initializers with no hidden startup constructors or shutdown destructors; safe shared mutation requires checked synchronization/interior mutability, while raw mutable-static access is unsafe. Initially, resource-owning application state is initialized, passed to users, and shut down explicitly by the entry point. Accept the restriction on global resource ownership to avoid initialization-order dependencies and implicit cleanup while retaining static embedded data.
