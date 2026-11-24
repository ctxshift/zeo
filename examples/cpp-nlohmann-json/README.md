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

See [PROVENANCE.md](src/vendor/nlohmann/PROVENANCE.md) and
[LICENSE.MIT](src/vendor/nlohmann/LICENSE.MIT) for upstream commit details and
the MIT license.

## Build, test, and run

- **Windows PowerShell (x64 MSVC + LLVM libclang):**
  ```powershell
  $env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
  mise run toolchain -- zeo check package.toml --target app
  mise run toolchain -- zeo test package.toml --target app
  mise run toolchain -- zeo run package.toml --target app
  ```
- **Linux / WSL Ubuntu (x64):**
  ```sh
  export LIBCLANG_PATH=/usr/lib/llvm-14/lib
  zeo fmt --check src
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  ```
