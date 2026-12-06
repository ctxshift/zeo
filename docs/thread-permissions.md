# Thread-transfer permissions

Zeo derives two built-in properties. Transfer permission (`Send`) allows moving
a value to another thread. Shared-access permission (`Sync`) allows concurrent
access through shared references. They are compiler safety properties, not
ordinary interfaces that application code can implement to bypass checking.

`std.thread.require_send(&value)` and `std.thread.require_sync(&value)` assert these
properties during checking. They evaluate their argument once and produce no
runtime synchronization. They do not schedule work or make a value thread-safe.
Unsafe blocks do not disable these checks or ordinary aliasing checks.

| Value | Derivation |
| --- | --- |
| Scalars | Transfer and shared access |
| Records, tuples, arrays, enums | Every stored member must permit the operation |
| Shared reference `&T` | Requires shared-access permission for `T` |
| Exclusive reference `&mut T` | Transfer requires transfer permission for `T`; shared access requires shared-access permission for `T` |
| Closure | Capture permissions and a transferable result |
| Unstarted async task | Capture permissions plus transferable results and frame values |

Declare `local struct Handle { ... }` or `local resource struct Handle { ... }`
to prohibit transfer and concurrent sharing even when fields are plain scalars.
This is useful for thread-affine foreign handles. The restriction propagates
through containing values. Local-only construction, calls, and async execution
remain available. Resource cleanup obligations are independent of these traits.

Cancellation sources permit ownership transfer, but cannot be shared concurrently.
Their borrowed tokens are local because signaling is non-atomic.
`AtomicI32` permits transfer and concurrent sharing; `CellI32` permits transfer
but not sharing. See [the primitive contracts](interior-mutability.md).
The `std.sync` primitives enforce thread permissions and explicit cleanup:

- `Mutex<T>`, `RwLock<T>`, and `Arc<T>` own their inner value and require explicit cleanup via `std.sync.into_inner` / `std.sync.destroy` (locks) or `std.sync.arc_release` / `std.sync.arc_drop` (`Arc<T>`).
- `SpinLock<T>` (`std.sync.spinlock(value)`) is a freestanding-compatible, atomic-backed spinlock with `O(1)` `.bss` static zero-initialization and no OS or heap dependency (requiring lock-free 32-bit atomics or `--single-threaded`). It requires explicit `std.sync.into_inner` only when `T` owns resources, and traps on recursive lock acquisition in single-threaded targets.
- `Mutex<T>` and `SpinLock<T>` permit `Send` and `Sync` whenever `T` is `Send`; `RwLock<T>` requires `T` to be both `Send` and `Sync` when shared; `Arc<T>` always requires `T` to be both `Send` and `Sync`.
- Locking returns borrow-tracked guards (`MutexGuard<T>`, `RwReadGuard<T>`, `RwWriteGuard<T>`, `SpinGuard<T>`) with `guard_get` (`&T`), `guard_get_mut` (`&mut T`), `try_lock` / `try_read_lock` / `try_write_lock` (`Option<Guard>`), `unlock(move guard)`, and `cond_wait` / `cond_wait_timeout(&cv, &mut guard, timeout_ms)`. Guards are linear, thread-affine (`!Send`, `!Sync`), and cannot be leaked.
- `std.sync.spawn(closure)` spawns a zero-argument transferable closure returning `JoinHandle<R>` (no borrowed captures); `std.sync.spawn_scoped(closure)` returns a borrow-bearing `ScopedThread<R>` that may capture stack references (`!Sync` borrows such as `&CellI32` or `&Local` remain rejected) and must be joined via `std.sync.join(move handle)` before its borrowed storage ends or is destroyed.

The other initial primitive contracts conservatively keep cancellation tokens,
raw pointers, C callbacks, byte allocators/regions/slices, region owners, erased
views, and started task handles local. A raw pointer alone proves neither the
pointed-to storage's lifetime nor its synchronization contract. Reviewed atomic
and executor primitives can add specific contracts; there is no arbitrary user
annotation for asserting an unsafe transfer promise in this slice.

## Async promises and dependencies

`pub portable async fn work(...) -> ...` promises that the resulting task permits
thread transfer. The compiler checks the function's captures, result, all retained
frame locals and temporaries, and nested tasks. A body edit introducing an affine
value fails at this declaration even if no current caller schedules the task.
The modifier also works on module-visible or private async functions. Ordinary
async functions publish their inferred permission without making a promise.

The initial frame lowering retains all locals and temporaries, so inference is
conservative: it does not prove that an affine temporary dies before suspension.
Permission does not permit moving an active frame's address; stable storage and
executor ownership rules still apply. The current public started handle remains
local even if its unstarted task is portable.

The checked artifact records inferred task permissions. Any source change
currently rechecks the project; changed inferred permissions therefore recheck
dependent uses across compiler restarts. `--explain` reports observed permission
changes. C generation and object reuse remain separate: adding `local` to a
record changes its permission metadata without changing its C layout or name.
An unaffected local execution can reuse identical C and native objects after the
safety recheck. Fine-grained per-caller checking remains an optimization target.

[The transfer example](../examples/transfer.zeo) checks ordinary data and a
portable task before executing it in caller storage.
