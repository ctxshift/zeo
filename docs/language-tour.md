# Zeo Language Tour

This guide walks through the currently implemented Zeo language features,
compile-time evaluation, generics, ownership, references, memory regions, and
UTF-8 text. For the exact syntax, see the [source grammar](source-grammar.md).

## Implemented source subset

The [source grammar](source-grammar.md) supplies the spellings. This
bootstrap supports:

- Ordinary named functions with explicit parameter and return types, direct
  calls, forward references, and recursion. Parameters are non-reassignable.
- `bool`, `i1` through `i128`, `u1` through `u128`, `isize`, `usize`, and `void` results;
  boolean and integer parameters and bindings.
- Initialized `const` and `var` locals, optional type annotations, assignment to
  mutable locals, and nested lexical scopes. Duplicate names in one scope fail;
  a nested scope can shadow an outer binding.
- Explicit `return`, `if` / `else if` / `else`, `while`, `break`, and `continue`.
- Boolean literals, `!`, short-circuit `&&` / `||`, and same-type equality.
  integers also support `<`, `<=`, `>`, and `>=`; comparisons cannot chain.
- Checked `+ - * / %`, runtime negation, `~ & | ^`, and `<< >>` on integers.
  Typed operands must agree, except that a shift count may have any integer type.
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

The bootstrap entry convention is `fn main() -> i32`; its result becomes the
host process exit status (whose observable range is platform-dependent). This
is a bootstrap convention, not a completed application/runtime API. C lowering
sequences call arguments and non-short-circuit operands left to right using
local temporaries; logical right operands execute only when required.

This is a subset, not full 0.1 conformance. Several deferred design features
remain unimplemented. Non-void functions
need a structurally guaranteed return; the checker conservatively assumes a
loop may terminate. Floating-point and explicit numeric conversions are supported.
Language execution here uses stack locals and direct calls with
explicit heap allocation when a program requests it and no implicit cleanup. The hosted Rust compiler uses
its own standard-library allocations.

### Floating-point arithmetic

`f32` and `f64` support decimal/exponent literals, arithmetic, negation, and
comparisons. Context rounds a literal directly to its destination using
nearest/ties-even; unannotated floating literals default to `f64`. Finite literals
outside the destination range are rejected, even if rounding would produce the
largest finite value. Typed numeric values do not convert implicitly.

```text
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

The current float backend validates hosted x86-64 and `wasm32-wasip3` with IEEE binary32/binary64, hardware subnormals, and no excess evaluation precision. Other targets fail explicitly; software floating point and embedded ports remain future work.

Functions that use floats establish nearest/even and disable flush-to-zero at
entry, rather than around each arithmetic operation. They replace the incoming
floating environment; foreign-call preservation/entry wrappers remain future
boundary work. There are no forced `volatile` arithmetic temporaries. Remaining
function-entry/helper costs have not been benchmarked.

`build` uses MSVC `/fp:strict`, or GCC-compatible
`-ffp-contract=off -frounding-math -fexcess-precision=standard` and links `-lm`.
Use these options when compiling float-containing `emit-c` output independently.
Fast-math, finite-math-only, and detected MSVC contraction modes are rejected.
Disabling integer runtime checks does not change these floating-point rules.

### Explicit numeric conversions

Conversions name the destination type and never silently narrow a typed value:

```text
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
division. No C `__int128` extension is required. An `i7` is not implicitly packed into seven storage bits; layout attributes like `repr(C, packed)` and `repr(C, align(N))` control C ABI struct packing and alignment (see the [C interoperability guide](c-interop.md)), while arbitrary packed bitfields remain later work.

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

```text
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

## Bounded compile-time execution

`std.comptime.eval(expression)` executes checked integer, `f32`/`f64` float, and
boolean code and substitutes its scalar result before C emission. Eligible
functions use scalar parameters, locals, aggregates/options internally,
assignments, branches, loops, deterministic `std.num.*` primitives (including
float classification, `fma`, `to_bits`/`from_bits`, `checked_*`, `wrapping_*`,
`saturating_*`, `exact`, `assert_exact`, `truncate`, `round`, `is_ok`, and
`value_or`), and calls to other eligible functions. Logical integer widths,
checked arithmetic, IEEE floating-point arithmetic, and short-circuit evaluation
match runtime semantics. Invalid arithmetic remains an error with runtime checks
disabled. Returning non-scalar aggregates directly from `std.comptime.eval`,
references, allocation, native calls, and other effects remain outside the
evaluator subset. A comptime expression cannot capture runtime locals.

`std.comptime.pointer_bits()` exposes the selected pointer width. The
`--target-pointer-bits 16|32|64` option controls `usize`/`isize` checking and defaults
to the bootstrap host width. Generated C using pointer-sized types asserts that
the C target agrees; this option alone does not configure a cross C toolchain.

Declare an integer or boolean input file with `--comptime-input NAME=FILE`, then
read its value with `std.comptime.input.NAME()`. Each file is limited to 4096 bytes.
The compiler snapshots declared file contents before checking; contents, target
width, and evaluator limits participate in checked-cache keys. Ambient file,
environment, and native-tool access are unavailable to evaluated code.

Limits apply across evaluations in a compilation:

- `--comptime-steps N`: statement/expression steps (default 100000).
- `--comptime-memory N`: conservative cumulative allocation charge in bytes
  (default 16777216; each evaluator step charges 1024 bytes, without refunds).
- `--comptime-ms N`: wall-clock time (default 1000 milliseconds).
- Calls have an additional fixed depth limit of 128.

A zero limit disables evaluation by making it fail immediately. Limit failures
produce a source diagnostic and publish no successful checked result or executable.

### Reflected schemas and record generation

A schema is a compile-time list of named, typed record fields. It carries no
runtime metadata. `reflect.fields(Type)` inspects a concrete record in the
schema declaration's scope; every reflected field must be visible there.
`reflect.select(schema, field)` selects a named field, and `reflect.record(schema)`
constructs a new nominal record declaration:

```text
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Generated = reflect.record(Shape);
```

Generated fields are public, retain their concrete types, and use ordinary
construction, layout, ownership, and field-access checks. Resource classification
is preserved, including when selecting a subset of fields. Forward dependencies
are resolved before checking; cyclic generators are errors.

A defining module may intentionally export a `pub schema` for selected private
fields. Consumers use that authorized schema through their import; direct
reflection of the original private fields is still rejected. These generators
operate on typed declarations, never source-text macros. Ordinary generic
functions still cannot inspect unknown fields of unconstrained parameters.
Reflection applies the configured step, allocation, and time budgets separately
to each top-level schema, record generator, or function builder. Nested schema
and type dependencies share that root's budget and dependency-depth limit;
adding independent generators does not consume another generator's allowance.
The allocation budget conservatively charges work within each root, rather than
measuring total compiler memory. Timing counters still report project-wide work.

### Typed function builders

A concrete function signature can receive a body from an authorized schema:

```text
comptime fn total(value: &Generated) -> i32 = reflect.sum(Shape);
comptime fn first(value: &Generated) -> i32 = reflect.project(Shape, x);
comptime fn view<'a>(value: &'a Generated) -> &'a i32 = reflect.borrow(Shape, x);
```

The initial builders accept one concrete record parameter (or a reference),
with at most 128 schema fields. `sum` adds nonempty numeric fields in schema
order using typed temporaries. `project` returns a selected field value, and
`borrow` returns its shared reference. Field names and types must agree with
the parameter, and normal field visibility still applies at the function's
own declaration. An exported schema does not grant access to private values.

Generated operations pass through ordinary signature, lifetime, ownership,
and arithmetic checks before C emission. Borrowing a temporary or copying a
resource remains invalid. Bodies contain no runtime reflection. Generated
functions use the same independently reusable native artifacts as generic
specializations; schema and builder changes recheck code and rebuild changed
outputs. Generic function builders and arbitrary statement-builder APIs remain
outside this initial contract.

## Constrained generic functions

Ordinary generic functions declare their required operations through interfaces.
Their bodies are checked even when never called. Explicit type arguments use
`function::<Type>(arguments)`; `comptime` value arguments specialize a function
on an integer or boolean literal, or a forwarded comptime parameter.

```text
interface Measure { fn measure(value: &Self) -> i32; }
impl Measure for i32 {
    fn measure(value: &Self) -> i32 { return *value; }
}
fn score<T: Measure, comptime Bonus: i32>(value: &T) -> i32 {
    return T.measure(value) + Bonus;
}
fn main() -> i32 {
    const value = 41;
    return score::<i32, comptime 1>(&value);
}
```

Implementations must match the interface's parameter, result, and lifetime
contracts. Their package must own either the interface or the implementing
type; overlapping implementations are errors. Calls select concrete functions
with static dispatch, without an interface allocation or runtime method table.
Nested generic calls retain the defining function's lookup and privacy context.

Unknown type parameters are conservatively treated as non-copy values: transfer
them with `move`, or borrow them using `&T` and `&mut T`. Their fields and numeric
operations are unavailable without an interface operation. Concrete type
arguments can be scalars, aggregates, or borrow-bearing `Slice`, `SliceMut`, and `Text` values, but cannot currently contain raw `&T`/`&mut T` fields or pending Results. Lifetime parameters on types, implementations, and functions are supported and inferred at calls.

The subset supports function templates, generic `struct` and `enum` types, and generic `impl` blocks. Interface bounds (`T: Measure`), `comptime` value parameters (`comptime N: usize`), and lifetime parameters (`'a`) are supported symmetrically on `fn`, `struct`, `enum`, and `impl` declarations. Generic interface methods, arbitrary comptime expressions, and value-dependent types remain outside this subset. Comptime parameters keep their declared types inside specialized bodies. Generic-parameter shadowing is rejected, and each compilation is limited to 256 concrete specializations.

Value declarations accept type, bound, comptime, and lifetime parameters: `struct Pair<T, U> { first: T, second: U }`, `struct Fixed<T, comptime N: usize>`, `struct RefBox<'a, T: Measure>`, and `enum Maybe<T> { None, Some(T) }`. Instantiate a record with `new Pair<i32, bool> { first: 42, second: true }`. Enum variants use the expected instantiated type, for example `const value: Maybe<i32> = Maybe.Some(42);`. Every specialization has its own layout, and a generic type without its arguments is an error.

### Methods and operators

A method whose first parameter is `Self` or a reference to `Self` also supports
receiver syntax: `value.method(arguments)`. The receiver must have the exact
parameter type; use `(&value).method()` when borrowing is required. Calls keep
ordinary move, borrow, lifetime, and argument evaluation rules.

Different types can provide methods with the same name. If a type implements
multiple visible interfaces with that name, qualify the call as
`Interface.method::<Type>(receiver, arguments)`. Inside a constrained generic
function, `T.Interface.method(receiver, arguments)` selects a declared bound.
Free functions allow only one signature per name in each scope.

The initial custom operator is `+`, using the explicit contract
`interface Add { fn add(left: Self, right: Self) -> Self; }`. A generic body
with `T: Add` binds `left + right` to that contract before specialization.
Ordinary concrete integer and float arithmetic retains its primitive semantics.
Operators do not search for conversions. Other custom operators and inherent
method declarations are outside the current subset.

### Associated items and defaults

Interfaces can declare associated types, integer or boolean constants, and
default methods. Implementations supply required items and can override defaults:

```text
interface Source {
    type Item = i32;
    const OFFSET: i32 = 1;
    fn get(value: &Self) -> Self.Item;
    fn consume(value: Self.Item) -> i32;
    fn score(value: &Self) -> i32 {
        return Self.consume(Self.get(value)) + Self.OFFSET;
    }
}
```

An implementation defines an associated type with `type Item = Type;` and a
constant with `const OFFSET: i32 = 2;`. A constrained function names the items
through its type parameter, such as `T.Item` or `T.OFFSET`. Associated types are
opaque while checking a generic body, including when the interface supplies a
default type. Default method bodies are checked independently of concrete uses.

Default methods and default associated types resolve names in the interface's
defining file and module. Overrides resolve names in their implementation's
defining file and module. Import order and caller declarations cannot change
that lookup. A package can implement a foreign interface for its own wrapper
around a foreign type; it cannot implement a foreign interface directly for a
foreign type. Two implementations of the same interface and type are rejected.

Associated type definitions currently require concrete types without embedded
borrows or pending Results; they cannot depend on another associated item.
Associated constants currently require integer or boolean literals.

## Structured values

Records, tuples, and fixed arrays are ordinary copyable values in this initial
non-resource subset. They can nest, pass to functions, and return by value:

```text
struct Point { x: i32, y: i32 }
fn main() -> i32 {
    var point: Point;
    point.x = 12;
    point.y = 30;
    const points = [point, new Point { x: 0, y: 0 }];
    const pair: (i32, bool) = (points[0].x + points[0].y, true);
    return pair.0;
}
```

Array types use `[T; N]`; `[value; N]` evaluates its value once and copies it to
each element. Lengths accept nonnegative integer literals and visible module
constants and local `const` values whose initializer can be evaluated at compile
time, such as `const CAPACITY: usize = 64;`. Module constants are evaluated at
compile time and inlined without native static storage. Empty
arrays need an element type from context. Records are nominal types; tuples and
arrays with equal element types and lengths are the same structural type.
Fields follow module/public/file-private visibility. Tuple fields use `.0`,
`.1`, and so on. C storage uses naturally aligned structs, including wrappers
for arrays so that copies and function boundaries preserve value semantics.
Empty records and arrays use a dummy byte. Native layout is compiler-controlled;
there is no C ABI, packing, or exact byte-size promise for these types.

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
selected payload and inspect it through a match:

```text
enum Reading { Missing, Number(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    match value {
        Reading.Missing => { return 0; }
        Reading.Number(number) => { return number; }
        Reading.Point { x: a, y: b } => { return a + b; }
    }
}
```

Unit construction accepts `Reading.Missing` or `Reading.Missing()`; positional
construction uses `Reading.Number(42)` and named construction uses
`new Reading.Point { x: 12, y: 30 }`. Named payload fields obey field visibility.
Every constructed payload must be completely initialized. Payload fields cannot
be accessed directly on an enum; matches expose only the selected variant.

Pattern names bind immutable copies; `_` discards a copyable payload. Named
patterns may select a subset of fields. Arms run in source order, and an `if`
guard may reject an otherwise matching arm. Guarded arms do not establish
exhaustiveness: every variant needs an unguarded arm, or an unguarded `_`
fallback. Initialization after a match uses only arms that continue there.
`break`, `continue`, and `return` retain their enclosing targets inside arms.

The bootstrap provides `Option<T>` with `Option.Some(value)` and `Option.None()`.
`Some` can infer `T` from its argument; `None` requires context. Nested options,
record/array payloads, and copies through function boundaries are supported.
A visible declaration or module alias named `Option` shadows the bootstrap
name. `Option`, `struct`, `enum`, and tuples can hold borrow-bearing `Slice`, `SliceMut`, and `Text` values (raw `&T`/`&mut T` fields remain restricted);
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

```text
fn read() -> Result<i32, i32> { return Result.Err(7); }
fn process() -> Result<i32, i32> {
    const value = try read();
    return Result.Ok(value + 1);
}
```

`try` extracts success or returns the error from the enclosing function, whose
error type must match exactly. `defer { ... }` runs on ordinary scope exits;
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

```text
resource struct Handle { id: i32 }
fn acquire() -> Handle { return new Handle { id: 1 }; }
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
mutable storage. Dereference with `*reference`. Shared references copy, while
exclusive references transfer with `move reference` or temporarily reborrow
with `&mut *reference`. A `const` reference binding may still mutate its pointee
when its type is `&mut T`.

```text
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

Zeo supports references in parameters, returns, and `const` or `var` locals (including rebinding `var` references and `Slice`/`SliceMut`/`Text` views across branches and loops with escape and conflict checks). `Option`, `struct`, `enum`, and tuples can store `Slice`, `SliceMut`, and `Text` borrows; storing raw `&T`/`&mut T` references inside aggregates and nested reference types remain unsupported. Assignment through a reference currently accepts plain values; replacing resource owners or pending Results requires a future explicit replacement operation.

## Explicit byte buffers

`std.mem.fixed(&mut bytes)` creates a `FixedAllocator` retaining
the exclusive borrow of a `[u8; N]` array. This first allocator supports one
outstanding allocation; release permits another allocation from its capacity.

```text
var storage: [u8; 64] = [0; 64];
var allocator = std.mem.fixed(&mut storage);
defer std.mem.end(move allocator);
var buffer = try std.mem.allocate(&mut allocator, 16, 0);
const bytes = std.mem.slice_mut(&mut buffer);
bytes[0] = 42;
std.mem.release(move buffer);
```

`std.mem.allocate(allocator, length, fill)` returns `Result<Buffer, AllocError>`;
`AllocError.OutOfMemory` represents unavailable capacity. The initialized bytes
have the requested fill value. `std.mem.allocate_or_panic` explicitly chooses panic
on failure, including when implicit runtime checks are off. Release consumes
the buffer and uses its retained allocator pointer; callers do not supply an
allocator again. `std.mem.end` consumes the allocator after dependent owners and
borrows end. Neither operation inserts resource destructors.

`std.mem.resize(&mut buffer, new_length, fill)` returns `Result<void, AllocError>`.
Growth fills new bytes; shrinkage changes the visible length. A capacity failure
leaves the buffer and its contents unchanged. A fixed allocator remains exclusive
to that buffer, so its resize never moves storage. Live slices prevent resize.

Hosted programs can opt into `std.mem.heap()` and `std.mem.allocate_heap(&heap, length,
fill)`. The latter returns `Result<Buffer, AllocError>`; the
`std.mem.allocate_heap_or_panic` variant chooses panic on failure. One heap
capability supports multiple live buffers. `std.mem.resize` may move a heap buffer,
so its slices must end first. `std.mem.release` frees its allocation; `std.mem.end`
consumes the heap capability after every dependent buffer is released. No
allocation or cleanup occurs implicitly.

Typed `VectorStorage<T>` gives a library implementation contiguous owner slots
without byte casts. `std.storage.fixed(&mut slots)` borrows an array of
`OwnerStorage<T>`; `std.storage.heap(T, &heap, capacity)` allocates slots and returns
`Result<VectorStorage<T>, AllocError>`. Generic code can use
`var slots: VectorStorage<T> = try std.storage.heap(&heap, capacity)` to infer the
element type from the annotation. The [Vec example](../examples/vec_storage.zeo)
keeps its growth policy in Zeo. `std.storage.push` transfers `T` into the
next slot and returns it in `Result.Err` when full. `std.storage.pop` returns an
`Option<T>`, and `std.storage.get`/`get_mut` lend a checked reference. A heap store
can grow with `std.storage.grow`; a fixed store reports `AllocError.OutOfMemory`
when its capacity is exceeded. `std.storage.end` consumes an empty store and frees
heap slots. Stored values must be popped and released explicitly before end.
The slots accept plain values and resource owners without borrowed fields or
pending Results. A Zeo library can set its own growth policy around these
operations.

`std.mem.slice(&buffer)` produces a shared `Slice`; `std.mem.slice_mut(&mut buffer)`
produces an exclusive, non-copy `SliceMut`. Index with `usize`; `std.mem.len(slice)`
returns `usize`. Bounds checks follow `--runtime-checks`. An unchecked out-of-range
access violates the programmer's preconditions. A slice keeps its buffer live,
and a buffer keeps its allocator live even after its last ordinary read.
An exclusive slice can be passed to helpers through sequential `&mut SliceMut`
reborrows, including from a `const` slice binding. The checker rejects
overlapping mutable reborrows and mutation through a shared `&SliceMut`.
Helpers can express these relationships as `Buffer<'a>` and `Slice<'a>`:

```text
fn allocate<'a>(allocator: &'a mut FixedAllocator)
    -> Result<Buffer<'a>, AllocError> {
    return std.mem.allocate(&mut *allocator, 16, 0);
}
```

`std.mem.allocate_uninit` and `std.mem.allocate_uninit_or_panic` return `UninitBuffer`
owners. They provide no safe initialized slice. `std.mem.raw(&mut buffer)` exposes
a `RawPointer`; `std.mem.raw_read(pointer, index)` and
`std.mem.raw_write(pointer, index, byte)` require `unsafe`, valid live storage, and
an in-range address. Reads additionally require initialized bytes.
`unsafe { std.mem.assume_init(move buffer) }` asserts that every byte is initialized
and returns a `Buffer`. The assertion performs no initialization or validation.
Raw pointers carry no checked lifetime; auditing raw accesses remains the
caller's responsibility. These unsafe requirements remain with checks off.

Current limits: byte storage only, initialized bindings for memory capabilities, and no raw `&T`/`&mut T` fields inside aggregates. Local `var` rebinding of `Slice`, `SliceMut`, and `Text` views is supported, and `Option`, `struct`, `enum`, and tuples can store `Slice`, `SliceMut`, and `Text` values. Compound memory types at function boundaries use one common lifetime. Buffers contain
allocator/data pointers and a length; slices
contain a data pointer and length, without per-allocation headers. On MSVC the
allocation helper remains out of line to avoid an observed MSVC 19.44 `/O2`
miscompilation covered by the runtime-input tests. Other compilers may inline it.

### Scoped byte arenas

`std.arena.init(&mut backing)` borrows a caller-owned `[u8; N]` array. Start one
session with `std.arena.begin(&mut arena)`, then allocate multiple disjoint views:

```zeo
var backing: [u8; 64] = [0; 64];
var arena = std.arena.init(&mut backing);
defer std.arena.end(move arena);
var session = std.arena.begin(&mut arena);
defer std.region.end(move session);
const first = try std.region.allocate(&session, 16, 0);
const second = try std.region.allocate(&session, 16, 0);
first[0] = 40;
second[0] = 2;
const answer = first[0] + second[0];
std.region.reset(&mut session); // Both views have reached their last use.
```

`std.region.allocate(&session, length, fill)` returns
`Result<SliceMut, AllocError>`. Allocation advances a byte offset; exhaustion
returns `AllocError.OutOfMemory` without changing it. Zero-length allocations
are allowed. There is no heap allocation or per-allocation header. Each view
holds a pointer and length; the compiler tracks its session dependency and
disjointness. Slice views and `Result`s containing exclusive views require
explicit moves and can cross function boundaries or be stored in `Option`,
`struct`, `enum`, and tuple containers.

Reset and end require all dependent views to have reached their last use.
`std.region.end(move session)` consumes the session and resets its arena;
`std.arena.end(move arena)` then releases the backing-array borrow. Both operations
leave the byte contents alone. Reset does not perform resource cleanup.
Allocation exhaustion remains a typed error with runtime checks disabled;
only slice bounds checks follow the runtime-check setting.

`Arena<'a>`, `Region<'a>`, and `SliceMut<'a>` use the existing lifetime contracts.
A helper returning a view from a session is conservatively treated as borrowing
that session; its signature does not promise a fresh disjoint allocation.
Arbitrary typed arena objects and unrestricted region relationships are not
part of the byte-allocation interface.

### Resources in typed regions

Resource storage uses a separate typed slot array so generated C preserves
object alignment and type rules. The slots contain no initialized resource
until `std.region.place` transfers one into a successful reservation:

```zeo
var backing = [std.region.storage(File); 4];
var arena = std.arena.owners(&mut backing);
defer std.arena.end(move arena);
var session = std.arena.begin(&mut arena);
defer std.region.end(move session);
const slot = try std.region.reserve_owner(&session);
const file = new File { id: 42 };
const stored = std.region.place(move slot, move file);
const view = std.region.borrow(&stored);
const id = (*view).id;
close(std.region.take(move stored));
std.region.reset(&mut session);
```

`std.region.storage(T)` creates vacant `OwnerStorage<T>`. `std.arena.owners` borrows
an array of these slots as `OwnerArena<T>`; `std.arena.begin` creates its exclusive
`OwnerRegion<T>` session. `std.region.reserve_owner` returns
`Result<VacantSlot<T>, AllocError>`. Reservation failure changes no slot.
`std.region.place` consumes the reservation and resource, cannot fail, and returns
`RegionOwner<T>`. `std.region.borrow` returns a shared checked reference. `std.region.take`
consumes the handle, vacates its slot, and transfers the resource back to the
caller for explicit release. `std.region.cancel` consumes an unused reservation.

Both reservations and initialized owner handles must be resolved before reset
or end, including when they have no further reads. Borrowing a stored resource
prevents taking its handle until the borrow ends. Reset never releases external
resources. Fallible construction should use `errdefer std.region.cancel(move slot)`
before acquiring the resource, as shown in
[`examples/region_owners.zeo`](../examples/region_owners.zeo).

That executable example also provides a concrete two-entry owning collection:
`insert` returns the collection on success, or both the collection and the
uninserted owner on failure; `drain` explicitly takes and closes each owner.
Its ordinary tuple/Option implementation requires no special collection
operation in the compiler. General generic `struct`, `enum`, and `impl`
collections with interface bounds, `comptime` parameters, and lifetimes are
supported.

Typed slots use a reservation flag and an aligned C union. Reservation scans
for a vacant slot; take/cancel vacate one slot; reset/end scan the array.
No operation allocates from a heap or invokes implicit resource cleanup.
Currently stored resource types cannot themselves contain checked lifetime
dependencies or pending Results. Capability lifetime arguments, for example
`RegionOwner<'a, File>`, follow the same signature-based rules as byte regions.

## UTF-8 text and owned strings

`std.text.validate` creates a borrowed `Text` view from bytes with a typed validation
error. `std.text.copy` and `std.text.c_string` explicitly use caller-supplied allocator
storage for `OwnedString` and zero-terminated `CString` owners. Owners require
explicit release, and borrowed views keep their storage alive. Validation and
allocation failures remain active with runtime checks off.

See [text operations and lifetime contracts](text.md) and the runnable
[`examples/text.zeo`](../examples/text.zeo) example.

## Future self-hosting

Zeo is intended eventually to compile a compiler written in Zeo. The Rust
implementation remains the bootstrap and reference while the required language
and host-library facilities mature. Self-hosting remains deferred until those
prerequisites and bootstrap verification are ready.

The proposed source-bootstrap route uses a **generated C bootstrap snapshot**:
a versioned C representation of the Zeo-written compiler, including required
headers, runtime/support sources, and build metadata. A release archive would
include this snapshot alongside the corresponding Zeo sources. A supported
C toolchain could build the snapshot into a seed Zeo compiler, which then
rebuilds the compiler from Zeo source. The C backend supplies this route
without requiring a separately maintained handwritten implementation in C.

During migration, the Rust implementation supplies the first working compiler
and an independent behavioral reference. Before retiring it, require shared
conformance tests and staged rebuild verification: the seed builds the compiler,
that compiler rebuilds itself, and the rebuilt stages produce matching generated
C artifacts under fixed inputs. Native binary reproducibility needs additional
control over the C compiler and linker. Bootstrap archives must record source
revision, generator provenance, hashes, and the complete required build inputs.
This is a planned direction; no self-hosted compiler or C snapshot exists yet.

