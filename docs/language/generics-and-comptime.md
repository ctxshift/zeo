# Generics, Interfaces, and Compile-Time Execution

This guide covers bounded compile-time evaluation, compile-time reflection and
code generation, constrained generics, methods, operators, and associated items
in Zeo. See the [Language Tour](../guides/language-tour.md) for core types, ownership,
and error handling, and the [Source Grammar](../reference/source-grammar.md) for syntax
details.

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

Compile-time target and mode queries are also exposed as zero-argument
`std.comptime.*()` calls returning `bool`:

- `std.comptime.is_host()`, `std.comptime.is_wasm()`, `std.comptime.is_wasi()`, `std.comptime.is_freestanding()`
- `std.comptime.is_windows()`, `std.comptime.is_unix()`, `std.comptime.is_linux()`, `std.comptime.is_macos()`
- `std.comptime.is_x86_64()`, `std.comptime.is_aarch64()`
- `std.comptime.single_threaded()`, `std.comptime.has_atomics()`

The OS and architecture queries use the same compilation target. Native
compilation defaults to the OS and architecture Zeo was built for. WebAssembly
targets and architectures other than x86-64 or AArch64 return `false` from both
architecture predicates. `is_host()` identifies the native backend, including
when checking or emitting C for another native target. See the
[native target options](../guides/cli-and-packages.md#native-targets) for cross-target
checking and emission.

### Conditional compilation (`comptime if`)

`comptime if <condition> { ... }` (with optional `else`, `else if`, or `else comptime if`,
in both statement and expression positions) evaluates its condition at compile time
using top-level `const` bindings, local `const` scalar constants, generic `comptime`
value parameters, or `std.comptime.*()` queries. Only the taken branch is specialized,
typechecked, target-checked, borrow-checked, and lowered to C; untaken branches can
safely reference target-specific APIs (such as `std.fs` or `std.net` guarded by
`std.comptime.is_host()`) without failing compilation on WASM or other targets. Top-level
`const` declarations also accept `comptime if` expressions and `std.comptime.*()` queries.

In a package that declares `std`, select a Linux x86-64 emitter and fall back to
the interpreter on other targets. The compiler resolves both predicates from
the target without a comptime input file.

```zeo
use std;

fn execute(input: i32) -> i32 {
    comptime if std.comptime.is_linux() && std.comptime.is_x86_64() {
        return execute_with_x86_64_emitter(input);
    } else {
        return interpret(input);
    }
}
```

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

```zeo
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

```zeo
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

```zeo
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
operations are unavailable without an interface operation. The built-in `Copy`
bound (`fn push_copy<T: Copy>(value: T)`, `struct Box<T: Copy>`) constrains `T` to
copyable value types without owned resources, borrowed fields/references, or
pending `Result`s, allowing by-value copies and `std.storage.clear` inside
generic code. Concrete type
arguments can be scalars, aggregates, or borrow-bearing `Slice`, `SliceMut`, and `Text` values, but cannot currently contain raw `&T`/`&mut T` fields or pending Results. Lifetime parameters on types, implementations, and functions are supported and inferred at calls.

The subset supports function templates, generic `struct` and `enum` types, and generic `impl` blocks. Interface bounds (`T: Measure`), `comptime` value parameters (`comptime N: usize`), and lifetime parameters (`'a`) are supported symmetrically on `fn`, `struct`, `enum`, and `impl` declarations. Generic interface methods, arbitrary comptime expressions, and value-dependent types remain outside this subset. Comptime parameters keep their declared types inside specialized bodies. Generic-parameter shadowing is rejected.

The self-hosted checker allows 4,096 distinct function instances in its
equality-driven specialization pass. The checkout Rust reference allows
4,096 concrete function specializations per compilation and limits a single
chain of nested expansions to 256. Reusing an existing specialization
does not consume another slot. The frozen Rust seed retains its original
limit of 256 specializations per compilation.

Value declarations accept type, bound, comptime, and lifetime parameters: `struct Pair<T, U> { first: T, second: U }`, `struct Fixed<T, comptime N: usize>`, `struct RefBox<'a, T: Measure>`, and `enum Maybe<T> { None, Some(T) }`. Instantiate a record with `Pair::<i32, bool> { first: 42, second: true }` (or `TuplePair::<i32, bool>(42, true)` for a tuple struct). Enum variants use the expected instantiated type, for example `const value: Maybe<i32> = Maybe.Some(42);`. Every specialization has its own layout, and a generic type without its arguments is an error.

### Methods and operators

A method whose first parameter is `Self`, `&Self`, or `&mut Self` also supports
receiver syntax: `value.method(arguments)`. The receiver adapts checked
references (`&T`, `&mut T`) and local places via automatic dereferencing,
shared reborrowing (`&*receiver`), or place borrowing to match the declared
`Self` parameter while keeping ordinary move, mutability, borrow, lifetime, and
argument evaluation rules; non-place temporaries cannot be auto-borrowed.

Types owned by the current package also support inherent `impl Type { ... }`
and generic `impl<...> Type<...> { ... }` blocks for receiver methods and
associated functions (`Type.new(...)`, `Type::<T>.new(...)`, or
`Self.new(...)` inside `impl`):

```zeo
struct Counter { count: i32 }
impl Counter {
    pub fn new(initial: i32) -> Self { return Counter { count: initial }; }
    pub fn value(self: &Self) -> i32 { return self.count; }
}
```

Inherent methods support per-method `pub`, module-default, and `private`
visibility, and take precedence over interface methods with the same name when
called via receiver syntax (`value.method()`).

Different types can provide interface methods with the same name. If a type implements
multiple visible interfaces with that name (or an inherent method shadows an
interface method), qualify the call as
`Interface.method::<Type>(receiver, arguments)`. Inside a constrained generic
function, `T.Interface.method(receiver, arguments)` selects a declared bound.
Free functions allow only one signature per name in each scope.

Operators include `+` (`interface Add { fn add(left: Self, right: Self) -> Self; }`),
`==`/`!=` (`Eq`), and `<`/`<=`/`>`/`>=` (`Ord`). Built-in comparison interfaces are
always in scope when not shadowed by a user interface of the same name:

```zeo
// Built-in compiler contracts:
// enum Order { Less, Equal, Greater }
// interface Eq { fn eq(left: &Self, right: &Self) -> bool; }
// interface Ord { fn cmp(left: &Self, right: &Self) -> Order; }
```

Comparisons use explicit opt-in: structs and enums only support `==`/`!=` or
`<`/`<=`/`>`/`>=` when decorated with `derive(Eq)`, `derive(Ord)` (or
`derive(Eq, Ord)`), or when given a manual `impl Eq for Type` / `impl Ord for Type`
(which borrows operands via `&Self` without moving resources). `derive(Eq, Ord)`
is rejected on `resource struct` declarations and synthesizes generic bounds on
type parameters automatically. Built-in `Eq` covers `bool`, integers, floats, `Text`,
`OwnedString`, built-in unit enums (`Order`, `Ordering`, `AllocError`, `TextError`,
`Cancelled`, `IoError`, `NetError`), tuples, fixed arrays, and non-resource `Option<T>`.
Built-in `Ord` covers `bool`, integers, `Text`, `OwnedString`, `Order`, tuples, and
fixed arrays (floats intentionally do not implement `Ord`). Generic bodies with
`T: Add`, `T: Eq`, or `T: Ord` bind operators before specialization, while concrete
integers and floats keep direct primitive codegen. Conversions are never searched.

### Associated items and defaults

Interfaces can declare associated types, integer or boolean constants, and
default methods. Implementations supply required items and can override defaults:

```zeo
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

## Unsigned bit operations

Both `core.num` and `std.num` provide these operations for `u8`, `u16`,
`u32`, `u64`, and `usize`. They also work inside `std.comptime.eval`.
`leading_zeros(x)`, `trailing_zeros(x)`, and `count_ones(x)` return a `u32`.
For zero, both zero-count operations return the operand's width in bits.

`byte_swap(x)` reverses the bytes of the operand. `rotate_left(x, shift)`
and `rotate_right(x, shift)` take a `u32` shift modulo the operand's width.
All three return the operand's type. The width of `usize` follows the target.
