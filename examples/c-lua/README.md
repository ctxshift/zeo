# Lua 5.4 Bidirectional C Binding Example

Self-contained Zeo package binding the unmodified Lua `5.4.9` C library.

## What it demonstrates

- **Multi-header `c import` + typed `Callback`:** Imports Lua core, auxiliary,
  and standard library APIs from `lua.h`, `lauxlib.h`, and `lualib.h`, paired
  with a reviewed `extern C fn lua_pushcclosure` taking `Callback<RawPointer, i32>`.
- **Bidirectional Zeo <-> Lua calls:** Zeo creates and configures a
  thread-affine `local resource struct LuaState` with immediate `defer close`,
  registers `export C fn` callbacks in Lua globals, and evaluates scripts that
  call back into Zeo.
- **Non-`longjmp` callback boundary:** Zeo callbacks use safe non-throwing
  argument readers (`cb_arg_i64`, `cb_arg_f64`, `cb_arg_bytes_into`) and return
  `(nil, "error")` instead of invoking Lua's `longjmp`-based `lua_error`,
  preserving Zeo resource cleanup invariants.
- **Error translation & stack hygiene:** Maps Lua status codes to
  `Result<T, LuaError>` and pops error/result slots so the Lua stack stays
  balanced.

## Upstream provenance

See [PROVENANCE.md](src/vendor/lua/PROVENANCE.md) and
[LICENSE](src/vendor/lua/LICENSE) for upstream version, checksum, and MIT
license details.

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
