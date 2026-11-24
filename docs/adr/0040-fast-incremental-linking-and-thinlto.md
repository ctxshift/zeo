---
status: accepted
---

# Fast incremental linking and ThinLTO for native builds

Add configurable fast linker selection (`lld-link`, `lld`, `mold`), MSVC incremental and `/LTCG:INCREMENTAL` link slots with verified PDB publication, and persistent ThinLTO caches for Clang and `clang-cl` while keeping compiled native objects reusable across linker-only flag changes.

## Context

`Toolchain::link` previously hardcoded `/INCREMENTAL:NO`, `/DEBUG:FULL`, and `/OPT:REF` on MSVC and invoked the default system linker on Unix, with no support for `lld-link`, `ld.lld`, `mold`, MSVC incremental linking, or cached ThinLTO. As native translation-unit counts grow, non-incremental linking adds avoidable edit-to-launch latency on Windows, and shipping-style LTO (`cl.exe /LTCG`) imposes multi-second link pauses on single-module edits. Meanwhile, switching linkers or toggling incremental linking should not invalidate already-compiled `.obj`/`.o` object caches.

## Decision

1. **Reusable linker probing and bitcode object validation in `zeo-build`**:
   - Add `zeo_build::native::{LinkerKind, ResolvedLinker, find_lld_link, probe_lld_link, probe_gnu_linker}` to discover `lld-link` near the compiler, on `PATH`, or under standard LLVM installs on Windows, and to probe `-fuse-ld=lld` / `-fuse-ld=mold` via `-Wl,--version`.
   - Extend `zeo_build::link_input::validate_and_hash` to recognize LLVM bitcode magic (`BC\xc0\xde` and bitcode wrapper `[0xde, 0xc0, 0x17, 0x0b]`) alongside ELF and COFF objects.

2. **Decoupled profile and CLI controls (`linker`, `lto`, `incremental-link`)**:
   - Replace boolean `Profile.lto` with `LtoMode::{Off, Thin, Auto}` (`iteration` supports `off` or `thin`; `shipping` supports `off`, `thin`, or `auto`; `debug` requires `off`).
   - Add `LinkerPreference::{Auto, System, Lld, Mold}` and `incremental_link: bool` on `Profile` (`shipping` rejects `incremental-link = true`), configurable in `[profiles.*]` manifests and via `--linker`, `--lto`, and `--incremental-link` on the CLI.
   - Add `Profile::compile_key()` (excluding `linker` and `incremental_link`) for `NativeObjectIdentity` and `native-objects` keys, and separate `compile_refs` from `link_refs` in `ToolchainContext` (`zeo-toolchain-context-v7`, `zeo-native-link-v8`, including `CXX` in tracked depfile env vars). Changing only `linker` or `incremental_link` updates `NativeLinkIdentity` without recompiling objects.

3. **Probed driver resolution, static-library portability, and C++ linker matching**:
   - Probe compiler driver identities (`probe_driver_kind`) by running `--version` rather than relying on executable filename stems (keeping stem fallback only when probing fails for an unresolvable path).
   - `cl.exe` (`System` on `Auto`; explicit `--linker lld` invokes `lld-link.exe` directly when LTO is off, and rejects `/GL` + `lld-link` or `mold`).
   - `clang-cl` (auto-prefers `lld-link` when found, requires `lld-link` whenever `effective_lto` is enabled, and passes `-flto` rather than MSVC `/GL` for `LtoMode::Auto` in `--profile shipping`).
   - Clang (auto-prefers `lld` for `--lto thin`, or `mold` -> `lld` -> `system` otherwise).
   - GCC (keeps `System` GNU `ld` on `Auto` for plugin compatibility with GCC GIMPLE LTO archives, passes `-ffat-lto-objects` on GCC static libraries built with LTO, and supports explicit `--linker lld` / `--linker mold` when LTO is off).
   - Clamp `effective_lto()` to `LtoMode::Off` when building `ArtifactKind::StaticLibrary` with Clang or `clang-cl` so published archives contain native machine-code objects linkable without LTO by non-LTO consumers, and resolve archivers across mixed installations (`lib.exe`/`llvm-lib.exe` for MSVC mode; `AR`/`ar`/`llvm-ar` for GNU/Clang).
   - When linking non-MSVC C++ interop targets (`cpp_linker`), resolve `CXX` or the sibling C++ driver matching the probed C compiler (`clang++` / `g++`), verify driver agreement when LTO is enabled, and validate `-fuse-ld=` support against that C++ driver.

4. **Persistent incremental link slots, verified PDBs, and ThinLTO caches**:
   - Disable `ToolchainContext::supports_link_cache` whenever `lld-link`, `incremental-link`, or `lto = thin` is active (since `/LINKREPROFULLPATHRSP:` / `/VERBOSE:LIB` only apply to full `link.exe` links).
   - Run `cl.exe /INCREMENTAL` (omitting `/OPT:REF`) and `cl.exe /LTCG:INCREMENTAL` (`--lto thin`) inside a persistent slot directory `.zeo-cache/incremental-links/<slot-key>/` keyed without object digests, staging Zeo units (`objs/zeo_<hash>.obj`) and cached native-source objects (`objs/native_<idx>.obj`) only when their SHA-256 digest changes so unchanged `.obj` files preserve their paths and timestamps across edits, alongside a slot-stable PDB path `.zeo-cache/links/slot-<slot-key>.pdb` (preserving `.ilk`/`.iobj`/`.ipdb`/`.pdb` across builds); remove the slot directory if linking fails, preserving the prior final output atomically.
   - Copy and validate non-cached MSVC PDBs (verifying `Microsoft C/C++ MSF 7.00` headers and SHA-256 integrity sidecars) into `.zeo-cache/links/slot-<slot-key>.pdb` (incremental slots) or `.zeo-cache/links/<base-link-key>.pdb` (full links) before publication.
   - Pass `/lldltocache:<cache>/thinlto` (`clang-cl`), `-Wl,/lldltocache:<cache>/thinlto` (`clang.exe` + `lld` on Windows), `-Wl,-cache_path_lto,<cache>/thinlto` (`clang` + `lld` on macOS), or `-Wl,--thinlto-cache-dir=<cache>/thinlto` (`clang` + `lld` on Linux) when `lto = thin` and `lld` are selected.

## Measured Link-Time Observations (120-Module Synthetic Fixture)

Measured in release mode on a 120-module private-edit fixture (`m0` private body change under `--profile iteration`, 3 samples per mode, median `native_link` and `total_seconds` from `--timings`):

| Host & Toolchain Mode | Cold Link (s) | Warm Private-Edit `native_link` Median (s) | Warm `total_seconds` Median (s) |
| --- | --- | --- | --- |
| Windows `cl.exe` + `link.exe /INCREMENTAL:NO` (`--linker system`) | 0.3046 | 0.3041 | 0.9757 |
| Windows `cl.exe` + `lld-link.exe` (`--linker lld`) | 0.1550 | 0.1449 | 0.8094 |
| Windows `cl.exe` + `link.exe /INCREMENTAL` (`--incremental-link`) | 0.2323 | 0.1944 | 0.7900 |
| Windows `clang-cl` + `-flto=thin` + `lld-link /lldltocache` | 0.3601 | 0.2169 | 0.8427 |
| Windows `cl.exe /GL` + `/LTCG:INCREMENTAL` (`--lto thin`) | 6.3881 | 4.9365 | 5.4702 |
| Linux (WSL2) `gcc` + `ld` (`--linker system`) | 0.2210 | 0.2214 | 0.4241 |
| Linux (WSL2) `gcc` + `ld.lld` (`--linker lld`) | 0.2670 | 0.2730 | 0.6956 |
| Linux (WSL2) `clang` + `ld` (`--linker system`) | 0.2516 | 0.2319 | 0.8234 |
| Linux (WSL2) `clang` + `ld.lld` (`--linker lld`) | 0.2852 | 0.2752 | 1.0857 |
| Linux (WSL2) `clang` + `-flto=thin` + `ld.lld --thinlto-cache-dir` | 0.5645 | 0.5121 | 1.3870 |

## Consequences

- On Windows MSVC 120-unit private-edit iteration builds, `lld-link` cuts `native_link` latency from 0.3041 s to 0.1449 s (~2.1x faster link), `link.exe /INCREMENTAL` reduces it to 0.1944 s while reusing incremental `.ilk`/`.pdb` state atomically, and `clang-cl` ThinLTO links in 0.2169 s (~22x faster than `cl.exe /LTCG:INCREMENTAL` at 4.9365 s).
- On Linux at 120 small objects, GNU `ld` already links in ~0.22 s without subprocess overhead benefits from `ld.lld`, whereas `clang` ThinLTO enables cross-unit optimization with warm cache reuse.
- Cross-unit inlining in iteration without LTO and full frozen corpus re-benchmarking remain tracked under subsequent work.
