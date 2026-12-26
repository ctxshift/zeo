# Direct C++ import benchmark

Run from an idle host with a release compiler and a configured native toolchain:

```sh
mise run bench -- --cpp-interop --output build/cpp-interop-run --samples 3 --calls 100000000 --notes "Describe load, power, and storage"
```

Set `LIBCLANG_PATH` when the dynamic library is outside the default search
paths. Each sample uses a new package and Zeo cache. The generated variant selects an
inline `demo::next(int)` from a C++ header. The handwritten variant calls an
`extern "C" next(int)` function that invokes the same header implementation.
Both use the shipping profile and time three compiler processes per sample:
cold, unchanged with that cache, and a Zeo-only body edit with that cache.
The edit must reuse the C++ objects. The generated arm also requires rejection
of an invalid header selection. Its diagnostic timing is separate from the
builds.

Each runtime value is the median of five process wall times, including launch.
The executable must finish the requested call count and the interposed C++
`operator new` counter must stay unchanged inside the loop. The example requests
100 million calls, while the default is 20 million. Samples alternate which
variant runs first. Reports use OS peak working set or peak RSS where available.
This scalar `noexcept` workload measures the complete paths, including startup
and adapters. It gives no isolated per-call estimate or coverage for classes,
exceptions or larger foreign libraries.

See the [historical measurements](../evidence/observations/cpp-interop.md).
