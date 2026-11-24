# SQLite C Binding Example

Self-contained Zeo package binding the unmodified SQLite 3.54.1 amalgamation
(`sqlite3.c` / `sqlite3.h`).

## What it demonstrates

- **`c import` declarations and macros:** Imports SQLite functions and integer
  macros (`SQLITE_OK`, `SQLITE_ROW`, `SQLITE_DONE`, `SQLITE_OPEN_*`, and
  column type tags) directly from `sqlite3.h`.
- **Nested linear `resource struct` lifetimes:** `Database` and
  `Statement<'db>` are thread-affine `local resource struct` owners.
  `Database.prepare<'db>(&'db mut Database, ...)` ties `Statement<'db>` to the
  parent `Database` borrow, so Zeo enforces finalizing active statements before
  closing the database.
- **Zero-copy input bindings and typed results:** Passes borrowed UTF-8 `Text`
  and `Slice` blobs synchronously to SQLite using `SQLITE_TRANSIENT`, converts
  lengths with checked `exact`, and surfaces SQLite status codes through
  `Result<T, SqliteError>`.
- **Typed C callback:** Uses a reviewed `extern C fn` for
  `sqlite3_progress_handler` with an `export C fn` callback backed by a
  `repr(C)` `ProgressBudget` struct to track VM progress ticks and enforce
  query interruption budgets.

## Upstream provenance

See [PROVENANCE.md](src/vendor/sqlite/PROVENANCE.md) for the exact SQLite
`3.54.1` archive checksums, public-domain dedication, and unmodified source
details.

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
