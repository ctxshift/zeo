# LZ4 C Binding Example

Self-contained Zeo package binding the unmodified LZ4 `v1.11.1` library
(`lz4.c` / `lz4.h`).

## What it demonstrates

- **`c import` with C functions and integer macros:** Imports LZ4 compression
  and decompression entry points alongside `LZ4_VERSION_NUMBER` and
  `LZ4_MAX_INPUT_SIZE`.
- **Zero-copy `Slice` / `SliceMut` FFI contracts:** Passes caller-owned input
  and output byte views directly via `raw_slice` and `raw_slice_mut` without
  intermediate staging allocations or copy loops.
- **Checked integer boundary conversions:** Validates `usize` lengths with
  `intrinsic.num.exact(i32, ...)` and `LZ4_MAX_INPUT_SIZE` before crossing into
  C `int` lengths.
- **Type-safe options and errors:** Wraps acceleration levels in a
  `repr(transparent)` `Acceleration` newtype and maps negative/zero C return
  codes into `Result<usize, Lz4Error>`.

## Upstream provenance

See [PROVENANCE.md](src/vendor/lz4/PROVENANCE.md) and
[LICENSE](src/vendor/lz4/LICENSE) for upstream commit details and the
BSD-2-Clause license.

## Build, test, and run

`c import` requires LLVM `libclang`. Set `LIBCLANG_PATH` if automatic discovery
does not find it:

- **Windows PowerShell (x64 MSVC):**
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
