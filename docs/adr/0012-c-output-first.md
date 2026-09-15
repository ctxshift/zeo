# Establish the first implementation through separate C output

The first implementation emits independently compiled C output, keeping semantic analysis separate from the backend. Reuse existing hosted and embedded toolchains while measuring build latency, runtime performance, diagnostics, and target compatibility early; add direct native code generation if evidence justifies it. C output alone does not establish the optimized-iteration performance target.

Use a conservative C11/C17-based subset without requiring C23. GCC/Clang and vendor compilers establish optimized and embedded support, with TinyCC optional on validated platforms. Check capabilities rather than assuming compiler equivalence, and separate cached objects by compiler, target, and options.
