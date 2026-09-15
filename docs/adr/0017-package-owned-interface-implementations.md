# Require package ownership of an interface or its implementing type

An interface implementation must belong to a package owning either the interface or the type, and overlapping implementations are rejected. Use a local wrapper type when both are foreign, accepting explicit adaptation work to prevent conflicting dependency behavior. Apply ownership to the versioned package rather than an individual source module so internal source organization does not restrict implementation placement.
