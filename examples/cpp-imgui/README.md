# Dear ImGui C++ Binding Example

Self-contained Zeo package binding unmodified Dear ImGui `v1.93.0` (`MIT`)
using the headless null backend (`imgui_impl_null`) and a reviewed `extern "C"`
C++ shim compiled through `[cpp].sources`.

## Why a reviewed `extern "C"` shim here?

Dear ImGui's public C++ header (`imgui.h`) makes heavy use of function
overloading, default arguments, and by-value `ImVec2`/`ImVec4` types with C++
constructors, which sit outside Zeo's direct `cpp import` subset. Compiling
Dear ImGui alongside a thin `extern "C"` C++ wrapper via `[cpp].sources` gives:

- **Zero C++ exceptions crossing into Zeo:** Every shim entry point catches
  `std::bad_alloc` / `std::exception` / `...` and returns status codes mapped to
  `Result<T, ImGuiError>`.
- **Compile-time frame & window scoping:** `Context` -> `Frame<'ctx>` ->
  `Window<'frame>` are thread-affine `local resource struct` owners, so Zeo
  statically rejects destroying a context mid-frame or forgetting `Window.end`
  even when a window is collapsed (`!Window.is_visible(&win)`).
- **Incremental C++ object reuse:** Editing Zeo UI code recompiles only the
  changed Zeo unit while reusing cached C++ object files for `imgui*.cpp` and
  `imgui_shim.cpp`.
- **Headless CI verification + backend swap:** Runs with `imgui_impl_null.cpp`
  and asserts real `ImDrawData` vertex/index generation plus synthetic mouse
  clicks without requiring a window or GPU. To attach a live window/renderer,
  swap `imgui_impl_null.cpp` in `package.toml` and `imgui_shim.cpp` for a
  backend such as SDL3 or GLFW + OpenGL/Vulkan.

## Upstream provenance

The [vendor manifest](vendor.json) pins Dear ImGui v1.93.0 and lists the files
fetched from upstream, including the null backend and MIT license.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/cpp-imgui:fetch
mise run //examples/cpp-imgui:test
mise run //examples/cpp-imgui:run
```

The build, check, test, and run tasks fetch missing sources automatically.
From this example directory, use `mise run fetch`, `mise run test`, or
`mise run run`. If you invoke Zeo directly, run the fetch task first.

### Manual commands

Run these commands from this example directory with Zeo on your PATH. On
Windows, use an x64 Developer PowerShell for Visual Studio.

- **Windows PowerShell (x64 MSVC):**
  ```powershell
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  zeo build package.toml --target app --explain
  ```
- **Linux / WSL Ubuntu (x64):**
  ```sh
  zeo fmt --check src
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  ```
