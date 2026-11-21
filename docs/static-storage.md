# Static storage

Static declarations reserve program-lifetime storage with a compile-time
initializer. They follow the ordinary module, `pub`, and `private` visibility
rules. Local bindings can shadow their names.

```zeo
use intrinsic;

static TABLE: [i32; 3] = [20, 21, 42];
pub static TOTAL: AtomicI32 = intrinsic.atomic.i32(0);
static mut DEVICE_FLAGS: u32 = 0;
```

The compiler evaluates integer, boolean, and `f32`/`f64` float expressions,
deterministic `intrinsic.num.*` primitives, and eligible scalar function calls using
its bounded comptime evaluator. Structured literals, array repeats, enum
payloads, floating literals, and atomic/cell constructors can contain
compile-time values. Array repeats are limited to one million elements; their
expanded data also counts against the comptime memory limit. Reading other
statics, references in initializers, native calls, allocation and execution
storage are not supported in static initializers.
The emitted C uses data initializers, including brace initialization for wide
integers. No language startup constructors or shutdown destructors run.

Ordinary statics must permit concurrent shared access. Immutable plain data can
be read or borrowed; checked shared mutation uses primitives such as
`intrinsic.atomic.load`, `intrinsic.atomic.store` and `intrinsic.atomic.wrapping_fetch_add`. A shared `CellI32`
or thread-affine record is rejected. An aggregate containing atomics retains
writable physical storage for their implementation while checked code cannot
replace the aggregate or move a non-copy primitive out of it.

Every direct access to `static mut` requires an `unsafe` block. Its author must
provide synchronization and uphold aliasing across calls and threads. The checker
still rejects conflicts with visible live borrows inside the function. Disabling
runtime checks does not relax these compile-time rules or remove synchronization.

Static resource owners and unhandled results are rejected. The entry point must
initialize resource-bearing application state, lend or transfer it explicitly,
and release it before returning. See [the static-state example](../examples/static-state.zeo).

Borrow origins distinguish static storage from local storage. Static borrows can
be lent to ordinary functions or caller-stored tasks without tying them to a
local binding's scope. Function return signatures still use the existing input
lifetime relationships; standalone `'static` return signatures and references
stored in statics are not implemented yet.
