# Language design vocabulary

Shared terms for the general-purpose language design interview.

## Language

**Optimized iteration build**:
A build intended for routine development with usable optimized execution, targeting under two seconds after a private implementation edit on a defined benchmark and a provisional 5% runtime-performance budget relative to a shipping build.
_Avoid_: ReleaseFast equivalent, shipping build

**Shipping build**:
A build intended to pursue maximum runtime optimization, with compilation latency measured separately from the optimized iteration target.
_Avoid_: Optimized iteration build

**Explicit cleanup**:
Programmer-written resource release, performed directly or scheduled with defer, without implicit destruction of owning values. This does not require individually releasing local stack storage or every allocation in an arena.
_Avoid_: Automatic destruction, manually freeing every value

**Module**:
A directory-based grouping of source files sharing module-visible declarations; subdirectories define separate modules. A module provides a visibility boundary and is not itself a single C translation unit or object file.
_Avoid_: Source file, C translation unit

**Package**:
A versioned dependency containing one or more modules and defining ownership for interface implementations. An implementation's package must own its interface or its type.
_Avoid_: Module, source directory

**Cleanup obligation**:
A designated resource owner's requirement for explicit cleanup, ownership transfer, or an explicit decision to leak on normal exit. The compiler checks this obligation without inserting implicit destruction.
_Avoid_: Automatic cleanup

**Borrow lease**:
A capability that keeps a borrow live without carrying a usable pointer.
An unsafe wrapper can bind a raw byte range to a shared lease to produce a
checked slice with the same lifetime.

**Completion obligation**:
A started task's requirement to finish before storage it still uses is reclaimed, including borrowed data. Explicitly leaking a resource does not discharge this lifetime requirement.
_Avoid_: Cleanup obligation, freeing the task handle

**File-private declaration**:
A declaration accessible only within its source file, including when other files belong to the same module.
_Avoid_: Module-private declaration

**Cooperative cancellation**:
A request for a task to finish through defined cancellation points and cleanup, followed by waiting for completion before reclaiming its storage. The request does not guarantee immediate termination.
_Avoid_: Forced task destruction

**Cancellation shield**:
An explicit scope that defers ambient task cancellation during necessary asynchronous shutdown while preserving pending requests. It does not promise bounded completion.
_Avoid_: Ignoring cancellation, forced completion
