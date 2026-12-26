# Matched cross-language build baseline

See the [current benchmark procedure](../../docs/build-equivalence.md).

The [earlier Windows report](../named-reports/build-equivalence-windows.json) and the
November [Windows](../named-reports/build-equivalence-windows-zeo396.json) and
[Linux](../named-reports/build-equivalence-linux-zeo396.json) reports compare compiler
latency on a generated build graph rather than reusing the runtime-equivalence VM.
All 36 measured builds and executable oracles passed. These three-sample results
are observations of this workstation, not confidence claims or general language
rankings.

## Windows and Linux results (2026-11-24)

Re-running the matched 129-node graph (compiler rev `2237dc3`,
`harness_sha256` `e5b66d044a4ebcf6015f4ffb02e8690a8e8ce87538bbbdaae7db16c377f7ad44`,
`36/36` scenarios ok on both hosts) cuts Zeo Windows incremental latency by
more than an order of magnitude compared with the September 17 baseline
(`0.249s` unchanged, `0.837s` private-body, `0.923s` public-signature), putting
Zeo faster than `rustc` (`cargo check`) on unchanged, private-body, and
public-signature edits on Windows while trailing Go on edits. On Linux (WSL2
ext4), Zeo hits `0.179s` / `0.306s` / `0.329s` (and `1.791s` cold, faster than
Go's `2.879s` cold build).

Wall-clock compiler command seconds, shown as minimum / median / maximum:

### Windows (`results/build-equivalence-windows-zeo396.json`)

| Scenario | Zeo (`zeoc` iteration) | Rust (`cargo check`) | Go (`go build`) |
| --- | --- | --- | --- |
| Cold build | `5.485 / 5.498 / 5.816` | `3.654 / 3.985 / 4.223` | `4.092 / 4.263 / 11.946` |
| Unchanged rebuild | `0.247 / 0.249 / 0.251` | `0.254 / 0.254 / 0.259` | `0.301 / 0.306 / 0.316` |
| Private body edit | `0.810 / 0.837 / 0.849` | `1.067 / 1.075 / 1.085` | `0.317 / 0.317 / 0.328` |
| Public signature edit | `0.920 / 0.923 / 0.948` | `1.095 / 1.101 / 1.116` | `0.606 / 0.615 / 0.618` |

### Linux WSL2 ext4 (`results/build-equivalence-linux-zeo396.json`)

| Scenario | Zeo (`zeoc` iteration) | Rust (`cargo check`) | Go (`go build`) |
| --- | --- | --- | --- |
| Cold build | `1.790 / 1.791 / 1.815` | `0.871 / 0.883 / 1.042` | `2.754 / 2.879 / 3.173` |
| Unchanged rebuild | `0.179 / 0.179 / 0.189` | `0.038 / 0.040 / 0.041` | `0.039 / 0.041 / 0.043` |
| Private body edit | `0.278 / 0.306 / 0.326` | `0.208 / 0.213 / 0.249` | `0.039 / 0.042 / 0.042` |
| Public signature edit | `0.291 / 0.329 / 0.339` | `0.189 / 0.218 / 0.222` | `0.101 / 0.110 / 0.116` |

## Windows result

Wall-clock compiler command seconds, shown as minimum / median / maximum:

| Case | Zeo | Rust | Go |
| --- | ---: | ---: | ---: |
| Cold | 16.816 / 17.640 / 18.359 | 4.214 / 4.218 / 4.242 | 5.055 / 5.069 / 5.691 |
| Unchanged | 2.525 / 2.672 / 2.825 | 0.304 / 0.311 / 0.342 | 0.430 / 0.470 / 0.507 |
| Private body | 3.016 / 3.022 / 3.381 | 1.244 / 1.258 / 1.319 | 0.434 / 0.446 / 0.454 |
| Public signature | 3.192 / 3.282 / 3.500 | 1.264 / 1.268 / 1.285 | 0.681 / 0.701 / 0.726 |

No sample failed or timed out, and every produced executable returned 42. The raw report
preserves commands, environments, durations, stdout, stderr, exits, cache-state
inventories, source and executable hashes, and every observation.

Measurement ran from `19:40:38Z` through `19:47:48Z` on September 17, 2026, on
Windows 11 (`10.0.26200`), an i7-11700K with 8 cores/16 logical processors,
approximately 31.8 GiB RAM, NVMe storage, NTFS, and the Balanced power plan. The
editor was open with no concurrent compiler, test, or benchmark process.

Tool identities and settings were:

- Zeo package source 0.2.0, executable SHA-256
  `762d058e86cbdc8978b1af590c983c66c065cb3900adfd50abdc4a2aa6ecd0f4`,
  `iteration`, runtime checks on, and MSVC 19.44.35222. The mise task ran
  `cargo build --release --locked` before measurement. The generic runner records
  the supplied binary's source version and revision as unknown rather than
  inferring them from the checkout.
- Rust 1.91.1 (`ed61e7d7e`), MSVC host, compiler SHA-256
  `11be88e341fa4dbfc1dee781479c542eb876aed9c4ea5c904730240ae5937cf3`,
  with optimization level 3, LTO off, incremental cache on, one codegen unit,
  overflow checks on, and debug information level 1.
- Go 1.27.0 `windows/amd64`, tool SHA-256
  `7d828191ba32519a9c9361789ab647486236ed45c660889196c7770a8ff1985c`,
  with `GOAMD64=v1`, `CGO_ENABLED=0`, ordinary `gc` optimization, PGO off,
  trim paths on, and VCS stamping off.

The generator/runner SHA-256 was
`9a6d8343a754cd02e078ca199fa10cdc0befc0b7b9974d9e5fa528121b2be35b`;
the canonical generated manifest SHA-256 was
`4921052bb57f087dd975e8bebf993f4bd25f751f771f0e71930452684f8afd6d`.
The raw report SHA-256 is
`06b8a8959459c505b6f3d27ebac1da064cb0069203700c883174a8c2ee790da3`.

That raw report intentionally keeps the exact measurement-time harness hash.
A later environment-control repair also removes the same native `CC`, `CL`,
`_CL_`, `CFLAGS`, `LINK`, and `_LINK_` overrides from Rust that it already
removed from Zeo. Every Zeo observation in the report records an empty
`neutralized_ambient` map, proving those variables were absent during this run;
the repair therefore cannot change these recorded measurements. The TypeScript runner records its own harness hash with each new run.

### Historical trimpath-off observation

The first completed run used `-trimpath=false`, contrary to the fixed method, and
allowed ambient Rust/Go build configuration. It is retained byte-for-byte as
[historical evidence](../named-reports/build-equivalence-windows-trimpath-off.json), SHA-256
`8fe63eabe3b1c4b493fb1d76d41c977ea0bed803b24f4658e4e9e9b4aef2e169`.
It is not part of the table above and must not be compared as the controlled
baseline.
