# `nlohmann/json` C++ Binding Example

This Zeo package uses direct `cpp import` to bind the unmodified
`nlohmann/json` v3.12.0 (MIT) through the header-only C++17 facade
`src/native/json_bridge.hpp`. Zeo generates the native adapters. The package
needs only C++ include directories and a language standard in `[cpp]`.

## What this example demonstrates

- Structured `catch` entries map C++ exceptions to typed `JsonError` variants.
  With `capture what;`, `Document.parse_detailed` exposes the exception
  message as bytes. Read the first `message.len` bytes and use
  `message.truncated` to tell whether the message exceeded 256 bytes.
- `Document.parse` and JSON Pointer queries pass Zeo `Text` directly to
  `std::string_view` parameters. `Document.parse_bytes` validates UTF-8
  before parsing a `Slice`. `Document.string_len` reads the byte length from
  a borrowed `CppStringView` while the document is alive. String extraction
  and serialization write into caller-provided `SliceMut` buffers.
- `Document` is a `local resource struct` that owns the imported
  `RawDocument`. `Document.destroy(move doc)` consumes the owner and runs
  the C++ destructor. The tests track active owners with an atomic counter.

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
