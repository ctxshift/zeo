# Tree-sitter C Binding Example

Zeo package binding `tree-sitter` `v0.27.2` and
`tree-sitter-json` (`MIT`) without custom C wrapper functions.

The package compiles upstream `lib.c` and the JSON grammar via `[c].sources`.
The Linux host table sets the feature macros the Tree-sitter core needs.

## What this example demonstrates

- **By-value C structs:** `c import ts_api from "tree_sitter/api.h"` selects
  `TSPoint`, `TSNode`, and the functions that pass them by value. The
  importer checks both layouts, including the fixed `context` array in
  `TSNode`. The public wrapper exposes a Zeo `Point` value.
- **Linear resource ownership:** `Parser` (`ts_parser_delete`) and `Tree`
  (`ts_tree_delete`) are thread-affine `local resource struct`s released via
  `defer`.
- **Lifetime-bound `Node<'tree>` views:** `Tree.root_node(&tree)` and node
  navigation helpers return `Node<'tree>` tied to `&'tree tree`, so syntax nodes
  cannot outlive the `Tree` whose arena owns them.

## Upstream provenance

The [vendor manifest](vendor.json) pins Tree-sitter v0.27.2 and its JSON grammar,
records the six Unicode include adjustments, and fetches both MIT licenses
and the Unicode license.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/c-tree-sitter:fetch
mise run //examples/c-tree-sitter:test
mise run //examples/c-tree-sitter:run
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
