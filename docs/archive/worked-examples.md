# Worked contracts and checking examples

## Reading these examples

These are proposed 0.1 examples under Q78, not compiler-tested programs. Each section is independent and declares the API assumptions it needs. Names such as `Buffer`, `Region`, `Task`, and `Permit` describe library contracts, not hidden runtime services. [Accepted policies](language-spec-draft.md) control behavior; [the grammar](source-grammar-v0.1-draft.md) proposes spellings. Foreign/trusted primitive implementations are intentionally not fabricated.

## 1. Explicit allocation and error-only cleanup

Assume `Buffer<'a>` is a non-copy resource owner holding its allocator capability. `allocate` borrows that capability for `'a`; `release` consumes the buffer and cannot fail. `populate` can return a non-owning `LoadError`.

```text
fn make_buffer<'a>(allocator: &'a dyn Allocator)
    -> Result<Buffer<'a>, LoadError> {
    var buffer = try allocate(allocator, 1024);
    errdefer release(move buffer);
    try populate(&mut buffer);
    return Result.Ok(move buffer);
}
```

On allocation failure no buffer exists. On population failure the registered errdefer releases it. On success the return transfers it and errdefer does not run. No destructor is inserted. The allocator capability must outlive the returned buffer; its storage cannot be stack-local to this function.

```text
fn invalid_transfer<'a>(allocator: &'a dyn Allocator)
    -> Result<Buffer<'a>, LoadError> {
    var buffer = try allocate(allocator, 1024);
    defer release(move buffer);
    return Result.Ok(move buffer); // reject: unconditional cleanup still needs buffer
}
```

An interior move followed by a fallible operation is also rejected if an active errdefer would read the moved place. Passing ownership into an operation that may fail requires either a consuming-on-failure contract or an error that returns ownership; a signature must make the distinction visible.

## 2. Partial construction and fallible cleanup

Assume an aggregate contains two buffers. Construct the first, register its errdefer, construct the second, register its errdefer, then move both into a fresh returned aggregate. A failure before the second exists releases only the first. On success both errdefers are skipped. An unconditional defer would prevent those successful transfers.

An external close operation is different from memory release:

```text
fn close(file: File) -> Result<void, CloseError>;
fn try_close(file: File) -> Result<void, RetryCloseError<File>>;
```

`close` consumes the file even if closing reports failure. `try_close` returns the file in its failure payload. These contracts do not promise that an OS or remote service can always complete cleanup.

For consuming close, normal control flow can preserve both operation and cleanup failures without `try` accidentally bypassing close:

```text
fn work_then_close(file: File) -> WorkAndClose {
    const work_result = perform_work(&file);
    const close_result = close(move file);
    return new WorkAndClose { work: move work_result, close: move close_result };
}
```

Here `WorkAndClose` stores both typed results. If either payload owns resources, the aggregate inherits those obligations. A deferred close instead needs an explicit local policy, such as `close_or_panic(move file)`; that wrapper is an application choice, not the default handling of close failure.

## 3. Returned borrows and mutation

```text
fn first<'a, T>(items: &'a [T]) -> Option<&'a T> {
    if items.len == 0 {
        return Option.None;
    }
    return Option.Some(&items[0]);
}

fn choose<'a, T>(left: &'a T, right: &'a T, take_left: bool) -> &'a T {
    if take_left { return left; }
    return right;
}
```

The caller can shorten both input borrows to a common usable lifetime. No new machine code is required for different lifetime arguments. Returning a reference to a local variable is rejected. While a returned borrow will still be used, freeing its allocation or obtaining conflicting mutable access is rejected. A borrow can end at its last use inside a function; checking does not inspect other function bodies to discover a longer promise than their signatures provide.

## 4. Arena bytes and resource owners

Proposed API: `arena.begin(&mut arena)` creates an explicit region session; `region.end(move region)` consumes the session. Allocation uses the session's internal allocator state to return disjoint storage. The trusted implementation justifies disjointness; a shared session reference must not permit overlapping mutable allocations. Ending the session requires all live borrows and region-owner handles to be resolved.

Reserve storage before acquiring a fallible external resource:

```text
fn use_region(arena: &mut Arena) -> Result<void, RegionError> {
    var session = region.begin(arena);
    defer region.end(move session);
    const slot = try region.reserve_owner::<File>(&session);
    var file = try open_file();
    var stored = region.place(move slot, move file);
    defer close_or_panic(region.take(move stored));
    try use_file(region.borrow(&stored));
    return Result.Ok(());
}
```

`slot` is a consumed vacant-storage capability, not an initialized `File` reference. `place` cannot fail after reservation and returns `RegionOwner<'r, File>`. `take` transfers the file back out, discharging the handle's ownership obligation. Cleanup runs in reverse order: close file, then end session. The surrounding arena can reset only after the session ends. A simple borrowed `File` view could not replace the owning handle. The example's allocation/open/use operations all return the declared non-owning `RegionError`, so its `try` sites need no implicit error conversion.

For many resources, an explicit owning collection stores the handles and provides a caller-invoked drain/close operation. Its own storage uses a supplied allocator or fixed capacity. Fallible insertion returns the uninserted owner. A collection cannot rely on arena reset to drain itself. Unrestricted relationships between independently resettable regions remain outside the initial design.

### Executable bootstrap slice

[`examples/region_owners.zeo`](../../examples/region_owners.zeo) implements these
transfers with typed caller-owned storage. Create an array with
`[std.region.storage(File); N]`, borrow it with `std.arena.owners(&mut backing)`, and
start its session with `std.arena.begin(&mut arena)`. The slot type determines the
resource type, so `std.region.reserve_owner(&session)` needs no explicit type
argument. This narrow typed-arena API keeps C alignment and active object types
well-defined; the separate byte-arena API does not cast byte storage to arbitrary
resource objects. Neither API uses a hidden heap.

The example cancels a vacant reservation if acquisition fails, closes an earlier
owner if partial construction fails, and returns the uninserted owner when its
two-entry owning collection is full. Its resource token models an external
release; real resource types must perform their actual release before asserting
that the obligation is discharged. General generic containers and resource
types carrying borrowed dependencies are outside this bootstrap slice.

## 5. Ordinary generics and dynamic views

```text
interface Reader {
    type Error;
    const PREFERRED_CHUNK: usize;
    fn read(self: &mut Self, out: &mut [u8]) -> Result<usize, Self.Error>;
    fn preferred_chunk(self: &Self) -> usize {
        return Self.PREFERRED_CHUNK;
    }
    static fn read_value<T: Decode>(self: &mut Self) -> Result<T, Self.Error>;
}

fn read_header<R: Reader>(reader: &mut R, header: &mut [u8])
    -> Result<usize, R.Error> {
    return reader.read(header);
}

fn read_header_dynamic(reader: &mut dyn Reader<Error = IoError>, header: &mut [u8])
    -> Result<usize, IoError> {
    return reader.read(header);
}
```

The generic body checks using only `Reader`'s contract. Its concrete specialization uses static dispatch. The dynamic call uses an explicit borrowed data/table view, with no required heap allocation. Calling `read_value` through that view is rejected. Accessing `PREFERRED_CHUNK` through the view is rejected; calling `preferred_chunk` is valid and reaches a concrete method using its associated constant.

A proposed explicit `interfaces.borrow::<Reader<Error = IoError>>(&mut concrete)` adapter creates the view and preserves its borrow lifetime. An owned erased wrapper is a different API that takes explicit storage/allocator capabilities and carries a release obligation. Runtime downcasting/type discovery is not implied.

## 6. Concrete comptime generation

Proposed typed reflection API:

```text
comptime fn pair_type<A, B>() -> type {
    return meta.record([
        meta.field("first", A),
        meta.field("second", B),
    ]);
}

const Pair = pair_type::<u32, u64>();
```

This returns a type; it neither emits source text nor performs runtime reflection. The constructor and resulting fields must be checked. A serializer generator may similarly inspect visible fields and construct typed function operations; it cannot discover private fields across a visibility boundary unless the defining module exposes a suitable schema or generator.

Tracked inputs include the generator, concrete types/values, observed fields/layouts, target properties, and declared external data. Ordinary generic code that tries to read an undeclared field from an unknown `T` is rejected. Generators are explicitly checked for each relevant concrete instantiation rather than pretending those operations were proved abstractly.

## 7. A scoped child and an early body error

The following proposed API is an explicit awaited standard-library helper, implemented with ordinary ownership/async facilities plus the executor's trusted primitives. It is not a new implicit scope-exit action.

1. Reserve executor capacity before creating owner-capturing tasks. A fallible reservation returns a typed error and creates no child.
2. A reservation produces an owned `Permit`. A valid permit guarantees that the corresponding start operation cannot later fail for lack of capacity.
3. `tasks.with_child` consumes the permit, an unstarted child, and an explicit body closure. It borrows a cancellation source dedicated to that child and the parent's cancellation token. Its own caller-provided async frame stores these values; it needs no hidden heap.
4. The helper starts the child only after its storage is stable. It runs the body, requests cancellation through the child's supplied source if the body fails or parent cancellation is acknowledged, and waits for completion under an explicit shutdown shield.
5. It returns both typed results. It releases its frame/executor resources through explicit library code. It never discards a child's owning success merely because cancellation was requested.

```text
type BodyChildOutcomes = tasks.ChildOutcomes<void, SetupError, Packet, ReceiveError>;

async fn receive_with_setup(executor: &mut LocalExecutor,
                           buffer: &mut [u8], cancel: &CancelToken,
                           config: &Config) -> Result<BodyChildOutcomes, ReserveError> {
    var permit = try executor.reserve();
    var child_cancel = CancelSource.init();
    var child = receive(buffer, child_cancel.token());
    var outcomes = await tasks.with_child(
        move permit,
        &child_cancel,
        cancel,
        move child,
        async [&config] |control| {
            try await configure(config, control.cancel_token());
            return Result.Ok(());
        }
    );
    return Result.Ok(move outcomes);
}
```

The outer error is reservation failure; after starting, the returned aggregate preserves a `Result<void, SetupError>` body outcome and a `Result<Packet, ReceiveError>` child outcome. The alias names that concrete specialization of the helper's result pair. If `Packet` is an owner, the aggregate and outer result inherit that obligation. `control` does not expose the child's borrowed buffer. The closure's explicit shared capture keeps its reference environment alive for the helper call.

The source/token split is explicit: the helper can request cancellation of this child, while `receive` observes only its token. No automatic relationship between unrelated tokens is assumed. This proposed `CancelSource` is caller-stored; active waiter registrations live in task/operation storage and must be removed before completion. Its implementation must support notification without hidden allocation. The source outlives both the child and the helper's registration. Parent cancellation is forwarded by the helper rather than mutating a parent or sibling source.

An early error from `configure` returns into the helper, not past child completion. If `receive` succeeds with an owned packet during cancellation, the returned outcomes still contain that packet. The helper cannot manufacture an early successful join if foreign I/O remains active. Noncooperation may delay the entire call indefinitely.

The helper frame embeds the concrete child/body frames. Changes in those frame requirements may invalidate its allocating caller. An explicit allocated/opaque task API offers a different storage boundary. Moving the active frame, or using `buffer` concurrently while the child holds its exclusive borrow, is rejected.

An unstarted task with owning captures cannot simply be thrown away. It needs a typed recovery/cleanup operation or must execute to completion with cancellation requested; synchronous cleanup still follows the written body. If a lower-level fallible spawn API accepts a task, failure must return the task/owners or explicitly consume them through a documented cleanup contract. The permit-based helper avoids that failure after transfer.

## 8. C boundary with a checked borrowed view

Assume a small C wrapper with this reviewed contract: for `len > 0`, `data` is non-null and readable for `len` bytes; it does not write, retain the pointer, call back, throw, or longjmp; it returns a checksum. `size_t` and fixed-width integer mappings are validated for the selected ABI.

```c
#include <stddef.h>
#include <stdint.h>
uint32_t checksum_bytes(const uint8_t *data, size_t len);
```

```text
extern "C" {
    unsafe fn checksum_bytes(data: *const u8, len: usize) -> u32;
}

pub fn checksum(data: &[u8]) -> u32 {
    if data.len == 0 { return 0; }
    return unsafe {
        yield checksum_bytes(memory.raw_data(data), data.len);
    };
}
```

The wrapper handles the empty case before pointer extraction and calls only while the shared borrow remains live. The raw conversion does not transfer ownership. The fixed empty-checksum rule is part of this example API, not a general foreign convention.

C++ implementations expose the same C wrapper and translate exceptions inside it. A throwing operation needs an explicit C status/output interface that the safe wrapper maps to `Result`. Foreign callback APIs also need contracts for lifetime, reentrancy, thread use, and completion. Async foreign I/O cannot retain a temporary pointer past the protected operation's completion.

## 9. Static data and explicit application lifetime

Q79 allows comptime-initialized static storage. The `static` spelling and the atomic API below are proposed; the safety and initialization policies are accepted. Assume `Atomic<u32>` supports checked shared access, has a comptime initializer, and needs no release operation on this target.

```text
static LOOKUP: [u16; 4] = [3, 5, 8, 13];
static REQUESTS: Atomic<u32> = Atomic.init(0);

fn request_count() -> u32 {
    return REQUESTS.load(MemoryOrder.Relaxed);
}
```

The static atomic does not introduce an allocation or constructor at program startup. A target lacking the required atomic operation must report that capability rather than silently substituting a global lock. Ordinary data initialization may still require the platform's normal startup copying of data sections into RAM; Q79 excludes runtime language constructors, not the physical initialization of static bytes.

An initializer that reads a file or opens a socket is rejected. Raw `static mut` reads/writes require unsafe access and justified aliasing/concurrency behavior; `unsafe` does not permit a data race. A static owner with an outstanding release obligation cannot be substituted for explicit application lifetime management.

```text
fn run(allocator: &dyn Allocator) -> Result<void, AppError> {
    var app = try App.init(allocator);
    defer App.release(move app);
    try app.serve();
    return Result.Ok(());
}
```

Assume this synchronous application's initialization and service operations return `AppError`, and its release operation consumes its owner without failing. The entry point calls `run`; its allocator capability remains live throughout. An application that needs fallible or asynchronous shutdown writes that shutdown in ordinary control flow, preserving both service and shutdown outcomes as in the earlier examples. It cannot hide a suspending shutdown inside `defer`.

## 10. Floating literals versus conversions

```text
const ratio: f32 = 0.1; // accepted: construct the nearest/ties-even f32 value
const precise: f64 = 0.1;
const invalid: f32 = precise; // reject: implicit conversion of an already-typed value
const too_large: f32 = 1e100; // reject: finite literal outside f32's finite range
```

These are independent positive and negative cases, not one valid compilation unit. A named rounded conversion of `precise` is permitted when explicitly requested. A named exact conversion of the original untyped literal `0.1` fails because its exact decimal value is not representable in f32; it must not first round the literal and then report a misleading exact-conversion success. Conversely, widening the already-rounded `ratio` exactly to f64 preserves that existing f32 value rather than reconstructing the original decimal spelling.

## 11. Review boundaries

The examples make these policies concrete without claiming a finished standard library. Intrinsic allocator interfaces, exact task-result aggregate types, complete typed function-builder APIs, and platform interrupt/assembly bindings remain reviewable library details. Global-storage and floating-literal policies are accepted through Q79/Q80. Any API implementation must obey the accepted no-hidden-allocation and no-implicit-destruction rules. [Conformance cases](conformance-cases.md) state the required accept/reject and runtime outcomes. The package awaits shared-understanding confirmation, not another implicit implementation step.
