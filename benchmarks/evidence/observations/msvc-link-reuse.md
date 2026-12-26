# Standalone MSVC link reuse trial

Measured on 2026-09-23 in an external test package with the debug Rust reference,
the `iteration` profile, and an already populated `build/.zeo-cache`. Compiler
build time and the one-time `zeo env powershell` setup were excluded. Each sample
used a fresh Zeo process and the same `zeo build package.toml -o build/app.exe
--target app --profile iteration --explain` command. Wall time includes process
startup, checking, cache validation, and final output publication.

| Link behavior | Three unchanged runs | Median |
| --- | --- | ---: |
| Before: linked every time | 0.468, 0.440, 0.454 s | 0.454 s |
| After: reused executable and PDB | 0.324, 0.343, 0.335 s | 0.335 s |

The 0.119 s median improvement reflects this small package and machine. MSVC's
`/LINKREPROFULLPATHRSP` omitted implicit libraries in this trial. Zeo combined it with
`/VERBOSE:LIB` search paths and validates the selected libraries and search
precedence before reusing an image. If the report is incomplete, image reuse
remains disabled. Tests cover an unchanged image, changed explicit object, changed
implicit library, and newly shadowing library.
