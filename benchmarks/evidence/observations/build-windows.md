# Initial build-runner evidence

Measured on 2026-09-16 UTC using the release Rust bootstrap on the reference
Windows workstation. [Raw report](../named-reports/build-windows.json) includes hardware, disks,
power plan, compiler hash/version, source hashes, commands, phases and artifacts.
One sample per case/profile verifies infrastructure; these are not confidence
intervals or aggregate corpus acceptance results. Checks remain on throughout.

| Profile | Cold cache | Unchanged | Private edit | Signature edit |
| --- | ---: | ---: | ---: | ---: |
| Debug | 6.200 s | 5.342 s | 5.648 s | 5.881 s |
| Iteration | 5.791 s | 5.259 s | 5.629 s | 5.815 s |
| Shipping | 5.639 s | 5.238 s | 5.851 s | 6.436 s |

All 12 builds and output oracles passed. Times include restarted compilation,
required linking/publication and executable process creation. Each warm case
uses an independent priming build excluded from the timed sample.

Iteration private edit rebuilt one object, reused its caller's object, and
relinked. Unchanged iteration reused both objects and the final image. Signature
editing rebuilt both objects and relinked. The persistent reuse behavior works,
but the private-edit sample exceeds the provisional two-second target even at
this tiny scale.

The private-edit phase breakdown is 5.103 s toolchain identity, 0.030 s checking,
0.100 s native compilation, and 0.164 s linking. Identity validation dominates
because native toolchain contents are verified before and after the build.
Reducing that cost needs a correctness-preserving design; this measurement does
not justify replacing content validation with unchecked timestamp assumptions.
