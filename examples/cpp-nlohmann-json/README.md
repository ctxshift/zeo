# `nlohmann/json` C++ Binding Example

Self-contained Zeo package binding unmodified `nlohmann/json` `v3.12.0` (`MIT`)
through a reviewed `extern "C"` C++ wrapper compiled via `[cpp].sources`.

## What this example demonstrates

- **Exception translation at the C++ ABI boundary:** `src/native/json_shim.cpp`
  catches `nlohmann::json::parse_error`, `type_error`, `out_of_range`,
  `std::bad_alloc`, `std::exception`, and `...` before returning across `extern "C"`,
  so malformed JSON, invalid JSON Pointers, and type mismatches translate into
  typed `JsonError` variants (`ParseError`, `TypeError`, `OutOfRange`,
  `AllocationFailure`, `BufferTooSmall`, `UnknownError`) without unwinding across
  C.
- **Initialized `repr(C)` outcome records:** Every shim query returns a fully
  initialized `repr(C)` outcome struct (`status` + typed payload or length)
  checked against C++ `sizeof(...)` assertions.
- **`std::string_view` to Zeo slice bridging:** Parses directly from borrowed
  Zeo `Slice` bytes (`json_shim_parse`) and extracts strings/dumps into
  caller-provided `SliceMut` buffers (`json_shim_get_string`, `json_shim_dump`).
- **Deterministic owner lifetime:** `Document` is a `local resource struct`
  owning the heap `nlohmann::json *`, destroyed deterministically via
  `Document.destroy(move doc)` and checked against atomic live-document counts.

## Upstream provenance

The [vendor manifest](vendor.json) pins nlohmann/json v3.12.0 and lists the
single header and the upstream MIT license.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/cpp-nlohmann-json:fetch
mise run //examples/cpp-nlohmann-json:test
mise run //examples/cpp-nlohmann-json:run
```

The build, check, test, and run tasks fetch missing sources automatically.
From this example directory, use `mise run fetch`, `mise run test`, or
`mise run run`. If you invoke Zeo directly, run the fetch task first.

### Manual commands

Run these commands from this example directory with Zeo on your PATH. On
Windows, use an x64 Developer PowerShell for Visual Studio.

- **Windows PowerShell (x64 MSVC + LLVM libclang):**
  ```powershell
  $env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  ```
- **Linux / WSL Ubuntu (x64):**
  ```sh
  export LIBCLANG_PATH=/usr/lib/llvm-14/lib
  zeo fmt --check src
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  ```
