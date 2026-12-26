# Atomics and interior mutability

Zeo provides opaque, move-only atomic scalars and a local integer cell. They
permit moving their owned storage when no borrow is live, require no heap or
cleanup, and hide their fields. Records, tuples, arrays, enums, and closures
that contain these cells also require explicit moves. This prevents an ordinary
struct copy from reading atomic storage while another thread updates it. Read the
contained integer through the API.

| API | Operations | Permissions |
| --- | --- | --- |
| `std.atomic.bool(value)` → `AtomicBool` | `load`, `store`, `compare_exchange`, `compare_exchange_weak` (optional `Ordering` arguments) | Transfer and concurrent shared access |
| `std.atomic.i32(value)` → `AtomicI32` | `load`, `store`, `wrapping_fetch_add`, `compare_exchange`, `compare_exchange_weak` | Transfer and concurrent shared access |
| `std.atomic.u32(value)` → `AtomicU32` | `load`, `store`, `wrapping_fetch_add`, `compare_exchange`, `compare_exchange_weak` | Transfer and concurrent shared access |
| `std.atomic.usize(value)` → `AtomicUsize` | `load`, `store`, `wrapping_fetch_add`, `compare_exchange`, `compare_exchange_weak` | Transfer and concurrent shared access |
| `std.atomic.i64(value)` → `AtomicI64` | `load`, `store`, `wrapping_fetch_add`, `compare_exchange`, `compare_exchange_weak` | Transfer and concurrent shared access |
| `std.atomic.u64(value)` → `AtomicU64` | `load`, `store`, `wrapping_fetch_add`, `compare_exchange`, `compare_exchange_weak` | Transfer and concurrent shared access |
| `std.cell.i32(value)` → `CellI32` | `std.cell.get(&cell)`, `std.cell.set(&cell, value)` | Transfer ownership; no concurrent sharing |

`wrapping_fetch_add` returns the previous value and explicitly wraps modulo 2ʷ for
integer atomics (not supported on `AtomicBool`). Atomic operations accept optional
`Ordering` arguments (defaulting to `Ordering.SeqCst`). A cell's shared reference
permits these audited operations only. It does not permit ordinary field mutation,
conflicting exclusive borrows, or moving storage that is still borrowed. Unsafe blocks
retain those unrelated checks.

`CellI32` uses ordinary local integer access and must not be shared across threads.
Its copied integer results carry no borrow. Atomic primitives use native atomic
operations when multithreaded (or plain non-atomic operations under `--single-threaded`);
disabling implicit runtime checks does not remove synchronization or change explicit
wrapping semantics.

## Target capabilities and runtime contracts

`--target-atomics none|32` declares whether lock-free 32-bit atomics are available.
The default is `32` on x86, x86-64, and AArch64 compiler hosts, and `none` elsewhere.
This is separate from `--target-pointer-bits`. Cross-target emission must supply
the correct declaration; it does not select or validate an entire target ABI.
Missing capabilities and unsupported widths produce Zeo diagnostics. Programs
using only local cells emit no atomic runtime. No OS, scheduler, or heap is added.

The C backend additionally rejects a target without its required native support:

- MSVC x86/x64/ARM64 uses aligned 32-bit `long` storage and fenced Interlocked
  intrinsics. Load uses compare-exchange without changing the value; store uses
  exchange. [Microsoft intrinsic contracts](https://learn.microsoft.com/en-us/cpp/intrinsics/interlockedcompareexchange-intrinsic-functions?view=msvc-170)
- GCC/Clang uses unsigned 32-bit storage with `__ATOMIC_SEQ_CST` operations and a
  compile-time `__atomic_always_lock_free` assertion. Signed results preserve the
  bits with `memcpy`. [GCC atomic contracts](https://gcc.gnu.org/onlinedocs/gcc/_005f_005fatomic-Builtins.html)

There is no runtime mutex, global lock table, `libatomic` fallback, or emulation
claim for unsupported microcontrollers. Ordinary creation/movement is legal only
under exclusive storage ownership. Every concurrent access must use the atomic
API. The internal casts remove a C reference's const qualification because the
underlying Zeo cell storage is physically mutable; they do not make arbitrary
immutable C objects mutable. Foreign code remains responsible for its unsafe
contracts and cannot use plain loads or stores concurrently with these atomics.

[The example](../../examples/atomics.zeo) shares an atomic counter locally and copies
its loaded integer into a local cell. Actual worker execution is a separate API.
