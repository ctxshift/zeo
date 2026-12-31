# Zeo Language Tour

This guide walks through the core implemented Zeo language features: primitives,
conversions, structured values, variants, typed errors, ownership, references,
and UTF-8 text. For related topics, see:

- [Source Grammar](../reference/source-grammar.md) — lexical structure and syntax
- [Generics, Interfaces, and Compile-Time Execution](../language/generics-and-comptime.md) — `std.comptime.eval`, reflection builders, generics, and interfaces
- [Memory, Byte Buffers, and Typed Regions](../language/memory-and-regions.md) — `Buffer`, `FixedAllocator`, `VectorStorage`, `Region`, and typed owner slots

## Implemented source subset

The [source grammar](../reference/source-grammar.md) supplies the spellings.
This tour covers the following language constructs:

- Ordinary named functions with explicit parameter and return types, direct
  calls, forward references, and recursion, plus explicit cross-unit inlining
  with `inline fn` (including on `pub` functions, generic functions, and `impl`
  methods for hot paths across separate compilation units in `iteration`
  builds). Parameters are non-reassignable.
- `bool`, `i1` through `i128`, `u1` through `u128`, `isize`, `usize`, and `void` results;
  boolean and integer parameters and bindings.
- Initialized `const` and `var` locals, optional type annotations, assignment to
  mutable locals, and nested lexical scopes. Duplicate names in one scope fail;
  a nested scope can shadow an outer binding.
- Explicit `return`, `tail return`, `if` / `else if` / `else` and `comptime if` (as statements or value-producing expressions, with untaken `comptime if` branches skipped during checking), `while`, `for i in start..end` exclusive range loops, optional `'label:` loop labels with `break 'label` / `continue 'label`, and `dispatch match` for direct-threaded computed-goto (`while` + `dispatch match`) and jump-table dispatch loops (spans up to 1024, or 4096 when dense).
  In native C builds, `tail return` guarantees tail-call lowering for direct or callback calls with matching C signatures when the compiler supports `musttail` and the call needs no floating-point environment restoration. Other calls use ordinary return semantics.
- Boolean literals, `!`, short-circuit `&&` / `||`, and same-type equality.
  integers also support `<`, `<=`, `>`, and `>=`; comparisons cannot chain.
- Checked `+ - * / %`, runtime negation, `~ & | ^`, `<< >>` on integers, and
  compound assignments (`+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`,
  `>>=`) on assignable places. Typed operands must agree, except that a shift
  count may have any integer type.
- Decimal, hexadecimal, octal, and binary integer literals, digit separators, and
  signed literal initialization including the signed minimum. Literal types
  follow annotations, returns, parameters, and typed operands; otherwise they
  default to `i32`. Typed values never convert implicitly. Out-of-range literals
  fail before code generation. `()` is the void value; assignment produces void.
- Byte character literals such as `b'/'`, `b'\n'`, and `b'\xFF'` have type `u8`.
  Each contains exactly one ASCII byte or an escape; Unicode characters require
  a text literal.
- UTF-8 files, an optional initial BOM, ASCII identifiers, comments, and trailing
  commas in parameter and argument lists.

For a standalone native executable, `fn main() -> i32` returns the host
process exit status. The observable range depends on the platform. C lowering
sequences call arguments and non-short-circuit operands left to right using
local temporaries; logical right operands execute only when required.

Non-void functions
need a structurally guaranteed return; the checker conservatively assumes a
loop may terminate. Floating-point and explicit numeric conversions are supported.
Language execution here uses stack locals and direct calls with
explicit heap allocation when a program requests it and no implicit cleanup. The hosted Rust compiler uses
its own standard-library allocations.

An integer literal must fit its annotated destination type. This program
is rejected because 256 exceeds the range of `u8`.

```zeo reject E0001 outside u8 range
const COUNT: u8 = 256;

fn main() -> i32 {
    _ = COUNT;
    return 0;
}
```

### Floating-point arithmetic

`f32` and `f64` support decimal/exponent literals, arithmetic, negation, and
comparisons. Context rounds a literal directly to its destination using
nearest/ties-even; unannotated floating literals default to `f64`. Finite literals
outside the destination range are rejected, even if rounding would produce the
largest finite value. Typed numeric values do not convert implicitly.

```zeo
fn main() -> i32 {
    const a: f32 = 1.00000011920928955078125;
    const b: f32 = 0.99999988079071044921875;
    if a * b - 1.0 == 0.0 && std.num.fma(a, b, -1.0) < 0.0 { return 42; }
    return 1;
}
```

Arithmetic preserves signed zeros, gradual underflow, infinities, and NaNs;
NaN payload identity is not promised. `std.num.fma(a, b, c)` explicitly requests a
single-rounding fused multiply-add. `std.num.is_nan`, `std.num.is_inf`, and `std.num.signbit`
classify values. Ordinary multiplication/addition does not implicitly fuse.

The float backend supports hosted x86-64, Linux AArch64 with GCC or Clang,
Apple Silicon macOS with Clang, Windows Arm64 with MSVC, freestanding Wasm,
and `wasm32-wasip3`.
Strict mode requires IEEE binary32/binary64, gradual underflow, and no excess
evaluation precision. Unsupported targets fail at C compilation.

Strict floating-point execution (`float-mode = "strict"`, the default) establishes
nearest/even rounding, gradual underflow, and masked floating-point exceptions
at program entry, thread startup, exported C entries, callback entries, and on
return from foreign calls and callbacks.

Default strict `build` uses MSVC `/fp:strict`, or GCC-compatible
`-ffp-contract=off -frounding-math -fexcess-precision=standard` and links `-lm`.
Use these options when compiling strict `emit-c` output independently.
Fast-math, finite-math-only, and detected MSVC contraction modes are rejected
unless `float-mode = "fast"` (`--float-mode fast`) is selected in a profile or
on the CLI. Fast mode enables native C floating-point operators, contraction,
and auto-vectorization (`/fp:fast` on MSVC; `-ffast-math -fno-finite-math-only
-ffp-contract=fast` on GCC/Clang) while preserving explicit IEEE layout checks
and bit-level intrinsics. Disabling integer runtime checks does not change
these floating-point rules.

### Explicit numeric conversions

Conversions name the destination type and never silently narrow a typed value:

```zeo
const n: i64 = 300;
const checked = std.num.exact(u8, n);       // Option.None
const fallback: u8 = std.num.value_or(checked, 0);
const low: u8 = std.num.truncate(u8, n);    // 44, low bits of the integer
const whole = std.num.round(i32, 2.5, std.num.nearest_even); // Option.Some(2)
```

| Primitive | Contract |
| --- | --- |
| `std.num.exact(T, value)` | Returns `Option<T>`; requires an exactly representable value |
| `std.num.assert_exact(T, value)` | Returns `T`; panics if exact conversion fails, even with runtime checks off |
| `std.num.truncate(T, value)` | Integer-to-integer only; keeps destination-width low bits, with two's-complement interpretation |
| `std.num.round(T, value, mode)` | Returns `Option<T>` after explicitly requested rounding; integer destinations still reject nonfinite or out-of-range results |

Rounding modes are `std.num.nearest_even`, `std.num.toward_zero`, `std.num.toward_positive`,
and `std.num.toward_negative`. Floating destinations permit directed overflow to
infinity or the largest finite value, gradual underflow, and rounded NaNs without
payload identity. Exact float conversions reject NaNs and inexact values;
infinities are preserved between float types. Floating zero sign is preserved.

`std.num.is_ok` and `std.num.value_or` work on any `Option<Number>`, including both
integer and float results. The fallback is evaluated eagerly, as with other
primitive arguments. Checked numeric operations (`std.num.checked_*`,
`std.num.exact`, `std.num.round`) return standard `Option<T>`, so they can be
named in signatures, stored in aggregates, and pattern-matched with `Option.Some`
and `Option.None` alongside `std.num.is_ok` and `std.num.value_or`.

Conversion of a literal examines its original exact spelling:
`std.num.exact(f32, 0.1)` is a failed result, while `const x: f32 = 0.1;` constructs a
rounded value and `std.num.exact(f64, x)` succeeds. Integer literals in conversions
can exceed the ordinary default `i32` range. Explicit rounding can produce
infinity from a literal such as `1e100`; ordinary out-of-range `f32` initialization
still fails during compilation. Runtime conversions use bits and unsigned
magnitudes, avoiding double rounding through `f64` and invalid C numeric casts.

### Integer safety and explicit alternatives

Logical integer width controls the value range, overflow and shift checks,
independently of storage size. Widths through 64 use a suitable native C carrier;
65–128-bit values use two 64-bit limbs with portable helpers, including long
division. No C `__int128` extension is required. An `i7` is not implicitly packed into seven storage bits; layout attributes like `repr(C, packed)` and `repr(C, align(N))` control C ABI struct packing and alignment (see the [C interoperability guide](../reference/c-interop.md)), while arbitrary packed bitfields remain later work.

`isize` and `usize` are distinct from fixed-width types. The current host build
supports the host's index width and validates it against C `uintptr_t` with a
static assertion. A different C target pointer width fails explicitly; selecting
and probing cross-compilation targets remains future work. Integer literals and
cached checked programs preserve the full 128-bit range without floating-point
serialization.

Ordinary overflow, division by zero, signed-minimum division by minus one,
and invalid shift counts panic in every profile with runtime checks enabled.
Explicit numeric alternatives preserve their own checks even in unchecked builds.
The hosted panic handler
writes a diagnostic to stderr and terminates with status 101 without unwinding
or running Zeo cleanup. Signed-minimum remainder by minus one is zero;
division truncates toward zero. Left shifts check representability (including
negative signed values); signed right shifts preserve the sign. Counts must be
nonnegative and less than the left operand's width, even for wrapping shifts.

The compiler-provided `num` family supports `checked_`, `wrapping_`, and
`saturating_` forms of `add`, `sub`, `mul`, `div`, `rem`, `neg`, `shl`, and `shr`.
Wrapping discards overflowing high bits; saturating clamps to the appropriate
bound. Both still panic on zero divisors and invalid shift counts. Checked
operations return `Option<T>`, including for these errors:

```zeo
const result: Option<i32> = std.num.checked_add(value, 1);
if std.num.is_ok(result) { return std.num.value_or(result, 0); }
return 0;
```

`std.num.value_or(result, fallback)` returns the value on `Option.Some` and the
fallback on `Option.None`; both arguments evaluate left to right, eagerly, like
ordinary calls. Because checked operations return standard `Option<T>`, their
results can also be matched with `Option.Some` / `Option.None` or named in
function signatures. A local binding or imported alias named `num` resolves only
when explicitly imported as a module alias.

For `std.comptime.eval`, reflected schemas, typed function builders, constrained
generics, inherent `impl Type` methods, interface methods, operators, and
associated items, see
[Generics, Interfaces, and Compile-Time Execution](../language/generics-and-comptime.md).

## Structured values

Records, tuples, and fixed arrays are ordinary copyable values in this initial
non-resource subset. Structs and enums owned by the current package can also
define associated functions and receiver methods in inherent `impl Type { ... }`
blocks. They can nest, pass to functions, and return by value:

```zeo
struct Point { x: i32, y: i32 }
struct Port(u16);
fn main() -> i32 {
    var point: Point;
    point.x = 12;
    point.y = 30;
    const port = Port(80);
    const points = [point, Point { x: 0, y: 0 }];
    const pair: (i32, u16) = (points[0].x + points[0].y, port.0);
    return pair.0;
}
```

Array types use `[T; N]`; `[value; N]` evaluates its value once and copies it to
each element. Lengths accept nonnegative integer literals and visible module
constants and local `const` values whose initializer can be evaluated at compile
time, such as `const CAPACITY: usize = 64;`. Module constants are evaluated at
compile time and inlined without native static storage. Empty
arrays need an element type from context. Records (including tuple structs such as `struct Port(private u16);` constructed
with `Port(80)` and accessed via `.0`) are nominal types; tuples and arrays with
equal element types and lengths are the same structural type. Single-field non-resource
wrapper structs preserve their inner ABI with `repr(transparent)`, work directly as
`HashMap<K, V>` keys around valid key types (`integer`, `bool`, `Text`), and opt into
`==`/`!=` and ordering comparisons (`<`, `<=`, `>`, `>=` via built-in `Order`)
using `derive(Eq, Ord)` or manual `impl Eq` / `impl Ord` blocks. Named record
literals support field shorthand (`Point { x, y }`), and unparenthesized braced struct
literals are disallowed directly in `if`, `while`, `for`, and `match` headers. Fields
follow module/public/file-private visibility. Tuple fields use `.0`, `.1`, and so on.
C storage uses naturally aligned structs, including wrappers for arrays so that copies
and function boundaries preserve value semantics. Empty records and arrays use a dummy
byte. Native layout is compiler-controlled; there is no C ABI, packing, or exact
byte-size promise unless `repr(C)` or `repr(transparent)` is specified.

Locals without initializers require an explicit type. The checker tracks nested
fields and constant array indices, merges initialization across continuing
branches, and rejects incomplete copies and reads. Dynamic-index reads require
the entire indexed array to be initialized; dynamic-index writes do not prove
which element was initialized. A loop body alone does not prove initialization
after the loop. `const` fields can be initialized once; repeated loop writes to
an outer uninitialized `const` are conservatively rejected. Storage is not
implicitly zeroed.

Local shared references use `const reference = &value` and `*reference`.
Borrowing requires the selected value to be fully initialized. A borrowed root
cannot be mutated while its shared borrow is live. See
[References and lifetime contracts](#references-and-lifetime-contracts) for
reference signatures, mutable borrows, and last-use lifetime analysis.

Statically out-of-range indices are errors in every build. Dynamic out-of-range
indices panic with status 101 when runtime checks are on. Unchecked builds omit
these guards, and the programmer must supply valid indices. Index values are
validated at their logical integer width before conversion to the C index type.

## Tagged variants and Option

Enums have unit, positional, or named payload variants. Construct only the
selected payload and inspect it through a `match` statement or expression:

```zeo
enum Reading { Missing, Number(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    return match value {
        Reading.Missing => 0,
        Reading.Number(number) => number,
        Reading.Point { x: a, y: b } => a + b,
    };
}
```

Arms may use either a block (`=> { ... }`) or a single-expression shorthand
(`=> expr,`), including diverging expressions such as `=> return false,`.
In statement position, `dispatch match` requests jump-table / computed-goto
dispatch lowering when writing interpreter or state-machine loops.

Unit construction accepts `Reading.Missing` or `Reading.Missing()`; positional
construction uses `Reading.Number(42)` and named construction uses
`Reading.Point { x: 12, y: 30 }`. Named payload fields obey field visibility.
Every constructed payload must be completely initialized. Payload fields cannot
be accessed directly on an enum; matches expose only the selected variant.

Pattern names bind immutable copies; `_` discards a copyable payload. Named
patterns may select a subset of fields. Arms run in source order, and an `if`
guard runs only after its pattern matches. If the guard is false, later arms
test the original scrutinee value and see any writes the guard made to outer
locals if that scrutinee could reach their pattern. A `return` in a guard exits
the enclosing function. Exhaustiveness
requires an unguarded arm for every variant or an unguarded `_` fallback.
Initialization after a match uses only arms that continue there.
`break`, `continue`, and `return` retain their enclosing targets inside arms.

The bootstrap provides `Option<T>` with `Option.Some(value)` and `Option.None()`.
`Some` can infer `T` from its argument; `None` requires context. Nested options,
record/array payloads, and copies through function boundaries are supported.
A visible declaration or module alias named `Option` shadows the bootstrap
name. `Option`, `struct`, `enum`, and tuples can hold borrow-bearing `Slice<T>`, `SliceMut<T>`, and `Text` values (with bare `Slice` and `SliceMut` as shorthand for `u8` slices; raw `&T`/`&mut T` fields remain restricted);
resource payloads follow the explicit ownership rules below.

Lowering uses a tag and a C union with naturally aligned payloads. No native tag
encoding or C ABI is promised. Match selection remains ordinary program control
flow in both checked and unchecked builds.

## Typed errors and deferred cleanup

`Result<T, E>` has `Result.Ok(value)` and `Result.Err(error)` variants. The
surrounding binding, parameter, or return type supplies its two type arguments.
Use `Result.Ok()` for a `void` success value. Match a result locally, return it,
pass responsibility to another binding or function, or explicitly discard it
with `_ = result`. A Result binding or aggregate containing results cannot leave
scope unhandled or overwrite a pending result. Static field and index selections
track individual results; dynamic selection requires handling or explicitly
discarding the remaining aggregate. Borrowing alone does not handle a result.
Propagation cannot abandon an earlier Result-valued operand of a call or
constructor that has not yet completed; bind and handle that value explicitly.
The bootstrap conservatively requires newly stored results to be handled before
a loop repeats; an explicit `break` can carry a result to the code after the loop.

```zeo
fn read() -> Result<i32, i32> { return Result.Err(7); }
fn process() -> Result<i32, i32> {
    const value = try read();
    return Result.Ok(value + 1);
}
```

`try` extracts `Result.Ok` or returns `Result.Err` from the enclosing
`Result`-returning function (whose error type must match exactly), and also
unwraps `Option<T>` inside an `Option<U>`-returning function (yielding the
`Option.Some` payload or returning `Option.None` after running cleanup).

`result.map_err(mapper)` preserves the success value and calls `mapper` on
the error branch. The mapper is a visible synchronous function taking the old
error and returning the new one. A `void` error calls a mapper with no
arguments. A borrowed return follows the mapper's lifetime contract with the
error payload. The mapped value is still a `Result` and keeps the success
payload's ownership and lifetime obligations. For a bound non-copy result, use
`(move result).map_err(mapper)`. Use
`try read().map_err(convert_error)` to propagate an error in the enclosing
function's declared error type.

`defer { ... }` runs on ordinary scope exits;
`errdefer { ... }` runs when an error leaves a Result-returning function. Both
run synchronously in reverse registration order across the scopes being left.
Expression forms such as `defer close();` are also accepted. Names resolve where
cleanup is registered; reads must be initialized at every exit that runs it.
Return values are evaluated and saved before cleanup executes.

Cleanup may match fallible operations and store both operation and cleanup
errors in an explicitly constructed result. It cannot use `try` to escape,
return from the enclosing function, break an enclosing loop, or suspend.
Loops inside cleanup may use their own break and continue. Panic invokes the
non-returning hosted handler with no cleanup unwinding. Result selection,
propagation, and explicit cleanup remain active with runtime safety checks off.

## Resource ownership and explicit moves

`resource struct` designates a non-copy owner. Records, tuples, arrays, enums,
Option, and Result containing owners inherit cleanup obligations. Every normal
exit, including a typed error return, must release, transfer, or explicitly leak
each initialized owner. The compiler inserts no destructor.

```zeo
resource struct Handle { id: i32 }
fn acquire() -> Handle { return Handle { id: 1 }; }
fn transfer(handle: Handle) -> Handle { return move handle; }
fn use_handle() -> void {
    const handle = acquire();
    defer release(move handle);
    const id = handle.id;
}
```

Here `release` is an explicitly implemented function. Existing owners need
`move` when passed by value, returned, or placed into another aggregate. Fresh
values can transfer directly. Reads, borrows, and repeated transfers of moved
storage are rejected. Static fields of ordinary aggregates can move separately;
inside a `resource struct`'s defining module, module-private field moves are also
permitted (allowing destructuring or releasing inner resource fields), while
outside the defining module designated resources must be transferred whole.
Replacing a live owner requires discharging
the previous obligation first. Arrays require static indices for owner transfers
and assignments, and repetition cannot duplicate or discard owners.

An unconditional deferred transfer reserves that place immediately, while its
move executes only during cleanup. `errdefer` permits success transfer and
releases on error; an error path that would read an already moved place is
rejected. When an `errdefer` transfers resource ownership, returning an unbranched
non-variant `Result` expression (such as `return helper();` or `return res;`) is
rejected unless you propagate with `try` or `match` it before returning
`Result.Ok(...)` or `Result.Err(...)`. Partial construction tracks only initialized fields. New owners must
be resolved before a loop repeats; a break may carry an owner out of the loop.
Moved outer storage must be reinitialized before another iteration. Loop
conditions cannot consume existing outer owners; express that decision inside
the body with an explicit break instead.

Consuming matches use `match move value` for existing owners, or match a fresh
value directly. Payload bindings receive ownership. Each variant must be handled
without guards or a discarding fallback; owning payloads cannot be omitted or
bound to `_`. Cleanup functions may return `Result<void, Error>` after consuming
an owner, or return it inside an error payload for retry. The caller must resolve
the returned owner's obligation.

The bootstrap exposes two explicit ownership operations:

- `std.ownership.leak(move value)` abandons cleanup intentionally. It performs no
  reclamation and does not waive borrowing or lifetime validity.
- `unsafe { std.ownership.assume_released(move value); }` is a trusted assertion for
  a release implementation, after it performs its actual resource-specific
  cleanup. The assertion itself performs no cleanup; auditing that contract is
  the unsafe block's responsibility. It is also useful for model resource tokens
  in conformance fixtures.

Unsafe blocks do not suppress ownership or borrowing checks.

## References and lifetime contracts

`&value` creates a shared reference; `&mut value` grants exclusive access to
mutable storage. Dereference whole values with `*reference`. Postfix field
access (`reference.field`), array/slice indexing (`reference[index]`), and
interface method calls (`reference.method()`) automatically dereference `&T`
and `&mut T` (raw pointers stay explicit inside `unsafe`) while enforcing
shared/exclusive mutability and disjoint field borrow rules. Shared references
copy, while exclusive references transfer with `move reference` or temporarily
reborrow with `&mut *reference`. When passing an existing `&mut T` place as a
call argument to a parameter expecting `&mut T`, the compiler automatically
reborrows it (`&mut *arg`), preserving all aliasing and borrow checks. A
`const` reference binding may still mutate its pointee when its type is `&mut T`.

```zeo
fn choose<'a>(left: &'a i32, right: &'a i32, take_left: bool) -> &'a i32 {
    if take_left { return left; }
    return right;
}
fn increment(value: &mut i32) -> void { *value = *value + 1; }
```

A returned reference must originate from an input permitted by the signature.
With one distinct input lifetime, the return lifetime can be omitted. Multiple
possible input lifetimes require named relationships. `where 'long: 'short`
allows a reference valid for `'long` to be shortened to `'short`. Functions are
checked independently; lifetime names are erased before C generation and do
not create extra function versions or runtime checks.

Local borrows end at their last use, including uses in deferred cleanup and
later loop iterations. Until then, conflicting reads, writes, and owner releases
are rejected. Static fields and array indices can be borrowed independently;
dynamic indices conservatively overlap the entire indexed storage. A parent
exclusive reference remains unavailable while a conflicting child is live.

Zeo supports references in parameters, returns, and `const` or `var` locals (including rebinding `var` references and `Slice<T>`/`SliceMut<T>`/`Text` views across branches and loops with escape and conflict checks). `Option`, `struct`, `enum`, and tuples can store `Slice<T>`, `SliceMut<T>`, and `Text` borrows. `Option`, `Result`, and tuple enum variants also accept `&T` and `&mut T` payloads. Unsafe boundaries can promote typed raw pointers via scoped (`borrow_raw`, `borrow_raw_mut`) and lease-bound (`ref_from_raw`, `mut_from_raw`) checked borrows while preserving ownership tracking. Direct storage of references in other aggregates and nested reference types remain unsupported. Assignment through a reference currently accepts plain values; replacing resource owners or pending Results requires a future explicit replacement operation.

## Memory and typed regions

For explicit byte allocators (`FixedAllocator` and hosted heap allocation),
`VectorStorage<T>`, generic typed slices `Slice<T>`/`SliceMut<T>` with
`split_at`/`split_at_mut`, `UninitBuffer`/`RawPointer`, scoped/lease-bound raw
borrows, scoped byte arenas (`Arena`/`Region`), and typed resource region slots
(`OwnerArena`, `OwnerRegion`, `RegionOwner`), see
[Memory, Byte Buffers, and Typed Regions](../language/memory-and-regions.md).

## UTF-8 text and owned strings

`std.text.validate` creates a borrowed `Text` view from bytes with a typed validation
error. `std.text.copy` and `std.text.c_string` explicitly use caller-supplied allocator
storage for `OwnedString` and zero-terminated `CString` owners. Owners require
explicit release, and borrowed views keep their storage alive. Validation and
allocation failures remain active with runtime checks off.

See [text operations and lifetime contracts](../language/text.md) and the runnable
[`examples/text.zeo`](../../examples/text.zeo) example.

## Concurrency and synchronization

`std.sync` provides explicit-cleanup OS/single-threaded synchronization and typed
thread handles, checked by Zeo's `Send`/`Sync` rules in
[Thread-transfer permissions](../language/thread-permissions.md):

- Typed locks and guards: `std.sync.mutex(value)` (`Mutex<T>`) and
  `std.sync.rwlock(value)` (`RwLock<T>`) alongside bare `Mutex`/`RwLock`, with
  `lock`/`try_lock`, `read_lock`/`try_read_lock`, `write_lock`/`try_write_lock`,
  `guard_get(&g)`, `guard_get_mut(&mut g)`, `unlock(move g)`, `into_inner(move lock)`,
  and `destroy(move lock)`.
- Condition variables: `std.sync.condvar()`, `cond_signal`, `cond_broadcast`,
  `cond_wait(&cv, &mu_or_mut_guard)`, and
  `cond_wait_timeout(&cv, &mu_or_mut_guard, timeout_ms) -> bool`.
- Shared ownership: `std.sync.arc(val)` / `try_arc(val)` (`Arc<T>`),
  `arc_clone(&a)`, `arc_get(&a)`, `arc_count(&a)`, `arc_release(move a) -> Option<T>`,
  and `arc_drop(move a)`.
- Safe closure threads: `std.sync.spawn(closure) -> JoinHandle<R>` (owned
  captures; stores cleanly in containers for persistent worker pools) and
  `std.sync.spawn_scoped(closure) -> ScopedThread<R>` (borrows stack storage until
  `std.sync.join(move handle)`).
- Freestanding spinlocks and atomics: `SpinLock<T>` (`std.sync.spinlock(value)`,
  lowering all-zero initializers in `O(1)` `.bss` static storage without OS or
  heap dependencies) and lock-free scalar cells (`AtomicBool`, `AtomicI32`,
  `AtomicU32`, `AtomicUsize`, `AtomicI64`, `AtomicU64`). See
  [Atomics and interior mutability](../language/interior-mutability.md) and
  [Static storage](../language/static-storage.md).

## Self-hosting

Zeo's self-hosted compiler lives in `compiler/` and can rebuild itself from
source. The generated-C bootstrap snapshot lets a supported C toolchain build
the initial Zeo compiler. The Rust compiler remains available as a bootstrap
seed and independent behavioral reference. See [how Zeo builds itself](../architecture/bootstrap.md)
and [project commands with the self-hosted compiler](self-hosted-cli.md).

## Nonblocking TCP connections

`std.net.connect_nonblocking(host, port)` resolves the host synchronously before
starting a nonblocking TCP connection. When a caller already has an IPv4 address,
`std.net.connect_addr4_nonblocking(address, port)` skips name resolution. It takes
the same `u32` address and `u16` port returned by `std.net.listener_addr4`
(for example, 2130706433 represents 127.0.0.1). Both calls return an owned
`TcpStream` on success. Wait for writable readiness and check
`std.net.stream_error` before using the stream.
