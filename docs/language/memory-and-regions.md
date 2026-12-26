# Memory, Byte Buffers, and Typed Regions

This guide covers explicit byte allocators (`FixedAllocator` and hosted heap
allocation), typed `VectorStorage<T>` containers, scoped byte arenas, and typed
resource region handles in Zeo. See the [Language Tour](../guides/language-tour.md) for
ownership, move semantics, and lifetime contracts.

## Explicit byte buffers

`std.mem.fixed(&mut bytes)` creates a `FixedAllocator` retaining
the exclusive borrow of a `[u8; N]` array. This first allocator supports one
outstanding allocation; release permits another allocation from its capacity.

```zeo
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
element type from the annotation. The [Vec example](../../examples/vec_storage.zeo)
keeps its growth policy in Zeo. `VectorStorage<T>` slots accept plain values and resource owners without borrowed fields or
pending Results. `std.storage.push` transfers `T` into the next slot and returns it in `Result.Err` when full. `std.storage.pop` returns an `Option<T>`, and `std.storage.get`/`get_mut` lend a checked reference whose fields, indices, and methods auto-dereference directly (for example `std.storage.get(&values, i).field`, `std.storage.get_mut(&mut values, i).field = value`, and `std.storage.get(&values, i).method()`). For element types without owned resources or pending `Result`s, `std.storage.clear(&mut values)` clears all occupied slots and resets the length to `0`. A heap store can grow with `std.storage.grow`; a fixed store reports `AllocError.OutOfMemory` when its capacity is exceeded. `std.storage.end` consumes an empty store and frees heap slots. Stored values must be cleared, popped, or released explicitly before `std.storage.end`. A Zeo library can set its own growth policy around these operations.

`std.mem.size_of(Type)` and `std.mem.align_of(Type)` return the C `sizeof` and `_Alignof` layout metrics of a concrete, qualified, specialized, or generic `T` value type as `usize` without requiring `unsafe`.

`std.mem.slice(&buffer)` produces a shared `Slice`; `std.mem.slice_mut(&mut buffer)`
produces an exclusive, non-copy `SliceMut`. Index with `usize`; `std.mem.len(slice)`
returns `usize`. Bounds checks follow `--runtime-checks`. An unchecked out-of-range
access violates the programmer's preconditions. A slice keeps its buffer live,
and a buffer keeps its allocator live even after its last ordinary read.
Valid `Slice<T>`, `SliceMut<T>`, and `Text` values have non-null,
element-aligned data pointers, including when their length is zero. Bare
`Slice` and `SliceMut` are shorthand for `Slice<u8>` and `SliceMut<u8>`. Empty
views allow zero-element reads or writes at their raw pointers.

An exclusive slice can be passed to helpers through sequential `&mut SliceMut<T>`
reborrows (or `std.mem.slice_as_mut(&mut slice)` /
`std.mem.slice_as_const(&slice)`), including from a `const` slice binding.
Arrays can be viewed directly as slices via `std.mem.slice_from_array(&array)`
and `std.mem.slice_mut_from_array(&mut array)`, and `std.mem.split_at` /
`std.mem.split_at_mut` split a slice at an element index into `(left, right)`
disjoint halves that can be mutated or borrowed simultaneously. Both
`split_at`, `split_at_mut`, `subslice`, and `subslice_mut` enforce bounds in
every build profile. `std.mem.copy` and `std.mem.fill` operate on typed slices
for plain copyable elements, while `ascii_prefix_len`, `find_byte`,
`find_any_byte*`, `index_of`, `cmp`, and `slices_equal` operate on byte slices.
The checker rejects overlapping mutable reborrows and mutation through a shared
`&SliceMut<T>`. Helpers can express these relationships as `Buffer<'a>` and
`Slice<'a, T>`:

```zeo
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

Current limits: initialized bindings for memory capabilities and no raw `&T`/`&mut T` fields inside aggregates. `Allocator`, `Buffer`, `UninitBuffer`, `Arena`, and `Region` remain byte-oriented; `Slice<T>`, `SliceMut<T>`, `slice_from_array`, and `slice_mut_from_array` support any typed element value. Local `var` rebinding of `Slice<T>`, `SliceMut<T>`, and `Text` views is supported, and `Option`, `struct`, `enum`, and tuples can store `Slice<T>`, `SliceMut<T>`, and `Text` values. Compound memory types at function boundaries use one common lifetime. Buffers contain
allocator/data pointers and a length; slices
contain a data pointer and length, without per-allocation headers. On MSVC the
allocation helper remains out of line to avoid an observed MSVC 19.44 `/O2`
miscompilation covered by the runtime-input tests. Other compilers may inline it.

## Borrow leases

Use `intrinsic.mem.lease(&owner)` or `intrinsic.mem.lease_mut(&mut owner)`
to store a checked borrow in an aggregate, such as a wrapper for a foreign
handle. `Lease<'a>` is shared and copyable. `LeaseMut<'a>` is exclusive and
moves by value. Both are non-owning and contain no usable pointer or data.
The normal borrow rules keep the owner live and prevent conflicting access
while a lease is live. A foreign wrapper must still enforce the foreign API's
retention and aliasing contract.

`unsafe intrinsic.mem.slice_from_raw(lease, data, len)` constructs a
read-only `Slice<'a, T>` (`Slice<'a>` when `data` is `RawPointer`, or
`Slice<'a, T>` when `data` is `RawPtr<T>`) whose lifetime comes from the shared
`Lease<'a>`. Similarly, `unsafe intrinsic.mem.slice_mut_from_raw(lease_mut,
data, len)` constructs an exclusive `SliceMut<'a, T>` tied to a `LeaseMut<'a>`.
`unsafe intrinsic.mem.borrow_slice_raw(data, len)` and
`unsafe intrinsic.mem.borrow_slice_raw_mut(data, len)` construct frame-pinned
`Slice<T>` and `SliceMut<T>` views for synchronous foreign buffers without an
owner lease; they cannot be returned or stored into a caller-supplied lifetime
parameter.

For all four raw slice constructors, the caller must ensure that `data`
addresses `len` valid elements (initialized for reads, writable and
non-aliasing for `SliceMut<T>`) for the entire borrow and that foreign code
respects the shared or exclusive contract. A zero length produces a non-null,
element-aligned empty slice even when `data` is null. With runtime checks
enabled, a positive length with a null pointer, unaligned address, element
count exceeding the target's signed offset space (`PTRDIFF_MAX / sizeof(T)`),
or address-space wraparound traps at construction.

For typed `RawPtr<T>` values, four checked-reference promotion operations keep
borrow checking active on the resulting references:

- `unsafe intrinsic.mem.ref_from_raw(lease, pointer)` returns `&'a T` tied to a
  shared `Lease<'a>`, and `unsafe intrinsic.mem.mut_from_raw(lease_mut, pointer)`
  returns `&'a mut T` tied to an exclusive `LeaseMut<'a>`. Both preserve
  conservative opaque owner origin tracking so projecting fields from the
  returned reference still prevents aliasing the leased owner.
- `unsafe intrinsic.mem.borrow_raw(pointer)` and
  `unsafe intrinsic.mem.borrow_raw_mut(pointer)` return `&T` and `&mut T`
  pinned to the current function frame (for example at an `export C fn` boundary
  where the foreign caller guarantees pointee validity and non-aliasing for the
  duration of the call). Frame-pinned references can be passed down to checked
  helpers and reborrowed, but cannot be returned or stored into a caller-supplied
  lifetime parameter.

All four reference promotions require the pointee storage to remain live,
initialized, and free of conflicting aliases for the borrow's lifetime; with
runtime checks enabled, null or misaligned pointers trap at promotion.

## Scoped byte arenas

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

## Resources in typed regions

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
const file = File { id: 42 };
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
[`examples/region_owners.zeo`](../../examples/region_owners.zeo).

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

## Searching and filling byte slices

The following operations are available in `core.mem` and `std.mem` on native
and freestanding targets. They use borrowed storage and allocate no memory.

| Operation | Result |
| --- | --- |
| `find_byte(slice, byte)` | First matching byte offset as `Option<usize>` |
| `find_any_byte2(slice, a, b)`, `find_any_byte3(slice, a, b, c)`, `find_any_byte4(slice, a, b, c, d)` | First offset matching any supplied byte |
| `index_of(slice, needle)` | First matching subslice, or `None`. An empty needle returns `Some(0)` |
| `cmp(left, right)` | Unsigned lexicographic comparison yielding `-1`, `0`, or `1` as `i32` |
| `fill(destination, byte)` | Writes the byte throughout a `SliceMut` |
| `ascii_prefix_len(slice)` | Number of consecutive bytes below 128 at the start |

Long substring searches use the Two-Way algorithm with linear worst-case
time and constant auxiliary space. All offsets count bytes from the beginning
of the supplied slice.
