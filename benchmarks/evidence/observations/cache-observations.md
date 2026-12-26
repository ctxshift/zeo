# Avoiding unchanged cache metadata writes

Measured on the Windows/MSVC reference workstation on September 16, 2026.
The [report](../named-reports/cache-observations-windows.json) compares the unchanged frozen
257-file parser workload before and after skipping publication of identical
observation maps. Source contents, workload parameters, runtime checks and the
two-second private-edit target are unchanged. Every sample starts from a copy of
its compiler's baseline cache and launches a fresh compiler process.

| Iteration case | Before median / maximum | After median / maximum |
| --- | ---: | ---: |
| Unchanged | 4.514 / 5.804 s | 2.533 / 3.455 s |
| Private edit | 7.619 / 7.659 s | 2.880 / 3.081 s |

Each row has three samples. The private-edit median fell by about 62%, but every
sample still exceeds the target. This focused experiment establishes neither
full-corpus acceptance nor a statistical confidence bound. The initial full run
completed the parser before the container debug build hit the unchanged
120-second timeout; it was stopped to address serial native compilation.

Previously, each build atomically rewrote and synchronously flushed observation
records even when their complete maps were unchanged. The cache now compares
the old and new maps and keeps identical records. Changed records retain atomic
publication; toolchain content scans, object integrity checks, cache keys and
link validation are unchanged. A restart regression checks that unchanged
observations retain their timestamps while existing edit, corruption and cache
relocation checks continue to pass.

The follow-up measured iteration builds only; its runtime sample count is zero.
The report retains this method, compiler hashes, baseline and follow-up raw
records, phase timings, source hashes, and environment notes. It must not be
interpreted as a new iteration-versus-shipping runtime comparison.
