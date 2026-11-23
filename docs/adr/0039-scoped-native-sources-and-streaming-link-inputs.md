---
status: accepted
---

# Scoped native-sources caching and streaming link inputs

Stop over-invalidating `native-sources` on unrelated `.zeo` edits and eliminate per-build full-file scratch copying of `--link-input` and `native-assets` archives.

## Context

Previously, incremental native host builds had two avoidable bottlenecks at package scale:

1. **Over-invalidation and redundant `.zeo` hashing on `native-sources`**:
   - Editable packages keyed `native-sources` via full-package `input_hash`, which hashed every file under `source-root` including `.zeo` sources.
   - Any `.zeo` edit changed `input_hash` and recompiled every host `native-sources` C translation unit, even though the CLI driver compiled them with `toolchain.compile_many(..., None)` (no header dependency closure tracking).
2. **Whole-archive scratch copying and double hashing on `--link-input` / `native-assets`**:
   - Linking with external `.obj`/`.o` objects or `.lib`/`.a` archives called `fs::read` + `fs::write` into temporary `foreign-*` scratch files on every build, and re-read uncached inputs again before cache publication.

## Decision

1. **Scoped host `native-sources` object reuse (`zeo-native-source-v2`)**:
   - Separate `NativeSource` fingerprints into `file_hash` (translation-unit C source bytes), `path_set_hash` (package file-path membership without hashing `.zeo` file contents on editable packages), and `input_hash` (for targets without C closure tracking such as Wasm).
   - Key host `native-sources` objects by domain tag `zeo-native-source-v2`, source path, `file_hash`, `path_set_hash`, validated `ToolchainContext::compile_identity()`, profile, target kind, and C runtime flags (`floating`, `threads`, `net`, `dl`).
   - Compile misses through `Toolchain::compile_native_many` with `allow_empty = true` (permitting standalone headerless `.c` files) so MSVC `/sourceDependencies` and GCC/Clang depfiles produce validated `DependencyClosure` records (`files`, local `absent` shadow probes, and `-E`/`/P` preprocessor witnesses when dynamic). Validate closures in batch before reuse and before publishing cached records (`native-objects/{key}.{obj,o}` and `{key}.json`), and report `native_source_objects_compiled` / `native_source_objects_reused` metrics.

2. **Streaming direct link-input validation in `zeo_build::link_input`**:
   - Add `zeo_build::link_input::{ValidatedLinkInput, validate_and_hash}` in `crates/zeo-build` to inspect object/archive magic bytes and compute the content SHA-256 hash using a 64 KiB streaming buffer while opening the input in read-shared mode (`FILE_SHARE_READ` on Windows, falling back if a caller holds an incompatible share lock).
   - Pass original user/package paths directly to the native linker while holding any acquired read locks across linking; gate pre-publication re-verification on `newly_linked` images and skip re-hashing inputs outside the compiler cache root when a read-shared lock prevented concurrent modification.

## Consequences

- Editing `.zeo` modules in packages with host `native-sources` reuses compiled C objects across builds while invalidating reliably when the `.c` file, included headers, or shadowed local header candidates change.
- Prebuilt `.lib` / `.a` / `.obj` / `.o` link inputs are hashed once in a streaming pass and never copied into temporary `foreign-*` scratch directories, while still invalidating downstream executables and shared libraries whenever an external archive changes on disk.
