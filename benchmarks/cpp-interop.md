# Direct C++ import measurements

Run from an idle host with a release compiler and a configured native toolchain:

```sh
mise run bench -- --cpp-interop --output build/cpp-interop-run --samples 3 --calls 100000000 --notes "Describe load, power, and storage"
```

The task runs `benchmarks/cpp_interop.ts` with Node 25. New reports use the operating system's process peak RSS where available.
Set `LIBCLANG_PATH` first if the dynamic library is not discoverable. Each
sample uses a new package and Zeo cache. The generated variant selects an
inline `demo::next(int)` from a C++ header. The handwritten variant calls an
`extern "C" next(int)` function that invokes the same header implementation.
Both build in the shipping profile, make 100 million calls, and compare an
interposed C++ `operator new` counter before and after the loop. The counter
stays unchanged in all runs. Each runtime value is the median of five process
launches. Samples alternate which variant runs first.

Results from 2026-09-27, three samples per variant, medians in seconds:

| Host and variant | Cold build | Unchanged build | Zeo body edit | 100M calls | Invalid selection check |
| --- | ---: | ---: | ---: | ---: | ---: |
| Windows, generated | 0.785 | 0.524 | 0.547 | 0.082 | 0.022 |
| Windows, handwritten | 0.571 | 0.435 | 0.471 | 0.092 | — |
| WSL, generated | 1.193 | 0.833 | 0.855 | 0.085 | 0.034 |
| WSL, handwritten | 0.841 | 0.712 | 0.753 | 0.094 | — |

The generated path adds roughly 0.21 seconds to a cold Windows build and
0.35 seconds to a cold WSL build in this small fixture. On a Zeo-only edit,
the imported declaration, generated adapter object, and package C++ source
object were all reused in every generated sample. No C++ object was compiled
on those edits. The remaining edit-time gap includes cache validation and
link work; it is not a C++ compiler launch. The 100M-call process times differ
by about 9–10 ms in favor of generated adapters here, but five launches per
sample do not establish a reliable per-call speed advantage. Both paths
perform zero measured C++ `operator new` calls inside the loop. This is one
scalar `noexcept` function, so it does not characterize classes, exceptions,
or large foreign libraries.

Peak sampled Zeo RSS during cold builds was about 19.6 MiB generated versus
8.6 MiB handwritten on Windows, and 74.5 MiB versus 7.0 MiB under WSL. These
are approximate 5 ms samples. Warm builds no longer load libclang and had
similar memory use. Windows used MSVC 19.44.35222 and LLVM libclang from
`C:\Program Files\LLVM\bin`; WSL used Ubuntu GCC 11.4 and libclang 14. WSL
ran from the NTFS-mounted checkout, so host times should not be compared as
native Windows versus native Linux results. The measurements used compiler
revision `9c4cc5103aa3dd1eeab95582dd790af353388d30`; the release binary
hashes, source hashes, commands, counters, phase timings, RSS samples, and
per-run results are in [Windows raw data](reports/cpp-interop-20260927-windows.json)
and [WSL raw data](reports/cpp-interop-20260927-wsl.json).

The separate WSL `node scripts/dev.ts test tsan` gate instruments Rust code
while concurrent imports and cache reuse run. It passes, including the
multi-process package object cache fixture. It cannot prove absence of all
races or inspect uninstrumented libclang internals.
