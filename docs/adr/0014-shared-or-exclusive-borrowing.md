# Check shared reading and exclusive mutation

Checked code permits shared read-only borrowing or exclusive mutable borrowing, with explicit synchronization/interior-mutability abstractions for exceptions. Reject release or arena reset that invalidates a live borrow, accepting restrictions on aliasing to make memory safety checkable; unsafe code can implement lower-level storage behind checked interfaces. Exact arena ergonomics and borrowing syntax remain open.
