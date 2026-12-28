# Optimized Windows compiler self-build

The Windows x64 run used the
[traced edit cycle](../../docs/compiler-builds.md#trace-the-clean-unchanged-and-private-edit-cycle)
on archived compiler and runtime sources at
`520ffa9a5e1ae1281c568a33a3f0be649032a385`. The seed and rebuilt images used
the optimized iteration profile, runtime checks enabled, strict floating-point
mode and the system linker. The build used the locked Core 0.2.7 and Std 0.2.11
packages from a staged offline snapshot.

The clean and unchanged samples used the archive as-is. The private sample
changed only the private `MANIFEST_PARSER` text constant. Its type and the
public declarations stayed the same. Each output reported the expected version,
parser and language surface and built a probe that returned 42. The guide's
JSON response independently confirmed the language surface.

The standalone check used `--explain` and a dedicated definition cache.
The separate build included its own frontend work and used `--timings --explain`
with detailed tracing and compiler progress and resource sampling disabled.
These are process wall times with the indicated diagnostics enabled, with one
sample per state. The build trace partitions driver wall time into exclusive
phases. Tool CPU and the elapsed intervals of individual compiles can overlap
each other and the driver phases. Ordinary build latency and run-to-run
variation are unmeasured.

Both Zeo caches started absent. The harness configured an isolated path for
the toolchain cache. The native cache used its
default limits of 512 MiB and 32,768 entries. The operating system file cache
was uncontrolled. Tool probing, package staging, edit writes and executable
oracles were outside the measured subprocesses.

The clean check finished successfully before the original harness rejected its
visit count. It recorded 46 eligible definitions and 92 checks in each of the
production and test views. Eligibility counts candidates when the checker
inventories definitions. Expansion and declaration checking both count their
visits. The corrected harness continued with the original clean-check result
and cache after verifying the same inputs and toolchain environment. The
private diagnostic also verified the preceding image and cache contents
before building the edit. These handoffs involved file reads outside the
timed processes. Each measured check and build was invoked once.

## Run identity

The run began at 23:10 UTC on December 27, 2026, on Windows x64 build 26300
with NTFS, the Balanced power plan, and a Core i7-11700K at 3.60 GHz. The host
had eight cores, 16 logical CPUs and 31.8 GiB of visible memory. No other build
or benchmark was scheduled during the measurements.

The native tools were `cl.exe` 19.52.37029 and `link.exe` 14.52.37029.0, with
MSVC tools 14.52.37025 and Windows SDK 10.0.26100.0. The harness ran on Node
25.6.1 with Git for Windows 2.46.0 and bsdtar 3.8.8. The local report retains
the tool binary hashes, native environment fingerprint and individual input
hashes. The compiler default is up to four native compile workers on this host.
The harness cleared inherited job overrides.

| Input | SHA-256 |
| --- | --- |
| Same-revision optimized seed | `533c24c2a77c1c1d3728c54aa9ddc4e35746389cb42e0f4c0f6aa783331da13f` |
| Source archive shared by preparation and qualification | `4315f570134972b09b079d2ecbb13de8f5a2967d017f771ceb96be7ae5eb918f` |
| Source file inventory | `427c53ed42bcf816b7fcf97e3647807e98792a20a8de79eb81bea2ca44a1d933` |
| Staged package file inventory | `a20a25800da4ef82d6dd6b006f8bbe3195b806cd7d4742b2fe8206112b61d308` |
| Locked package graph | `5d1b8dd6e9257b37d2d6af559de18b3730686a8f6054e0d9456b32a038aa53ba` |

One-time seed preparation used an older optimized, checked Windows image with
verified SHA-256
`f8d26d884725ce5eda662ba609874c34238ad4c5a498b6cad80d64c229ae4be1`.
That traced preparation build took 1,222.64 s, outside the qualification
measurements. The resulting compiler reported Zeo `0.3.5`, manifest parser
`e466d3ef5bc2` and language surface `44489804cf04`. A bounded fixture using
that exact seed verified independent check and build caches, traced compile
and link counts, and the private edit against a clean executable oracle.

## Standalone checks

| Scenario | Check wall | Prior definition cache | Production hits / check visits | Test hits / check visits |
| --- | ---: | --- | ---: | ---: |
| Clean | 214.37 s | Missing | 0 / 92 | 0 / 92 |
| Unchanged | 191.66 s | Loaded | 76 / 16 | 76 / 16 |
| Private constant edit | 190.74 s | Incompatible | 0 / 92 | 0 / 92 |

Each view had 46 eligible definitions. The production and test views had 4,658
and 4,698 ineligible definitions, respectively. Checker time on the unchanged
view was 92.29 s for production and 92.18 s for tests. The definition cache
includes top-level constant text in its environment key, so the private edit
invalidated both views. This is separate from the build's native object reuse.

## Build qualification

The unchanged build failed the link reuse and image equality gates. It reused
the checked manifest, all 1,708 generated objects and all 17 native source
objects, and launched zero C compiles. It still invoked the system linker and
published a different image. That image passed the build identity, guide and
executable probe. The private edit used its actual output and cache as the
starting state, with the overall qualification kept failed.

| Scenario | Build wall | Preprocessor invocations | Native compile invocations | Link invocations | Native object hits | Peak compiles in flight |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Clean | 717.25 s | 106 | 1,725 | 1 | 0 | 4 |
| Unchanged | 210.51 s | 106 | 0 | 1 | 1,725 | 0 |
| Private constant edit | 386.66 s | 106 | 1 | 1 | 1,724 | 1 |

The traced invocation counts separate the 1,708 generated C compiles and 17
native source compiles in the clean build. The unchanged build validated all
237 source files, reused all 1,708 generated C units, and read 65,855,503 bytes
of generated objects for integrity checks. The private edit rechecked 5,080
semantic units, reused 1,707 generated objects and 17 native source objects,
and compiled one changed object. Its semantic invalidation still allowed
unit-level native reuse. The isolated toolchain cache stayed absent across all
three builds.

| Image | SHA-256 |
| --- | --- |
| Clean, parser `e466d3ef5bc2` | `6fa7dc3cc06f3c74e9189359ddc00997b6230f85b5513d9da73628b298ba7db9` |
| Unchanged, parser `e466d3ef5bc2` | `681f1f57de90a220de2848bd7d5ea161c365c41a677a4a12d48e4f893aef23e0` |
| Private constant edit, parser `92416aac1458` | `d968ef1a3e8bb98049510e941426d1cdafb191523b7d477751a34d1c9d30184f` |

## Remaining Windows costs

| Exclusive driver phase | Clean | Unchanged | Private constant edit |
| --- | ---: | ---: | ---: |
| Native compile waits and collection | 303.34 s | 0 s | 0.09 s |
| Preprocessing | 154.26 s | 156.44 s | 156.78 s |
| Semantic checking | 110.08 s | 0 s | 100.94 s |
| C emission | 55.86 s | 0 s | 56.28 s |
| Cache lookup, validation and publication | 37.27 s | 29.48 s | 41.20 s |
| System link | 2.72 s | 2.75 s | 2.73 s |

Native compile waits dominated the clean build. The 1,725 compiler children
accumulated 671.50 CPU seconds across overlapping jobs. The longest recorded
group included `checker/intrinsics.zeo`, with 97.33 child CPU seconds in a
63.70-second interval from launch to collection. Its three peers in that
group had similar recorded intervals and far less CPU work.

Preprocessing was the largest phase on the unchanged and private builds.
The unchanged build spent a further 29.18 s in cache validation. The private
edit's next largest phases were semantic checking and C emission. The C
emission trace counts stage writes, including writes subsequently replaced
from cache. The build reported one newly retained C unit and 1,707 reused
units after the edit. For standalone checks, the production and test checking
phases remained the largest costs even with a loaded definition cache.

## Link reuse failure

The unchanged linker reported a miss under its generic input or cached-image
diagnostic. Its retained cache contained one link key with an image and PDB
and lacked the implicit-library list and metadata required for reuse.
Neither build reported cache evictions. The compiler writes the image and
PDB before recording implicit libraries and publishing link metadata.
The clean link record was unavailable separately after the unchanged build.

The clean and unchanged logs listed all 1,708 generated object labels in the
same order. The separate output probe used `--no-cache` and its own output
and toolchain cache paths. It left the measured image digest unchanged.

A link-only diagnostic verified all 1,725 retained object hashes and their
68,304,012 bytes. It linked the same objects with the pinned MSVC linker and
a relative snapshot of the locked Windows libuv archive. The 10,266-byte
transcript decoded as UTF-8, ended in a newline, and had three complete search
sections. The implicit-library parser rejects the first
`Searching library-0-libuv.lib:` entry because it requires an absolute
path. The driver had supplied the name of an explicitly staged library. The
resulting capture error prevents publishing the library list and link
metadata after the image and PDB have been written.

A one-object executable calling `uv_version` reproduced the publication
failure with the same locked archive passed as `--link-input`. Its clean and
unchanged builds produced the same link key, each left only the image and PDB
for that key, and the unchanged build reused its object and relinked.

A separate one-object control first reused an intact link record. Moving
the disposable cache's metadata and library list aside forced a relink with
the object still reused. The relink changed the image hash, the CodeView
identity, and the `.rdata` digest. The `.text` digest stayed the same. This
control distinguishes the trigger for relinking from the possible byte
effects of running the linker again.

## MSVC link reuse follow-up

A separate Windows diagnostic verified the staged-library link-cache repair
at revision `7e2874bcf5962adcf5c90f058c24836af434bfac`. The original
qualification above retains its failed unchanged gate and its measured
private-edit costs. The follow-up used the same host, MSVC binaries, SDK
version, locked packages, optimized iteration profile, runtime checks,
strict float mode and system linker. The harness cleared job overrides and
observed a peak of four concurrent C compiles in the bootstrap.

The first repair candidate compiled all 1,725 objects after moving the
copied cache to a new workspace. The MSVC object identity includes
`TMP` and `TEMP`. A one-object control changed only those paths, got a new
object key, then restored the paths and recovered the original object and
link hits. The final repair bootstrap kept the previous workspace, temp
paths and cache, verified all 1,725 prior object records and replaced the
two changed driver files from the revised source archive. It used the
pinned seed above and took 562.53 s, with 1,661 object hits, 64 C compiles
and one link.

The two retained codegen indexes covered the same 1,708 units. The hashes
changed for 67 emitted C files. Exactly three changed only in `#line`
directives and retained their native object hits. The 64 misses covered 42
modules and 22 specializations with changes beyond those directives. All
byte-unchanged C units and all 17 native source objects hit. The semantic
necessity of the generated changes outside the edited modules remains
unmeasured.

The largest exclusive bootstrap phases were C compile waits and collection
(175.22 s), preprocessing (161.26 s), semantic checking (96.51 s) and C
emission (51.66 s). Cache validation took 20.48 s, cache publication took
20.47 s and linking took 2.94 s. The 273.22 child CPU seconds for native
compilation accumulated across overlapping jobs.

The resulting compiler reported Zeo `0.3.5`, manifest parser
`e466d3ef5bc2` and language surface `44489804cf04`. Its SHA-256 was
`1ba5975452699a60b453ee520dcb5b5bd00c705687dd61e4776de5ee1a071f70`.
The source archive SHA-256 was
`9d57373bbb34e46870bc72379b7019f7889dedab7ffc98c4221cfd174bdceef4`.
The candidate passed the full Windows native-cache suite, including the
staged-library publication controls, and all five self-hosted precommit
cases before rebuilding itself.

| Diagnostic build | Wall | Exclusive semantic check | Preprocessor invocations | C compiles | System links | Object hits | Link hits |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Prime | 374.46 s | 101.74 s | 106 | 0 | 1 | 1,725 | 0 |
| Unchanged | 197.66 s | 0 s | 106 | 0 | 0 | 1,725 | 1 |

The prime rechecked under the new compiler identity and published the link
metadata, implicit library list, cached image and PDB. The unchanged build
reused the checked manifest, generated C, objects and link. It preserved all
four link record files and left the executable in place. Both outputs had
SHA-256 `46abe69a53be6d3cb2d2d7d20636c41fad72880ac8f2372d5e9a0c25b0a3f569`
and passed build identity, the guide check and a newly compiled exit-42
probe. The harness checked the source, package and tool identities across
the pair.

Preprocessing remained the largest unchanged phase at 154.28 s of exclusive
wall time. Cache validation took 24.07 s. Integrity checks read 65,989,317
bytes of generated object content. The follow-up used a single
traced prime and unchanged pair with resource sampling off. Its wall times
describe this diagnostic run. Raw evidence is retained in
`artifacts/zeo-786/candidate-7e2874bc/receipt.json` and the accompanying
logs, with the per-unit C comparison in
`artifacts/zeo-786/lifetime-bootstrap-attribution.json`.

## Comparison coverage

Matching runs on Linux x64, WSL2 ext4 and macOS arm64 remain unmeasured for this
source revision, seed profile, cache sequence and diagnostic configuration. Earlier
[self-build measurements](self-build-baseline.md) and the native job and FMA
fixture results cover different sources, profiles or workloads. This run
supports a ranking of costs on its Windows host without a cross-platform
latency ratio.
