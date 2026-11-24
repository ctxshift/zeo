# Direct C++ Import Example (`pcg-cpp`)

Self-contained Zeo package demonstrating direct `cpp import` without any
handwritten `extern "C"` shim or `[cpp].sources`, wrapping
[`imneme/pcg-cpp` pinned in the vendor manifest](vendor.json) (`MIT` / `Apache-2.0`).

## What this example demonstrates

- **No C wrapper or `[cpp].sources`:** Zeo parses `src/native/pcg_bridge.hpp`
  with `libclang` and compiles only small generated C++ adapter translation
  units with the host C++ compiler.
- **Pure C++17 facade design (`pcg_bridge.hpp`):** Upstream `pcg32` uses
  multi-overload constructors, template SFINAE, and overloaded `operator()`.
  `pcg_bridge.hpp` exposes single-constructor, non-overloaded, scalar-ABI C++17
  templates and classes so `cpp import` can bind them directly while keeping
  header-only single-instance atomic counters (`inline` function statics) across
  generated adapter translation units. Contrast this with
  [the Dear ImGui example](../cpp-imgui/README.md), where a large compiled C++
  library with heavy overloading and value structs uses a reviewed `extern "C"`
  shim and `[cpp].sources`.
- **Concrete template specializations:** `pcg_bridge::SampleStream<double>`,
  `pcg_bridge::SampleStream<int>`, `pcg_bridge::clamp_unit<double>`, and
  `pcg_bridge::clamp_unit<float>`.
- **`constexpr`, enum, and macro constants:** `EngineKind::Pcg32`,
  `EngineKind::Pcg64`, `kDefaultSeed`, `kDefaultStream`, `kUnitScale`, plus
  `macro PCG_BRIDGE_API_VERSION` and `macro PCG_BRIDGE_MAX_CAPACITY` fed from
  `[cpp].defines` in `package.toml`.
- **Public scalar field accessors:** Read-only `const` field (`initial_seed`)
  alongside mutable fields (`stream_id`, `draws`) via generated getters/setters.
- **`noexcept` vs `Result<T, CppError>`:** `noexcept` methods return scalar
  values directly, while throwing constructors/methods catch
  `std::bad_alloc` (`AllocationFailure`), `std::exception`
  (`StandardException`), and non-`std::exception` throws (`UnknownException`)
  without unwinding across the ABI boundary.
- **Deterministic destructor cleanup:** `native.destroy(move raw)` runs C++
  `delete` on scope exit (`defer`), verified via live atomic instance counts.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/cpp-direct:fetch
mise run //examples/cpp-direct:test
mise run //examples/cpp-direct:run
```

The build, check, test, and run tasks fetch missing sources automatically.
From this example directory, use `mise run fetch`, `mise run test`, or
`mise run run`. If you invoke Zeo directly, run the fetch task first.

### Manual commands

Run these commands from this example directory with Zeo on your PATH. On
Windows, use an x64 Developer PowerShell for Visual Studio.

`cpp import` requires `libclang` (`LIBCLANG_PATH`) and a host C++17 compiler:

- **Windows PowerShell (x64 MSVC + LLVM libclang):**
  ```powershell
  $env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  zeo build package.toml --target app --timings
  ```
- **Linux / WSL Ubuntu (x64):**
  ```sh
  export LIBCLANG_PATH=/usr/lib/llvm-14/lib
  zeo fmt --check src
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  ```
