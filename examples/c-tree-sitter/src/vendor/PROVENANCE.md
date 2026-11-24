# Upstream Provenance: `tree-sitter` and `tree-sitter-json`

## `tree-sitter`
- **Project:** Tree-sitter incremental parsing library (C runtime)
- **Upstream Repository:** <https://github.com/tree-sitter/tree-sitter>
- **Pinned Tag / Commit:** `v0.27.2` (`3fb7be49145acfb07e33b61ed5689e2b6771b2e9`)
- **License:** MIT (`tree-sitter/LICENSE` and ICU unicode license `tree-sitter/unicode/LICENSE`)
- **Copied Files:**
  - `LICENSE` -> `tree-sitter/LICENSE`
  - `lib/include/tree_sitter/api.h` -> `tree-sitter/tree_sitter/api.h`
  - `lib/src/*`, `lib/src/portable/endian.h`, `lib/src/unicode/*` -> `tree-sitter/`
- **Local Build Adaptations:**
  1. Flattened `lib/include/tree_sitter/api.h` alongside `lib/src/*` inside `tree-sitter/` so quoted `#include "tree_sitter/api.h"` resolves directly without extra C compiler `-I` flags under `native-sources`.
  2. Changed 6 self-directory quoted includes in `tree-sitter/unicode/` (`umachine.h`, `utf16.h`, `utf8.h`) from `"unicode/*.h"` to `"*.h"` so sibling headers resolve directly relative to `unicode/`.
  3. `src/native/ts_core_tu.c` defines `_POSIX_C_SOURCE=200809L` and `_DEFAULT_SOURCE=1` on non-Windows hosts before `#include "../vendor/tree-sitter/lib.c"` so Linux `-std=c11 -pedantic-errors` exposes `le16toh`, `be16toh`, and `fdopen`.

## `tree-sitter-json`
- **Project:** JSON grammar for Tree-sitter
- **Upstream Repository:** <https://github.com/tree-sitter/tree-sitter-json>
- **Pinned Commit:** `254c42a6476413b776221e03982ac8ae159eeb72`
- **License:** MIT (`tree-sitter-json/LICENSE`)
- **Copied Files (unmodified):**
  - `LICENSE` -> `tree-sitter-json/LICENSE`
  - `src/parser.c` -> `tree-sitter-json/src/parser.c`
  - `src/tree_sitter/alloc.h` -> `tree-sitter-json/src/tree_sitter/alloc.h`
  - `src/tree_sitter/array.h` -> `tree-sitter-json/src/tree_sitter/array.h`
  - `src/tree_sitter/parser.h` -> `tree-sitter-json/src/tree_sitter/parser.h`
- **Local Modifications:** None.
