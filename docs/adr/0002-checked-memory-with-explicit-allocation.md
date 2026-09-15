# Combine checked memory access with explicit allocation

Ordinary code should have checked ownership and borrowing, with explicit allocators and an unsafe escape hatch. We accept the need for a checking discipline instead of relying entirely on programmer correctness; prefer checks based on function signatures and individual bodies, and measure their compilation cost before weakening guarantees. Lifetime syntax, cleanup behavior, and the precise safety contract remain undecided.
