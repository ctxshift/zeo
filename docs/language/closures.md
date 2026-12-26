# Explicit closures

A closure stores an explicit capture list as an ordinary value. The initial syntax
binds captures to the leading parameters of a named, concrete Zeo function.
This program exits with status 42.

```zeo run 42
use intrinsic;

fn add(base: &i32, delta: i32) -> i32 { return *base + delta; }
fn main() -> i32 {
    const base = 40;
    const plus = closure [&base] add;
    return intrinsic.closure.call(plus, 2);
}
```

Every capture says `&value`, `&mut value`, or `move value`. Parameter types in the
body establish capture types. There are no implicit captures. The named body is
checked as an ordinary function and cannot access its caller's locals. Inline
anonymous bodies and generic body specialization syntax are not implemented yet.

## Ownership and lifetimes

A closure is copyable exactly when its captures are copyable. Shared borrows and
ordinary values permit repeated copies/calls. Exclusive borrows and resource
owners require explicit movement. `intrinsic.closure.call(move action, arguments...)`
consumes those captures, so this initial interface is one-shot for exclusive or
owning captures. The body must release or return owning parameters under normal
resource rules. The compiler rejects unconsumed resource closures; explicit
`defer intrinsic.closure.call(move cleanup)` also works on normal and error exits.

A borrowed closure keeps each captured origin alive, rejects conflicting writes,
and cannot escape local storage. `Closure<'a, body, capture_count>` spells a
concrete borrowed type with one common lifetime. Omit the lifetime when inference
is unambiguous or no capture borrows. For example:

```zeo
fn make<'a>(base: &'a i32) -> Closure<'a, add, 1> {
    return closure [move base] add;
}
```

The body name and capture count are part of the concrete type. Construction requires a visible native concrete body function. A returned closure
can invoke a file-private body without exposing its name to the caller. Captures cannot contain pending
`Result` obligations, and returning borrowed values from the body is not yet
supported. Borrowed closure return values themselves are supported with the
signature relationships above. Recursive closure signatures are rejected.

## Storage and calls

The generated environment contains only capture fields (a one-byte marker for an
empty environment). The body is known statically, so invocation directly calls
that function after evaluating the closure and arguments once in source order.
Construction adds no allocator, dispatch table, or heap allocation. This is a
native layout without a stable external ABI.

[The executable example](../../examples/closures.zeo) demonstrates shared, exclusive,
plain moved, and owning captures. Its storage example explicitly reserves a region
slot and places a resource before capturing its owner. That separate region API
performs storage allocation; constructing or invoking the closure allocates no
additional storage. Invocation consumes the slot owner and releases its resource.
General heap-boxed closures and reusable mutable/owning invocation APIs are future
work. No throughput claim is made.
