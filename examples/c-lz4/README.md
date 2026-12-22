# LZ4 C Binding Example

Zeo package binding the unmodified LZ4 `v1.11.1` library
(`lz4.c` / `lz4.h`).

The package compiles upstream `lz4.c` directly through `[c].sources`.

## What it demonstrates

- **`c import` with C functions and integer macros:** Imports LZ4 compression
  and decompression entry points alongside `LZ4_VERSION_NUMBER` and
  `LZ4_MAX_INPUT_SIZE`.
- **Zero-copy `Slice` / `SliceMut` FFI contracts:** Passes caller-owned input
  and output byte views directly via `raw_slice` and `raw_slice_mut` without
  intermediate staging allocations or copy loops.
- **Checked integer boundary conversions:** Validates `usize` lengths with
  `core.num.exact(i32, ...)` and `LZ4_MAX_INPUT_SIZE` before crossing into
  C `int` lengths.
- **Type-safe options and errors:** Wraps acceleration levels in a
  `repr(transparent)` `Acceleration` newtype and maps negative/zero C return
  codes into `Result<usize, Lz4Error>`.

## Upstream provenance

The [vendor manifest](vendor.json) pins LZ4 v1.11.1 and lists the files fetched
from upstream, including the BSD-2-Clause license.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/c-lz4:fetch
mise run //examples/c-lz4:test
mise run //examples/c-lz4:run
```

The build, check, test, and run tasks fetch the pinned native sources and
`zeo-core` dependency automatically.
From this example directory, use `mise run fetch`, `mise run test`, or
`mise run run`. If you invoke Zeo directly, run the fetch task first.

### Manual commands

Run these commands from this example directory with Zeo on your PATH. On
Windows, use an x64 Developer PowerShell for Visual Studio.

`c import` requires LLVM `libclang`. Set `LIBCLANG_PATH` if automatic discovery
does not find it:

- **Windows PowerShell (x64 MSVC):**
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
