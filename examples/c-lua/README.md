# Lua 5.4 Bidirectional C Binding Example

Zeo package binding the unmodified Lua `5.4.9` C library.

The `[c].sources` list compiles the upstream Lua library files as separate C
translation units. The interpreter and bytecode compiler entry points are
excluded.

## What it demonstrates

- **Multi-header `c import` + typed `Callback`:** Imports Lua core, auxiliary,
  and standard library APIs from `lua.h`, `lauxlib.h`, and `lualib.h`.
  The importer maps `lua_pushcclosure`'s `lua_CFunction` argument to
  `Callback<RawPointer, i32>`.
- **Bidirectional Zeo <-> Lua calls:** Zeo creates and configures a
  thread-affine `local resource struct LuaState` with immediate `defer close`,
  registers `export C fn` callbacks in Lua globals, and evaluates scripts that
  call back into Zeo.
- **Non-`longjmp` callback boundary:** Zeo callbacks use safe non-throwing
  argument readers (`cb_arg_i64`, `cb_arg_f64`, `cb_arg_bytes_into`) and return
  `(nil, error_code)` using non-allocating stack pushes. `lua_error` and
  `lua_pushlstring` can both jump past Zeo cleanup. The Lua test script
  translates integer codes to diagnostic text after the callbacks return.
- **Error translation & stack hygiene:** Maps Lua status codes to
  `Result<T, LuaError>` and pops error/result slots so the Lua stack stays
  balanced.

## Upstream provenance

The [vendor manifest](vendor.json) pins Lua 5.4.9 and verifies its archive and
installed files. Fetching extracts the MIT license from Lua's documentation.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/c-lua:fetch
mise run //examples/c-lua:test
mise run //examples/c-lua:run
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
