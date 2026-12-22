# `nlohmann/json` C++ Binding Example

This Zeo package uses `cpp import` with the unmodified `nlohmann/json` v3.12.0
(MIT). Both targets select declarations from `json.hpp`. The `app` target
uses a Zeo `Document` facade for JSON Pointer queries, string extraction,
and serialization.

## Direct root integer example

From this example directory, fetch the pinned header with `mise run fetch`,
then run these commands using Zeo on your PATH:

```sh
zeo check package.toml --target direct
zeo run package.toml --target direct
```

The program selects `nlohmann::json::parse<const char*>` with the iterator-pair
signature. The pointers bracket the input bytes for the duration of the call.
Parsing returns an owned `Json` on success. The example defers
`destroy(move document)` immediately, so every subsequent return releases it.
The class block's `new` selection enables this owner and its destructor.
The generated adapter maps the C++ parse exception to `CppError.ParseError`.

The example checks the JSON number kind before reading a scalar with
`get<std::int64_t>()` or `get<std::uint64_t>()`. Positive integers can be stored
as unsigned, so it checks that the value fits in `i64` before converting. The
tests cover signed and unsigned integers, a fractional number, unsigned
overflow into `i64`, and malformed input.

## Facade example

- Structured `catch` entries map C++ exceptions to typed `JsonError` variants.
  With `capture what;`, `Document.parse_detailed` exposes the exception
  message as bytes. Read the first `message.len` bytes and use
  `message.truncated` to tell whether the message exceeded 256 bytes.
- `Document.parse` passes the input byte range to the parser, and JSON Pointer
  queries pass `Text` to the nested `json_pointer` constructor's
  `const std::string&` parameter. `Document.parse_bytes` validates UTF-8
  before parsing a `Slice`. `Document.string_len` reads the byte length from
  a borrowed `CppStringView` while the document is alive. String extraction
  and serialization write into caller-provided `SliceMut` buffers. The dump
  wrapper copies from the owned `CppString` and then destroys it.
- `Document` is a `local resource struct` that owns the imported
  `RawDocument`. `Document.destroy(move doc)` consumes the owner and runs
  the C++ destructor. A Zeo atomic counter tracks active owners for the tests.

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

The build, check, test, and run tasks fetch the pinned native sources and
`zeo-core` dependency automatically.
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
