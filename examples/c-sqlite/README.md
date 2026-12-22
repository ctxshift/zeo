# SQLite C Binding Example

Zeo package binding the unmodified SQLite 3.54.1 amalgamation
(`sqlite3.c` / `sqlite3.h`).

The package compiles upstream `sqlite3.c` through `[c].sources`. The manifest
selects a single-threaded build, disables extension loading, and enables the
POSIX declarations the Unix VFS uses on Linux.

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
- **Typed C callback:** Imports `sqlite3_progress_handler` with a typed callback
  parameter and passes an `export C fn` backed by a
  `repr(C)` `ProgressBudget` struct to track VM progress ticks and enforce
  query interruption budgets.

## Upstream provenance

The [vendor manifest](vendor.json) pins the SQLite 3.54.1 amalgamation and
verifies the archive and installed files. The public domain dedication is
included in the fetched SQLite headers.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/c-sqlite:fetch
mise run //examples/c-sqlite:test
mise run //examples/c-sqlite:run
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
