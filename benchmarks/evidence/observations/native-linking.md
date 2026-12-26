# Native link timing experiment

Measured with the Rust reference compiler in release mode on a 120-module private-edit fixture (`m0` private body change under `--profile iteration`, 3 samples per mode, median `native_link` and `total_seconds` from `--timings`):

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
