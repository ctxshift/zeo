# Distinguish checked references from raw storage

Use distinct non-null checked references, bounded slices, and raw pointers, with optional references representing absence. Raw dereference, unchecked initialization assertions, and representation reinterpretation require unsafe code, accepting an explicit boundary so safe callers can rely on checked abstractions. Unsafe authorizes specified operations rather than globally disabling checks; exact initialization and pointer-representation rules remain open.
