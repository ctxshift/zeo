# VM iteration runtime follow-up

The frozen VM initially missed the provisional 5% runtime budget. This follow-up
changes the Windows optimized iteration link to pass `/OPT:REF` after
`/DEBUG:FULL`. MSVC [disables reference elimination by default when debug
information is requested](https://learn.microsoft.com/en-us/cpp/build/reference/debug-generate-debug-info?view=msvc-170).
The compiler's native link cache version changes with the link recipe. Runtime
checks remain on in both profiles. Linux flags are unchanged.

The VM engine and its caller are separate generated C units. The iteration and
shipping generated C files were byte-identical for all 301 units in the baseline.
Shipping uses `/GL` and `/LTCG`; iteration does not. The difference in this
experiment is therefore native optimization and linking. The baseline frozen VM
runtime medians were 0.164121 s iteration and 0.098214 s shipping in the
[five-sample report](reports/3e72811db4bc9e0398758a79b44d0df5eb5b691e5e24ae3a1f0d6525c01ab565.json).
Alternating those existing binaries later reproduced the large gap.

We also tried `/OPT:ICF` alongside `/OPT:REF`. It did not reduce the VM image
further than `/OPT:REF` alone: both produced a 400,384-byte iteration image,
down from 2,283,520 bytes. The folded and reference-only binaries had similar
VM runtime in an alternating diagnostic run. We kept `/OPT:REF` because
[Microsoft documents](https://learn.microsoft.com/en-us/cpp/build/reference/opt-optimizations?view=msvc-170)
that `/OPT:ICF` can make stack traces, breakpoints, and stepping confusing.
The final frozen VM cold link took 0.514 s in iteration versus 0.439 s in the
baseline; these are single measurements under different system load.

## Final frozen runtime

The final compiler SHA-256 is
`1f06bbbba8910a28ceaa3625c43dcdc63fc90727be7e233311b67d2d84cc55bb`.
All source files, runtime checks, seeds, rounds, variants, independent checksum
oracles, and workload weights are unchanged. Each row below uses 15 alternating
iteration/shipping pairs on Windows x64/MSVC. Every executable returned the
expected checksum. The paired runner records binary hashes, source tree hashes,
individual times, and execution order.

| Workload | Iteration median | Shipping median | Ratio | Paired samples |
| --- | ---: | ---: | ---: | --- |
| Parser | 1.199667 s | 1.171122 s | 1.024 | [raw](results/parser-ref-paired-windows.json) |
| Serializer | 0.342327 s | 0.380801 s | 0.899 | [raw](results/containers-ref-paired-windows.json) |
| Services | 0.363009 s | 0.379035 s | 0.958 | [raw](results/services-ref-paired-windows.json) |
| VM | 0.109838 s | 0.104812 s | 1.048 | [raw](results/vm-ref-paired-windows.json) |

All four ratios meet the provisional 1.05 ceiling in this run. The VM result
has little margin, and repeated short runs do vary with system load. The
individual five-sample build/runtime reports are archived for
[parser](reports/aecbf84440533ae2f0de7e5a691709dcdcf55faf8bc329c9249dc766dbad811b.json),
[serializer](reports/c3ebc98cec80b1a1380a4f246168f89bee7a0bfba82a54b279e03994a569a3d0.json),
[services](reports/9b04490a1fbda4a93b10c708dea0d7792924b16947152eeb79f9929a606bd786.json),
and [VM](reports/7318220d9c2fc5b2af33d97539805d991025c63f8735ac1995881def12025187.json).
The serializer report uses runtime variant 4, the frozen serialization case.

## Private edits

Each workload's private edit was independently primed, rebuilt with the final
compiler, and passed its executable oracle. One object was recompiled in each
case. The edit-to-build times are single samples, not paired latency estimates.
All still miss the separate two-second edit-to-launch goal. Linker time is a
small part of each result; native dependency validation and toolchain identity
are the larger cost.

| Workload | Edit to launch | Native link | Toolchain identity | Raw report |
| --- | ---: | ---: | ---: | --- |
| Parser | 13.939 s | 0.575 s | 11.914 s | [raw](reports/200f5383c817e0b0dc56dbdda8e7b8d560730256caac7a341a181c0ca5a5c2b3.json) |
| Serializer | 12.381 s | 0.491 s | 9.798 s | [raw](reports/12ada8ae17ba49f7720666a80245be06d1e683a04b01b480a1dad7e73e6b76c1.json) |
| Services | 29.037 s | 0.551 s | 25.988 s | [raw](reports/d788b51e23db87025cb4bb200598a6474ef2a8e8ea3eb5d26b3991031e188805.json) |
| VM | 15.593 s | 1.432 s | 11.849 s | [raw](reports/3d5c9673755b5a81177ebc735b67820f28396620bed4998ad255a581ed88d43e.json) |

The frozen VM and serializer private-edit metadata predate explicit `std.num`
imports and generate an invalid unqualified call. For these two edit runs only,
we copied the fixture and corrected the inserted call to `std.num.wrapping_add`.
The `.zeo` source trees stayed byte-identical to the frozen originals: VM tree
SHA-256 `0d8e3f9748ffc04c6677c7541e3bbebf0486e39dc37ae47af92a3799822bfeef`;
serializer tree SHA-256
`ed04f5fbc5da9ed7880f1f7ba2cf9a36607760101ef131b766ae685a120d66ca`.
The compiler and benchmark runner themselves are unchanged by that metadata
correction. The history index retains all four private-edit reports.
