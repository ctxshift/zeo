# Direct C++ imports

Zeo can import selected declarations from a C++ header without copying their
signatures into Zeo or writing a C wrapper. This host-only feature needs
libclang to read the header and a compatible C++ compiler to compile generated
adapters and package-owned C++ sources.
Zeo compiles generated adapters that share a header and compiler settings into
one object file.
Projects without header imports do not load libclang. Zeo generates C++
adapters only for `cpp import`.

## Install the host tools

On **Windows x64**, install [MSVC Build Tools with the Desktop development with
C++ workload](https://learn.microsoft.com/en-us/cpp/overview/acquire-msvc)
and [LLVM/Clang](https://llvm.org/). For example, PowerShell can install LLVM
with `winget install --id LLVM.LLVM -e`. Zeo locates the installed x64 MSVC
tools from an ordinary shell; a Developer Command Prompt is not required.
If libclang is not found, point to the installed DLL or its directory:

```powershell
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
Test-Path "$env:LIBCLANG_PATH\libclang.dll"
```

On **WSL Ubuntu x64**, install the native C++ compiler and libclang, then point
Zeo at the installed library if automatic discovery fails:

```bash
sudo apt update
sudo apt install g++ libclang-dev
find /usr/lib/llvm-*/lib -name 'libclang.so*' -print
export LIBCLANG_PATH=/usr/lib/llvm-14/lib  # use the directory found above
```

`LIBCLANG_PATH` accepts either the libclang file or its containing directory.
An inherited value from another tool can block discovery; an E0205 diagnostic
shows that value when it cannot be loaded. Unset it to retry discovery. Set
`CXX` only if the default host C++ compiler is unsuitable. `zeo check` uses
libclang to inspect imported headers. `zeo build` also invokes the host C++
compiler for generated adapters and any files listed in `[cpp].sources`.

For a small executable, create these files:

```text
package.toml
src/app/main.zeo
src/native/math.hpp
```

```toml
# package.toml
manifest-version = 1
[package]
name = "cpp-demo"
version = "0.1.0"
source-root = "src"
[cpp]
include-dirs = ["src/native"]
language-standard = "c++17"
# Optional: passed to header inspection and every package-owned C++ compilation.
# defines = { FEATURE_LEVEL = "2" }
[targets.app]
kind = "executable"
root-module = "app"
```

```cpp
// src/native/math.hpp
namespace demo { inline int answer() noexcept { return 42; } }
```

```zeo
// src/app/main.zeo
cpp import math from "math.hpp";
fn main() -> i32 {
    unsafe {
        if math.answer() != 42 { return 1; }
    }
    return 0;
}
```

The short form imports declarations used through `math` and selects a unique
C++ declaration with each referenced name. An unused declaration in the header
does not create a binding. Use an explicit selection block for ambiguous names,
concrete templates, or renamed declarations, for example
`cpp import math from "math.hpp" { demo::answer as answer; }`.

Run `zeo build` or `zeo run` from the package directory. If implementation
code is in a `.cpp`, `.cc`, or `.cxx` file, add it to `[cpp].sources` using a
path under `source-root`, for example `sources = ["src/native/math.cpp"]`.
`include-dirs` are ordered package-relative paths; a quoted header is searched
beside the Zeo file first. Add native libraries through the ordinary package
link settings when the implementation comes from an external library.

C++ imports are unsupported in WASI components. `zeo build --timings` shows
importer and C++ object reuse. Objects and validated imports live under
`.zeo-cache` beside the output. Enabling `cpp import` or `[cpp].sources`
preserves Zeo native C object caching (and validated linking when complete
linker closures are captured), keying `cpp_linker` only in the link recipe so C
compilation caches remain shared: a private Zeo edit recompiles only changed
Zeo units while reusing unchanged Zeo objects and foreign C++ artifacts, and a
C++ edit rebuilds the changed C++ unit while reusing unchanged Zeo objects.

## Import an external library

The [MIT-licensed SimpleKalmanFilter](https://github.com/denyssene/SimpleKalmanFilter)
at commit `fc29b517874b40f9bd8f802f3cb2579ccc651855` is a small example
with a real `.cpp`, a constructor, mutable methods, and an owned object. Copy
its `src/SimpleKalmanFilter.h`, `src/SimpleKalmanFilter.cpp`, and `LICENSE` into
`src/vendor/SimpleKalmanFilter/` in a new Zeo package. Record the upstream
commit and local changes beside the copied license. Its `.cpp` includes an
unused `Arduino.h`; remove that include for a native Windows/Linux build. No
C++ declaration or algorithm change is needed.

```toml
# package.toml (relevant sections)
manifest-version = 1
[package]
name = "cpp-kalman"
version = "0.1.0"
source-root = "src"
[cpp]
include-dirs = ["src/vendor/SimpleKalmanFilter"]
sources = ["src/vendor/SimpleKalmanFilter/SimpleKalmanFilter.cpp"]
language-standard = "c++17"
[targets.app]
kind = "executable"
root-module = "app"
```

```zeo
// src/app/main.zeo
cpp import kalman from "SimpleKalmanFilter.h";

fn main() -> i32 {
    unsafe {
        match kalman.SimpleKalmanFilter(2.0, 2.0, 0.01) {
            Result.Ok(owner) => {
                var filter = move owner;
                defer kalman.destroy(move filter);
                match kalman.updateEstimate(&mut filter, 10.0) {
                    Result.Ok(estimate) => {
                        if estimate < 4.9 { return 2; }
                        if estimate > 5.1 { return 3; }
                    }
                    Result.Err(_) => { return 4; }
                }
                match kalman.getKalmanGain(&mut filter) {
                    Result.Ok(gain) => {
                        if gain < 0.49 { return 5; }
                        if gain > 0.51 { return 6; }
                    }
                    Result.Err(_) => { return 7; }
                }
                return 0;
            }
            Result.Err(_) => { return 1; }
        }
    }
}
```

The class call constructs an owned C++ object. `destroy(move filter)` consumes
that owner and calls C++ `delete`, running its destructor and freeing its
allocation. It does not expose C++ `unique_ptr::release()` or `destroy_at()`.
The generated `_new` and `_release` names remain accepted for existing code.

From the package directory, run:

```sh
zeo check
zeo run
zeo build --timings
```

`zeo run` exits zero when the estimate is in range. To run a named test target
from this library, add it to the manifest and run
`zeo test package.toml --target NAME`.
This example was verified on Windows x64 and WSL Ubuntu x64 with the upstream
revision and single include patch above.

`[cpp].sources` compiles implementation files with the host C++ compiler. If
the implementation is supplied as a **prebuilt static** library instead, omit
`sources` and declare host-specific link inputs under the package source root:

```toml
[native-assets.windows-x64]
link-inputs = ["src/native/windows/vendor.lib"]
[native-assets.linux-x64]
link-inputs = ["src/native/linux/libvendor.a"]
[native-assets.linux-arm64]
link-inputs = ["src/native/linux-arm64/libvendor.a"]
[native-assets.macos-arm64]
link-inputs = ["src/native/macos-arm64/libvendor.a"]
```

These inputs must match the target host and C++ ABI. The manifest accepts
Windows x64 `.obj`/`.lib` and Linux x64, Linux arm64, or macOS arm64 `.o`/`.a`
inputs.
Distribute runtime libraries separately and keep the upstream license and
binary provenance with vendored assets.

Selected names are fully qualified, and a concrete template specialization
such as `demo::Box<int>` may be selected. A class template can mix type and
non-type arguments. For a header that declares `template<class T, int N, bool
Enabled> struct Buffer`, select `demo::Buffer<int, -4, true> as Buffer;` or use
the same specialization in a member block. Signed integer literals, booleans,
and qualified C++ constants such as `demo::Mode::Ready` use C++ spelling.
Clang checks argument kinds, conversions, and defaults and instantiates the
matching class. To use a more complex constant expression, define a C++ alias
for the specialization in the header and import that alias.

A class imported as `Box` exposes an
opaque owner `Box`, direct constructor/destructor/method calls (`Box(...)`, `destroy(move box)`, and `box.METHOD(...)`), as well as `Box_new`, `Box_release`, and `Box_METHOD`. Public scalar fields can be selected alongside the owner:
`cpp import native from "box.hpp" { demo::Box as Box; demo::Box::value; }`.
This exposes `Box_value(&owner)` and `Box_set_value(&mut owner, value)`;
`const` fields have only a getter. These raw operations require `unsafe` and
keep C++ layout behind the generated adapter. Private fields, bitfields,
arrays, references, and nontrivial objects are not imported.
The generated owner cannot be copied or transferred across threads. Its calls
require `unsafe`; a binding package can expose safe Zeo functions after
reviewing the foreign lifetime, mutation, failure, and thread contracts.
Imported signatures preserve usable parameter names from the header in hover
and completion; unnamed or invalid names receive unique `pN`-style fallbacks.

Use a member block to bind only the class API you need. This works with
concrete class templates and aliases to concrete classes.

```zeo
cpp import native from "counter.hpp" {
    demo::Counter as Counter {
        new;
        advance;
        operator() as next;
        value;
        KIND;
    }
}
```

Call the operator as `native.next(&mut counter)` or
`native.Counter_next(&mut counter)`. Operators require a Zeo alias. Supported
fields expose a getter and, if writable, a setter. Static `constexpr` scalars
appear as constants such as `native.Counter_KIND`.

A field whose type is a selected non-owning class exposes a getter that points
to the field inside the parent. Keep the parent alive and observe the field's
constness while using the handle. Select the field's class in the same import
block. Class handles have getters only. Private fields, bitfields, references,
and arrays are unsupported.

Including a `new` selection exposes an owned object and its release operation.
Omitting it produces a copyable handle with a public `raw: RawPointer` field.
Supply a pointer from the foreign API and keep the native object alive for every
handle call.
Public virtual methods use C++ dynamic dispatch, including pure virtual methods
on an abstract base. Select the base and its methods and obtain a base pointer
or reference from the C++ API. For example, if `demo::instance()` returns
`demo::Base&`, the following import makes `api.instance()` return a non-owning
`api.Base` handle and `api.read(&handle)` call the virtual method on that object.

```zeo
cpp import api from "polymorphic.hpp" {
    demo::instance;
    demo::Base { read; }
}
```

Abstract classes expose no constructors. C++ must perform any conversion to
the base pointer before passing it across the boundary.

Give overloaded selections a C++ parameter type list and distinct Zeo names.
`operator() as call;` selects by name, while `operator()() const as call_zero;`
selects the zero-parameter const overload. A lone `void` means zero parameters.
`operator[](../int) const as at;` selects a const indexing overload. Check bounds
according to the C++ API before calling the adapter. Nested classes and type
aliases can be selected through concrete types, including specializations such
as `Outer<int>::Inner`.

```zeo
cpp import native from "counter.hpp" {
    demo::parse(const char*) as parse_text;
    demo::parse(int) as parse_number;
    demo::Counter as Counter {
        new() as empty;
        new(int) as sized;
        at(int) as at_mut;
        at(int) const as at_const;
        operator()(int) const as call_at;
    }
}
```

These constructors are `native.Counter_empty()` and `native.Counter_sized(n)`.
Both return the same owner type and share `destroy` and `Counter_release`.
Parameter matching uses C++ types, including typedefs, qualified names,
templates, pointers, and references. The trailing `const` selects a const
instance method. Without it, selection prefers a matching non-const method.

An explicit signature can omit trailing defaulted parameters. For example,
`demo::open(const char*)` can select `open(const char*, Options* = nullptr)`.
Zeo uses only the supplied parameter types for the binding ABI. Defaulted
calls must resolve unambiguously in C++ and return a `Result` because evaluating
a default argument can throw.

To bind a concrete static or instance member template, give its explicit
template arguments, parameter signature, and Zeo alias in a class block:

```zeo
cpp import native from "record.hpp" {
    demo::Record as Record {
        new;
        make<int>(int) as from_int;
        read<std::int64_t>() const as read_i64;
    }
}
```

Clang resolves a full parameter list through a typed function or member
pointer. For an overloaded member template with arguments left to deduce,
Zeo can use a concrete return type from the declaration to form the pointer
type. When a selection omits trailing defaults, Clang checks the call
with the supplied arguments. The generated adapter applies the existing ABI
rules to the instantiated types and translates exceptions. Inline namespace
members can be selected through their enclosing namespace.
See the [direct JSON example](../../examples/cpp-nlohmann-json/README.md#direct-root-integer-example)
for a static template returning an owner and const templates reading scalars.

Possible C++ exceptions become `Result<_, CppError>` with allocation failure,
standard exception, and unknown exception cases. A verified `noexcept` call
returns its value directly when the adapter itself cannot fail. If the adapter
allocates an owner for a class returned by value or evaluates an omitted
default argument, the binding still returns `Result`. Match the variants of
the `CppError` enum:

```zeo
Result.Err(error) => {
    match error {
        kalman.CppError.AllocationFailure => { return 1; }
        kalman.CppError.StandardException => { return 2; }
        kalman.CppError.UnknownException => { return 3; }
    }
}
```

`AllocationFailure` catches `std::bad_alloc`, `StandardException` catches
other `std::exception` values, and `UnknownException` catches anything else.
By default these variants carry no payload. Call `destroy` on every
successful owner path.

### Mapping exceptions and capturing messages

Add `catch` entries to a C++ import block to give exception classes distinct
Zeo variants. Add `capture what;` to copy messages from standard exceptions.
Both options apply to the entire import, including free functions, methods,
constructors, and adapters that can throw while evaluating a default argument
or allocating a returned owner.

```zeo
cpp import config from "config.hpp" {
    catch demo::ParseError as Parse;
    catch demo::InputError as Input;
    capture what;
    demo::load;
}
```

The exception types must be complete classes that publicly and unambiguously
derive from `std::exception`. Aliases are resolved without their top-level
`const` or `volatile` qualifiers. The adapter catches `std::bad_alloc` first, then
the listed types in source order, then the remaining `std::exception` values,
and finally anything else. Put a derived type before its base when listing
both. Zeo rejects duplicate variants, the three built-in variant names, and
types already covered by an earlier mapping or by `AllocationFailure`.
An import block containing only exception options still infers declarations
from uses of the import alias.

With message capture enabled, the mapped variants, `StandardException`, and
`AllocationFailure` each carry a `CppExceptionMessage`. Match them with a
payload pattern such as `config.CppError.Parse(message)`. The copyable message
contains `bytes: [u8; 256]`, `len: usize`, and `truncated: bool`. The first
`len` bytes are the prefix of `what()` before the terminating NUL. They may
contain invalid UTF-8. `truncated` is true when the message exceeds the buffer
capacity, and unused bytes are zero. The adapter copies the bytes while the
exception is alive, without allocating or borrowing foreign storage. Zeo code
can keep the value and needs no cleanup. `UnknownException` stays a unit
variant because the thrown value has no available `what()` method.

With mappings alone, the new variants are unit variants. Options on one
import leave other imports of the same C++ function independent. Adapters
that already return directly for `noexcept` calls keep their original ABI.

Free functions, methods, and constructors use the following type
mappings. Fields use the result type for getters and the parameter type for
setters.

| C++ type | Zeo type |
| --- | --- |
| Scalar | Matching Zeo scalar |
| `size_t` / `std::size_t` | `usize` |
| `ptrdiff_t` / `std::ptrdiff_t` | `isize` |
| Object pointer, including pointers to incomplete types, `void*`, and `const char*` | `RawPointer` |
| Unscoped enum or `enum class` | Integer with the underlying type's width and signedness |
| Eligible record by value, by `const&`, or as an lvalue-reference result | Generated `repr(C)` struct copied from the native value |
| `const C&` / `C&` parameter for a selected class | `&C` / `&mut C` using the selected class's Zeo name |
| `C&` or `const C&` result for a selected non-owning class | Non-owning handle |
| `C` result for a selected owning class | `Result<C, CppError>` |
| Other object lvalue references, including results that borrow a selected owning class | `RawPointer` |
| `std::string_view` or `const std::string_view&` | `Text` parameter or `CppStringView` result |
| `std::string` or `const std::string&` parameter | `Text` |
| `std::string` result | `Result<CppString, CppError>` |
| `const std::string&` result | Borrowed `CppStringView`, wrapped in `Result` if the call can throw |

The pointer-sized mappings apply to typedefs at global scope or in `std` and
its inline namespaces when their width and signedness match the target's
standard typedefs.

Pointer and reference imports are unsafe. Keep the object alive, respect C++
constness, and supply valid, aligned pointers for references. A raw pointer
result never transfers ownership automatically. Call `destroy` on a successful
owned result just as you would for an imported constructor. If several class
aliases select the same C++ type in one block, function signatures use the
first alias. A class field getter uses the field type's first non-owning alias.

```zeo
cpp import native from "geometry.hpp" {
    value geometry::Vec2 as Point;
    geometry::offset;
}
```

`value` gives a C++ record an explicit Zeo name. The importer also generates
record types used by selected signatures, unless the record is selected as a
class in the same block. If both forms are selected explicitly, by-value
signatures use the value type and reference signatures follow the class rules.
Eligible records are trivially copyable and
standard-layout, with at least one public non-static, non-bitfield field, no base classes,
and no unions. Fields can be scalars, pointers, enums, or eligible nested
records. Typedefs and concrete template specializations are supported. A
`constexpr` constructor is compatible with these requirements. The adapter
checks size, alignment, and member offsets against the C ABI layout. A C++
`const&` value parameter receives a temporary copy valid for the call.

`CppStringView` contains `data: RawPointer` and `len: usize`. Its bytes may
contain NULs and may require UTF-8 validation. An empty view may have a null
pointer. Use a returned view while its backing storage is alive and before
mutating the owner in a way that invalidates the view. A `Text` argument
supplies borrowed bytes to a C++ `std::string_view` parameter. If the C++
object needs the bytes after the call, have it copy them into owned storage
or keep the Zeo backing storage alive for as long as C++ uses it.

For `std::string` parameters, the adapter copies the full `Text` byte range,
including embedded NULs. This copy can allocate, so the binding returns a
`Result` even if the C++ function is `noexcept`. Allocation failure maps to
`CppError.AllocationFailure`. Mutable `std::string&` parameters are unsupported.
The copied argument lives through the call. Use a borrowed string result
only when its backing storage is independent of that temporary argument.

A by-value `std::string` result owns a native string. Call `s.len()` to get
its byte count and `s.bytes()` to borrow its bytes. The borrow must end before
`api.destroy(move s)` or `api.CppString_release(move s)` deletes the string.
Call `intrinsic.text.validate` when the bytes need to be used as UTF-8 text.
An import block that returns multiple owned strings emits one `CppString` type.

In a safe wrapper, keep raw pointers inside the reviewed foreign call.
`intrinsic.mem.raw_ref` and `intrinsic.mem.raw_ref_mut` convert a shared or
mutable reference to a plain copyable value into a `RawPointer`. Use them
when C++ accepts the corresponding pointer and respects the borrow.
For a C++ API that reads a NUL-terminated `const char*`, use
`intrinsic.text.c_string_into(&mut buffer, value)` when the UTF-8 bytes and
terminator fit a caller-owned buffer, then pass the slice's address with
`intrinsic.mem.raw_slice`. For variable-length input, use
`intrinsic.text.c_string_small(N, &heap, value)` to keep up to `N` bytes
inline and spill longer values to the heap. Pass the owner's pointer with
`intrinsic.text.c_ptr` and defer `intrinsic.text.release` until the API finishes
using it. Use `Result.map_err` to translate
foreign or text-conversion errors into the wrapper's public error type.

You can select enum members and `constexpr` values. For example,
`cpp import native from "constants.hpp" { demo::Mode::Ready as ready; demo::limit; }`
exposes `native.ready` and `native.limit` as typed Zeo constants. Constant
imports must be usable in a C++ compile-time expression; ordinary runtime
`const` variables are rejected. Only selected declarations enter the module.
Object-like macros must be requested with `macro`, for example
`cpp import native from "flags.hpp" { macro FEATURE_LEVEL as level; }`.
Supported values are compile-time integers, booleans, finite floats, and UTF-8
string literals. Function-like and nonconstant macros fail at the selection.
Zeo evaluates selected macros for the active host and `[cpp].defines`; changing
a define or transitive header invalidates the cached import. String values are
`Text` constants. Macros not named in the import stay out of the Zeo module.
Bare class selections reject overloads and skip deleted members, copy and move
constructors, and assignment operators. A member block can select a unique
default constructor or a unique zero-argument `operator()` from an overload set.
Use a signature to choose other overloads explicitly. Inferred imports resolve the
constructors and members used through the import alias. Importing inheritance
relationships, inherited members or class conversions, function pointers,
member pointers, rvalue references, and C++ coroutines is outside this slice.
C variadic functions are unsupported. In the editor, navigation from an
imported call opens its declaration in the header.

## Examples

- Dear ImGui imports the upstream core and null backend headers directly.
  It selects overloads and omitted defaults, binds value records and class
  members, and uses `[cpp].sources` for upstream implementations and the
  Win32/DirectX 11 host. [Dear ImGui C++ binding](../../examples/cpp-imgui/README.md)
- PCG uses a header-only C++17 facade. It imports concrete templates,
  overloaded constructors and call operators, a statistics record by value,
  string views, scalar fields, and mapped exceptions with captured messages.
  [Direct PCG import](../../examples/cpp-direct/README.md)
- nlohmann/json uses a header-only C++17 facade over the upstream header.
  It passes `Text` to `std::string_view` parameters, inspects returned views
  while the document is alive, and writes strings into caller-owned buffers.
  Its mapped JSON exceptions expose captured messages through a detailed
  parse result. [nlohmann/json C++ binding](../../examples/cpp-nlohmann-json/README.md)
