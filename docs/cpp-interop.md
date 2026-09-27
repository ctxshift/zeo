# Direct C++ imports

Zeo can import selected declarations from a C++ header without copying their
signatures into Zeo or writing a C wrapper. This host-only feature needs
libclang for the import and a compatible C++ compiler for generated adapters.
Projects without `cpp import` do not load libclang or compile C++ adapters.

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
cpp import math from "math.hpp" { demo::answer; }
fn main() -> i32 {
    unsafe {
        if math.answer() != 42 { return 1; }
    }
    return 0;
}
```

Run `zeo build` or `zeo run` from the package directory. If implementation
code is in a `.cpp`, `.cc`, or `.cxx` file, add it to `[cpp].sources` using a
path under `source-root`, for example `sources = ["src/native/math.cpp"]`.
`include-dirs` are ordered package-relative paths; a quoted header is searched
beside the Zeo file first. Add native libraries through the ordinary package
link settings when the implementation comes from an external library.

Set `LIBCLANG_PATH` to the directory containing `libclang.dll` on Windows or
`libclang.so` on Linux if it is not discoverable. Set `CXX` to a compiler path
only if the default host C++ compiler is unsuitable. Windows uses the installed
x64 MSVC environment and `cl`; Linux uses `c++`. C++ imports are unsupported in
WASI components. Ordinary `zeo check` needs libclang but not the C++ compiler;
`zeo build` needs both. `zeo build --timings` shows importer and C++ object
reuse. Objects and validated imports live under `.zeo-cache` beside the output.

Selected names are fully qualified, and a concrete template specialization
such as `demo::Box<int>` may be selected. A class imported as `Box` exposes an
opaque owner `Box`, `Box_new`, `Box_release`, and public methods as `Box_METHOD`.
The generated owner cannot be copied or transferred across threads. Its calls
require `unsafe`; a binding package can expose safe Zeo functions after
reviewing the foreign lifetime, mutation, failure, and thread contracts.
Possible C++ exceptions become `Result<_, CppError>` with allocation failure,
standard exception, and unknown exception cases. A verified `noexcept` method
returns its value directly. Use release on every successful owner path.

The current importer accepts scalar parameters and results, selected free
functions, nonvirtual class methods, constructors, and concrete templates.
Overloaded methods and multiple constructors are rejected until selection can
name a specific signature. Inheritance, virtual dispatch, callbacks, C++
coroutines, and by-value nontrivial C++ objects are outside this slice. In the
editor, navigation from an imported call opens its declaration in the header.
