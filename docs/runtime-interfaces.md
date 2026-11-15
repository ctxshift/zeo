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

## Owned interfaces in caller storage

`dyn own Interface(move owner)` consumes a `RegionOwner<T>` and produces an
`OwnedView<Interface, AssociatedTypes...>`. Allocate a typed slot explicitly with
`std.region.reserve_owner` and initialize it with `std.region.place` first. Erasure itself
allocates nothing. The interface must declare `fn release(value: Self) -> void`;
its checked implementation must discharge the concrete resource obligations.

Use `std.view.borrow(&owner)` to create a shared `View`, then
`std.view.release(move owner)` to consume the owner, return its slot, and run that
concrete release implementation. The release operation is explicit: there is no
implicit destructor. `defer` and `errdefer` can schedule it, with ordinary scope
and ownership checks. A deferred release must not remain active across a later
error exit after the owner has already moved; scope it around the operation it
protects.

`OwnedView<'storage, Interface, AssociatedTypes...>` retains the storage lifetime
through moves and `Result` values. It cannot be copied, dropped unreleased, or
released while a borrowed view remains live. The region cannot be reset or ended
while its owners remain live. Returning an owner requires the same declared
input lifetime relationship as other owning region handles. Keep a shared region
capability when making several allocating calls; returned lifetimes conservatively
cover the inputs, without promising disjoint storage across arbitrary functions.

The current representation contains four pointers: data, concrete slot, immutable
method table, and release adapter. The adapter knows the concrete slot layout and
release implementation; the owner keeps the region storage alive. This is a native
compiler-controlled representation. Borrowing copies only the two-pointer view.
The initial API supports typed caller-supplied region storage and shared owner
borrows; general allocator-backed erasure and exclusive owner views are not yet
implemented.

[The owned-interface example](../examples/owned_interfaces.zeo) selects between
two concrete resources, passes owners through `Result`, recovers capacity after
failure, borrows both without allocation, and explicitly releases them. The native
fixture also rejects copies, missing cleanup, and releases/reset during live
borrows. No runtime throughput claim is made.
