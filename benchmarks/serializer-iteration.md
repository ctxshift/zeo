# Serializer iteration follow-up

The checked serializer previously sent narrow integer operations through the
general checked arithmetic and 128-bit conversion helpers. Generated C now uses
unsigned, width-masked arithmetic for explicit wrapping add/subtract/multiply
and a direct nonnegative check for equal-width signed-to-unsigned assertions.
The general conversion helper also has a narrow-integer path. These preserve
the existing overflow and conversion failure behavior. On MSVC, iteration
enables `/Ob3` only when the checked program contains specialization or
threaded units;
the native compile recipe includes this flag, so older objects cannot satisfy
the new cache identity. Shipping retains its LTO setting.

All results below use the unchanged generated fixtures, runtime checks, native
helpers, seeds, and Python checksum oracles. Runtime medians have five samples
on Windows x64/MSVC except for the 15-pair alternating services confirmation.
The
[frozen corpus](corpus.json) has 80 container modules with 16 fields and 1,000
rounds; the small fixture has two modules with four fields and 100,000 rounds.
The occupied-slot verification still checks current and previous records in
their distinct positions before timing.

| Serializer fixture | Iteration | Shipping | Ratio |
| --- | ---: | ---: | ---: |
| Small, before this change ([raw](reports/74b2d34239fb2fa35a7b874a7b36b1561d75ef3f36410e980cfb97cb537e060b.json)) | 0.070626 s | 0.050861 s | 1.389 |
| Small, final ([raw](reports/7d2fc9ff299d50203009df17accdf52ddd78646fcd681feec311b4b9309d0a45.json)) | 0.012040 s | 0.007583 s | 1.588 |
| Frozen, earlier compiler ([raw](reports/9186c0747f3caf34a5a708c9258a2c3ac9830af429f88809be6ba5da60ad4008.json)) | 0.945534 s | 0.798103 s | 1.185 |
| Frozen, final ([raw](reports/e5d6672dcdfcf01b09d00c8253d49c61f6fb9800d1ceb63a6bfbb5af97bfef04.json)) | 0.296766 s | 0.308425 s | 0.962 |

The small before/after runs use the same fixture and harness but different
compiler binaries. The older frozen result also predates other compiler
changes, so its delta does not isolate this change. The final frozen serializer
meets the provisional 5% runtime budget; the small diagnostic fixture still
does not. Its absolute iteration time fell, while its iteration/shipping ratio
rose.

The other frozen workloads were measured separately with the final numeric
paths. The private-edit column is a single independently primed iteration
sample from edit to executable launch; each run passed its executable oracle.
These snapshots are not paired before/after edit-latency estimates.

| Workload | Iteration runtime | Shipping runtime | Ratio | Private edit to launch |
| --- | ---: | ---: | ---: | ---: |
| [Parser](reports/bed25d5619b33b4b69165d84f35efb1ec934c126627564a791ad88938738306b.json) | 0.795336 s | 0.781750 s | 1.017 | [6.176 s](reports/f8d2cc1a25154ad027684e34608e03286ce7a37b52b128d6f636731d09d37ad9.json) |
| [Containers](reports/e5d6672dcdfcf01b09d00c8253d49c61f6fb9800d1ceb63a6bfbb5af97bfef04.json) | 0.296766 s | 0.308425 s | 0.962 | [11.653 s](reports/a46387f5b9cf007ca25ef09ecbb5339cb382b3eb3ea244a1d1858189ca1c63c7.json) |
| [Services](reports/264d6f6e0aedb539e6894b7e49f1a9a1a3ef9085c334ae25a4065b7be30b54ec.json) | 0.344422 s | 0.339750 s | 1.014 | [19.742 s](reports/d5762e4b153b8ac5247c5418482187c0d2e208dcac6d201614d707cddb538035.json) |
| [VM](reports/25b7be1080aee318401eb5de63a831567f99b374e5a7b4ba1b16f0253484fdfc.json) | 0.159435 s | 0.124923 s | 1.276 | [8.697 s](reports/a4e038f8d3daef7dfde3861e8d50367ce9b383f16b0b3f3feb05560d1c298b39.json) |

The five-sample services run, which executed one profile at a time, measured
0.398749 s iteration and 0.342939 s shipping ([raw](reports/ce5a2f58f14f03f86e06ef48d2dd80d0cd34b100f4550fb7847ce30331aa8d58.json)).
Its iteration samples fell from 0.401 s to 0.302 s during the run. Fifteen
alternating profile pairs on the same binaries gave the services row above;
this sensitivity limits confidence in a five-sample ratio for that workload.

VM still misses the 5% runtime target. Its two absolute runtimes improved
against the earlier frozen report, but its ratio widened. Applying
`/Ob3` to every iteration build made the VM ratio worse, so the final flag is
restricted to programs with specializations or threaded units. One container private edit
compiled one native object and reused 480; all four private-edit samples
compiled one object. These short measurements do not establish statistical
confidence.
