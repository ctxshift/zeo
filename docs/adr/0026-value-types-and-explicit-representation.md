# Use value types and explicit representation boundaries

Use records, tagged unions, enums, tuples, arrays, slices, and optionals with composition and interfaces; exclude classes and inheritance. Native layout is compiler-controlled, while C-compatible layout, alignment, and packed storage are explicit facilities, accepting layout annotations where external representation matters. Text is a borrowed immutable validated UTF-8 view distinct from bytes; owned strings use explicit allocators. Closures explicitly borrow or move captures in ordinary value storage, with explicit dynamic allocation and normal ownership/lifetime rules.

Local storage is not implicitly zeroed; require definite initialization before typed reads and complete initialization before exposing a safe whole-value reference. Partial resource construction retains explicit cleanup. Matches over closed variants are exhaustive unless an explicit fallback is provided, and consuming matches preserve ownership obligations.
