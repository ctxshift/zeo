# Borrowed runtime interfaces

Static interface calls remain statically selected and allocated in ordinary value
storage. Runtime dispatch requires an explicit view:

```zeo
interface Read {
    type Output;
    const BIAS: i32 = 1;
    fn read(value: &Self) -> Self.Output;
    fn bias(value: &Self) -> i32 { return Self.BIAS; }
}
struct Number { value: i32 }
impl Read for Number {
    type Output = i32;
    fn read(value: &Self) -> i32 { return (*value).value; }
}

fn view<'a>(number: &'a Number) -> View<'a, Read, i32> {
    return dyn Read(number);
}
fn use_view(value: View<Read, i32>) -> i32 {
    return value.read() + value.bias();
}
fn main() -> i32 {
    const number = new Number { value: 41 };
    return use_view(view(&number));
}
```

`dyn Interface(reference)` binds the concrete implementation and returns a
non-owning view. Associated types are inferred at construction and form part of
its checked type. In an explicit `View<'a, Interface, Types...>` annotation, the
associated types follow their interface declaration order and must all be
specified. A lifetime can be elided under the ordinary signature rules.
Two implementations with the same interface and bound associated types can
produce the same view type, allowing runtime selection through ordinary control
flow. Mismatched associated types are rejected.

## Borrowing and methods

A shared reference produces `View`, a copyable shared borrow. An exclusive
reference produces `ViewMut`, which requires explicit moves when transferred.
Both retain their source lifetime; neither keeps data alive independently.
Returning a view of a local value, conflicting mutation/release while the view
is live, and copying an exclusive view are rejected. The receiver and its data
remain borrowed while method arguments are evaluated.

The current dynamic subset includes fixed-signature methods whose first
parameter is `&Self` or `&mut Self`. Shared views expose shared methods;
exclusive views also expose exclusive methods. Remaining parameters/results
must be ordinary non-borrowing values without cleanup obligations or pending
`Result` values. `void` results are supported. Methods requiring concrete `Self`
outside the receiver remain static-only, and do not prevent forming a view.

Associated constants remain static values. Access them at runtime through an
explicit method such as `bias` above; direct access through a view is rejected.
Generic/comptime interface methods are still unsupported by the bootstrap's
interface checker and cannot become dynamic slots. Dynamic async, borrowed
method results, captured callback environments, and storing views inside
aggregates are not implemented in this slice. Construction currently requires
a concrete implementation; erasing an opaque generic parameter remains future
work. Views can cross module boundaries using visible public interfaces.

## Representation and evidence

Each view contains a borrowed data pointer and a pointer to an immutable table.
The table has one function pointer per eligible method. Compiler-generated
adapters recover the concrete receiver type and call the checked implementation.
A dynamic call loads the method pointer and calls through it; it does not
allocate or release storage. Optimizers may inline adapters or eliminate
indirect calls, but this is not guaranteed.

`tests/interfaces.rs` compares a generated view with an equivalent manual C
data/table view using a C size assertion, and executes both to the same result.
It inspects emitted C for the table call and absence of allocation calls. This
is structural and executable evidence, not a throughput benchmark or a promise
of identical machine code. Native view/table layouts are compiler-controlled
and cannot cross the explicit C ABI boundary.

Borrowing an existing value does not create an owner. Owned erased storage and
its allocator/release contract are a separate operation.
