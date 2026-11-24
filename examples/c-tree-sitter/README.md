# Tree-sitter C Binding Example

Self-contained Zeo package binding vendored `tree-sitter` `v0.27.2` and
`tree-sitter-json` (`MIT`) without custom C wrapper functions.

## What this example demonstrates

- **`c import` + reviewed by-value `repr(C)` ABI:** `Parser` and `Tree` cleanup
  and parser construction use `c import ts_api from "tree_sitter/api.h"`, while
  functions taking or returning `TSPoint` and `TSNode` by value declare reviewed
  `repr(C)` structs (`Point` and flattened `TsNodeRaw`) validated at C compile
  time via `_Static_assert` checks in `src/native/ts_abi_check.c`.
- **Linear resource ownership:** `Parser` (`ts_parser_delete`) and `Tree`
  (`ts_tree_delete`) are thread-affine `local resource struct`s released via
  `defer`.
- **Lifetime-bound `Node<'tree>` views:** `Tree.root_node(&tree)` and node
  navigation helpers return `Node<'tree>` tied to `&'tree tree`, so syntax nodes
  cannot outlive the `Tree` whose arena owns them.

## Upstream provenance

See [PROVENANCE.md](src/vendor/PROVENANCE.md),
[tree-sitter LICENSE](src/vendor/tree-sitter/LICENSE), and
[tree-sitter-json LICENSE](src/vendor/tree-sitter-json/LICENSE) for pinned
commits, licenses, and minimal relative-include layout adaptations.

## Build, test, and run

- **Windows PowerShell (x64 MSVC + LLVM libclang):**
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
