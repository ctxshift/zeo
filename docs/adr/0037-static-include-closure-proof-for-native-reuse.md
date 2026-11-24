---
status: accepted
---

# Static include-closure proof for native object reuse

Validate cached Windows MSVC C objects from statically proven include closures instead of replaying `cl.exe /P` per cached object on every incremental build. Fall back to controlled `/P` preprocessor transcripts automatically whenever a source or header uses dynamic preprocessor features or cannot be completely accounted for.

## Context

Under the validated MSVC closure pipeline, object compilation already captured exact compiler/tool components, ordered `INCLUDE` roots, and the SHA-256 closure of all opened headers from `/Zs /sourceDependencies`. However, because C preprocessor directives can branch on `__has_include`, expand macro `#include` paths, rewrite include targets via `#pragma include_alias`, or paste special preprocessor keywords (`##` / `%:%:`), reuse validation previously spawned `cl.exe /P` for every cached object on every rebuild to prove that creating new files or using dynamic probes would not change preprocessing. On 200+ module projects, those per-unit `cl.exe /P` replays dominated warm unchanged and private-edit rebuilds even though Zeo's generated C units and the standard MSVC/Windows headers reached by them do not use dynamic include mechanisms.

## Decision

1. **Static closure proof during discovery (`zeo-msvc-context-v4`, updated to `zeo-dependency-closure-v7`)**:
   - Replace the unconditional `PreprocessorWitness` on `DependencyClosure` with `CompileProof`:
     - `Static { source: FileDependency, source_dir: PathIdentity }`: captured when the generated C unit and every header in its `/sourceDependencies` closure pass static analysis, and every reported dependency path is explained by the resolved `#include` directives (`accounted_targets.len() == selected_targets.len()`).
     - `Preprocessor(PreprocessorWitness)`: captured automatically via `cl.exe /P` for any unit whose source or included header cannot be statically proven.
   - Cache parsed static header analyses (`FileStaticAnalysis`), resolved `<...>` `INCLUDE` lookups, and file-existence probes across units in `compile_many_static`, and share a single deduplicated `snapshot_unique_paths` pass over the union of dependencies across all missed units.
2. **Sound lexical and preprocessor-taint rules**:
   - Require valid UTF-8 and detect trigraphs (`??...`) on raw UTF-8 bytes prior to Phase-2 `\<newline>` line splicing so spliced trigraph comments, strings, or `#` directives never bypass static analysis; reject `#include` parent-directory traversal (`..`), drive-relative `#include` paths, macro `#include` specifiers, unknown directives, non-literal `#line` arguments, direct `__TIMESTAMP__` / `__has_include` / `include_alias` (and `#include_next` / `__has_include_next` under MSVC static closures), non-string `_Pragma(...)`, or `_Pragma` strings mentioning `include_alias`.
   - Accept literal `#line <n> ["path"]` (which MSVC ignores for `#include "..."` directory resolution), `_Pragma("...")` without `include_alias`, literal `__pragma(...)` whose command identifier is not a macro parameter or `include_alias`, and inactive-branch `#include` directives whose targets were not opened; treat non-literal `_Pragma`/`__pragma` inside `#define` bodies as tainted macros that fall back to preprocessor replay whenever invoked directly or via token pasting.
   - Perform sound token-paste (`##` / `%:%:`) taint analysis across the closure: record each `#define` paste chain as an anchored pattern (`first_fixed`, `last_fixed`, and ordered non-overlapping `fixed_parts`, omitting parameter operands and ignoring variadic `, ##`). Seed taint separately for directive keywords (`__has_include`, `__has_include_next`, and MSVC `include_alias`), expression/pragma keywords (`__TIMESTAMP__`, `_Pragma`, and MSVC `__pragma`), and specialize direct calls to pure paste-only helpers (`#define H(a,b,c) a##b##c`) plus first-parameter-prefixed numeric-literal paste calls (`INT64_C(9223372036854775807)`, which always produce `pp-number`s rather than identifiers), then propagate taint to fixed point across both macro references and 2nd-order paste chains whose pattern can construct an already-tainted macro identifier (preserving safe standard library helpers such as Windows SDK `name##__`, glibc `__MATH_PRECNAME`, and Clang `__INTN_MAX`/`INT64_C` while catching nested identifier pasting like `CALL_C(AT)` -> `CAT`). Fallback to `/P` triggers whenever any tainted macro identifier appears in `#if`, `#elif`, `#pragma` arguments, top-level tokens, or `__pragma(...)`.
   - Record all `SearchResolution` precedence checks for active `<...>` and root-resolved `"..."` includes (even when the target's parent directory also appears in the closure directory set), record `present` and `absent` file witnesses (`NotFound` and `NotADirectory` treated as non-files while skipping conflicting directories in earlier search roots), and check `source_dir` identity.
3. **Batch validation and skip of empty publish validation**:
   - Validate all `Static` closures in `validate_batch` with deduplicated file hashing, cached `source_dir` identity checks, cached `SearchResolution` lookups, and cached `absent` metadata checks—returning early from `validate_closures` without spawning `cl.exe` when zero cached units carry `CompileProof::Preprocessor`.
   - Record separate timing counters (`static_dependency_captures`, `transcript_dependency_captures`, and `static_dependency_validations` alongside `dependency_validations`) so static reuse vs `/P` fallback remains directly observable under `--timings`.
   - Skip redundant `validate_closures(&[])` and `validate_context` calls during cache publication when zero objects or links were produced.

## Consequences

- Typical Zeo native builds incur zero `cl.exe /P` invocations on cache hits and only `/MP /Zs` + `/c` (no `/P`) on cache misses, eliminating `native_dependency_validation` from warm and single-file-edit rebuilds without sacrificing sound invalidation on file edits, directory junction retargets, or local shadow creation.
- Any unit touching non-UTF-8 headers, `__has_include`, `#pragma include_alias`, macro-computed includes, `..` relative includes, or tainted token-pasting automatically falls back to the exact `/P` transcript proof for that unit alone while neighboring static units stay fast.
- Schema versions bump cleanly (`zeo-msvc-context-v4`, `zeo-msvc-dependency-closure-v5`), preventing older caches from misinterpreting the proof format.
