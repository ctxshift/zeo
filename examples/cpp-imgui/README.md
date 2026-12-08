# Dear ImGui C++ Binding Example

Self-contained Zeo package binding unmodified Dear ImGui `v1.93.0` (`MIT`)
directly through `cpp import` on `imgui.h` and `imgui_impl_null.h`, with both:

- **`app` target (headless, Windows & Linux):** drives `imgui_impl_null` for CI
  and deterministic draw-data verification.
- **`gui` target (interactive window, Windows DirectX 11):** opens a live Win32
  + DirectX 11 window rendering the Zeo control panel and Dear ImGui demo
  window through `imgui_impl_win32` + `imgui_impl_dx11`.

## How direct `cpp import` replaces the old C ABI shim

Zeo imports unmodified `imgui.h` and `imgui_impl_null.h` directly in
[imgui.zeo](src/imgui/imgui.zeo) without any handwritten `extern "C"` bridge:

- **Explicit overload & default-argument selection:** selects exact overloads
  and omitted-default signatures such as `ImGui::CreateContext()`,
  `ImGui::Begin(const char*)`, `ImGui::Button(const char*, const ImVec2&)`,
  `ImGui::SameLine()`, and `ImGui::ProgressBar(float, const ImVec2&)`.
- **`value` structs & selective class member blocks:** maps `ImVec2` and
  `ImDrawVert` by value alongside selective field and method blocks on
  `ImGuiIO` (`IniFilename`, `DisplaySize`, `DeltaTime`, `Framerate`, mouse
  input methods) and `ImDrawData`. The vertex query follows `CmdLists` and
  `VtxBuffer` through non-owning handles, checks the indices in Zeo, and calls
  the const `ImVector::operator[]` overload. The adapter copies the indexed
  `ImDrawVert` into a Zeo value.
- **Exception isolation & linear owners:** [imgui_host.hpp](src/native/imgui_host.hpp)
  exposes `Win32Dx11Host` (with mapped `HostError` / `UnsupportedPlatformError`
  and `capture what;`) wrapped inside `GuiApp` -> `GuiFrame<'app>` ->
  `Window<'frame>`, enforcing frame/window scoping at compile time.
  The same C++ bridge formats the control panel's frame rate and step count
  with Dear ImGui's text API.
- **Cross-platform `[cpp].sources`:** [imgui_host.cpp](src/native/imgui_host.cpp)
  compiles Dear ImGui's Win32 and DirectX 11 backends under `#ifdef _WIN32` and
  provides a clean stub on non-Windows hosts that throws
  `UnsupportedPlatformError` when launched as `gui`.

## Upstream provenance

The [vendor manifest](vendor.json) pins Dear ImGui v1.93.0 and lists all core,
demo, null, Win32, and DirectX 11 files fetched from upstream, plus the MIT
license.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
# Headless verification (Windows and Linux)
mise run //examples/cpp-imgui:test
mise run //examples/cpp-imgui:run

# Interactive Win32 + DirectX 11 window (Windows)
mise run //examples/cpp-imgui:run:gui
```

Set `ZEO_IMGUI_MAX_FRAMES=5` in your environment to smoke-test the `gui` target
for a fixed number of rendered frames before exiting. From inside this directory,
run `mise run test`, `mise run run`, or `mise run run:gui`. All check, build,
test, and run tasks fetch missing vendor sources automatically.

### Manual commands

Run these commands from this example directory with `zeo` and LLVM `libclang`
configured (`$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'` on Windows in an
x64 Developer PowerShell, or `export LIBCLANG_PATH=...` on Linux):

```powershell
zeo check package.toml --target app
zeo test package.toml --target app
zeo run package.toml --target app

# Windows GUI target
zeo check package.toml --target gui
zeo run package.toml --target gui
```
