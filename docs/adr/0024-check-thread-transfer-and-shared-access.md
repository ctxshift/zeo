# Derive and enforce thread-safety permissions

The compiler derives transfer and concurrent shared-access permissions from members and ownership, and executors enforce them when scheduling across threads. These built-in safety properties are distinct from ordinary explicitly implemented interfaces; low-level synchronization abstractions may supply unsafe contracts, and local-only tasks remain supported. Accept type-level restrictions to prevent safe code from silently moving thread-affine or unsafely shared state across threads.

Public async functions may promise cross-thread portability, with violating body edits rejected at that boundary. Without a declared guarantee, inferred permissions are published as dependencies and relevant callers are rechecked on change; safety rechecking does not inherently require machine-code regeneration.
