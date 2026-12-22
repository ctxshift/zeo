# Single-Header C Library Example (`stb_image`)

Zeo package binding unmodified `stb_image.h` and
`stb_image_write.h` (`Public Domain / MIT`) as a single-header C library without
any custom C wrapper functions.

The package registers `src/native/stb_impl.c` in `[c].sources` to instantiate
both headers once.

## What this example demonstrates

- **Single-header C instantiation:** `src/native/stb_impl.c` contains only the
  implementation macros (`STB_IMAGE_IMPLEMENTATION`,
  `STB_IMAGE_WRITE_IMPLEMENTATION`) with `STBI_NO_STDIO`, `STBI_NO_LINEAR`,
  `STBI_NO_HDR`, and `STBI_WRITE_NO_STDIO` enabled so integer-only PNG
  decoding/encoding needs no disk I/O or `libm`.
- **`c import` with callbacks:** The bindings import functions and enum
  constants from `stb_image.h`. The imported `stbi_write_png_to_func` from
  `stb_image_write.h` calls the exported Zeo callback `stb_png_write_cb` to
  stream encoded PNG bytes into a caller-owned `SliceMut`.
- **Owned C-allocated pixel memory:** `Image` is a `local resource struct`
  owning the buffer returned by `stbi_load_from_memory`, releasing it cleanly via
  `stbi_image_free` in `Image.free(move img)`.
- **Lifetime-bound `PixelView<'img>`:** `Image.pixels(&img)` returns a
  `PixelView<'img>` tied to `&'img img`, preventing `Image.free(move img)` while
  pixel views remain live.

## Upstream provenance

The [vendor manifest](vendor.json) pins the stb revision and lists the two
headers and their upstream license.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/c-stb-image:fetch
mise run //examples/c-stb-image:test
mise run //examples/c-stb-image:run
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
