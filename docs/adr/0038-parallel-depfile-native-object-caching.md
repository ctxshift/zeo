---
status: accepted
---

# Parallel native compilation and validated depfile object caching

Extend parallel native compilation and persistent object caching beyond Windows MSVC `cl.exe` to GCC, Clang, and `clang-cl`, while moving reusable driver-probing and bounded-parallelism primitives into `zeo-build`.

## Context

Previously, native object reuse was gated exclusively to Windows `cl.exe`, and `Toolchain::compile_many` only parallelized builds that met the single-directory `/MP` batching rules for `cl.exe`. Consequently:

- Linux, macOS, and Windows Clang/GCC builds compiled every generated C unit serially in a single loop and recompiled every unit on every build, even when only one private `.zeo` function changed.
- `[cpp].sources` and `cpp import` adapter compilations compiled dirty C++ translation units serially in the CLI driver.
- Toolchain discovery, search-root inspection, depfile resolution, and bounded worker execution lived ad hoc inside compiler internals rather than in `crates/zeo-build`.

## Decision

1. **Reusable primitives in `crates/zeo-build`**:
   - Add `zeo_build::parallel::{worker_count, try_map}` to execute bounded worker pools (capped at 8 workers, deterministic result ordering, lowest-index fail-fast errors, and panic propagation) across independent native compilation and probing steps.
   - Add `zeo_build::native::{DriverKind, DriverProbe, detect_driver_kind, parse_include_search_dirs, probe_depfile_driver, resolve_depfile_paths}` to identify supported compilers (`clang`, `clang-cl`, `gcc`) from `--version` output, locate auxiliary tools (`cc1`, `as` for GCC), extract ordered `#include <...>` search roots via `-E -Wp,-v` / `/clang:-Wp,-v`, and normalize Make depfiles emitted with `-MT zeo -MF`. Unknown compiler wrappers conservatively fail driver detection (`Ok(None)`) and run with native reuse disabled.

2. **Validated depfile toolchain contexts (`zeo-toolchain-context-v5`, closure schema bumped to `zeo-dependency-closure-v7`)**:
   - Bump closure context and artifact schemas to `zeo-toolchain-context-v5` and `zeo-dependency-closure-v7`, tagging contexts with `ToolchainDriver::Msvc` or `ToolchainDriver::Depfile(DriverKind)`.
   - Track compiler and helper binary digests, exact driver version strings, ordered system include roots, profile/target compile flags, and preprocessor search environment variables (`CPATH`, `C_INCLUDE_PATH`, `GCC_EXEC_PREFIX`, `COMPILER_PATH`, `SOURCE_DATE_EPOCH`, `INCLUDE`, `PATH`, `TMP`, `TEMP`, `TMPDIR`, `SystemRoot`, `SDKROOT`, `MACOSX_DEPLOYMENT_TARGET`).
   - Run pre-compile depfile discovery (`-M -MT zeo -MF` or `/clang:-M ...`) in parallel with `zeo_build::parallel::try_map`, snapshot unique dependency paths once across the batch, run production compilation (`-MD -MT zeo -MF` or `/clang:-MD ...`) in parallel, and verify post-compile depfiles against the pre-compile baseline.
   - Preserve sound local and system header invalidation via `CompileProof::Depfile`: statically scan the C source and every header in the closure—including headers under compiler include roots—using the same lexical and taint rules as MSVC (`CompileProof::Static`), specializing pure paste helpers, separating directive-only vs top-level taint, and allowing first-parameter-prefixed numeric-literal paste calls while falling back automatically to `-E` / `/P` preprocessor transcript witnesses (`CompileProof::Preprocessor`) when any file uses dynamic constructs such as `__has_include`, `__TIMESTAMP__`, trigraphs, or macro includes. Allow angle-bracket `#include_next <...>` and `__has_include_next(<...>)` inside include-root headers by recording suffix `SearchResolution`, `present`, and `absent` witnesses over the remaining search roots so standard GCC/Clang headers continue static capture without skipping system-header inspection, and record `SearchResolution` plus `absent` local/ancestor quoted candidates (treating `NotADirectory` and conflicting directories consistently with compilers) so new shadowing headers invalidate cached objects.
   - Replay the preprocessor transcript on macOS when a depfile names a framework or subframework header. The original include spelling determines precedence against ordinary include directories, and a framework lookup can resolve that spelling to a different path.
   - Keep `ToolchainContext::supports_link_cache` scoped to MSVC `cl.exe` (`ToolchainDriver::Msvc`) until linker dependency closure capture is implemented for GNU/LLD linkers; depfile toolchains reuse compiled C objects while conservatively relinking final images.

3. **Parallelize remaining driver and native compilation loops**:
   - Parallelize dirty `cpp import` adapter compiles, `[cpp].sources` compiles, unvalidated fallback compiles, mixed-directory MSVC compiles, and `native-sources` compiles across up to 8 workers, preserving deterministic link order and cache publication.

## Consequences

- Multi-module native builds on Linux, macOS, and Windows Clang/`clang-cl`/GCC compile dirty units in parallel and reuse unchanged native `.obj`/`.o` artifacts across separate compiler processes while invalidating soundly on C edits, header edits, local/system shadows, compiler changes, environment changes, and profile changes.
- Unknown custom `CC` wrappers build normally with native object reuse safely disabled.
- Final image linking on GCC/Clang/`clang-cl` still runs cleanly when objects hit; link-closure capture and fast/incremental linker selection remain separate work.
