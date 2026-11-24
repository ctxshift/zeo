# Benchmark history

Generated from the append-only [history](history.jsonl). Every report is retained by content hash.
Samples with errors or missing results remain recorded; failed elapsed times are not successful-build timings.
Series separate workload inputs, harness, native environment, profile and measurement type. Compiler revisions may change within a series.
Deltas compare successful medians with the previous comparable run. These samples do not establish statistical confidence.

## build / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `d9905f2351e1`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:41:21Z | [zeo-388-before-build](reports/5f314d3deb5d67b0ba2622a7ae31f6671d89569ef49206ec60bc7a022dae76ce.json) | unknown | 3 / 3 | 0.7806 | 0.7721–1.2544 | — |
| 2026-11-23T07:26:35Z | [zeo-388-after-build](reports/1e2b7a839f303a99b8eeb3c6a3232601b2696c9e9224e16b798150b15d79e69b.json) | unknown | 3 / 3 | 0.6650 | 0.6507–0.9440 | -14.8% |
| 2026-11-23T07:52:30Z | [zeo-388-after2-build](reports/fafcbd009eb1942ed5e34075d4f9cd8fd9b00b3686688c35f7d234ac99487802.json) | unknown | 3 / 3 | 0.6485 | 0.6466–0.9467 | -2.5% |

## build / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `eb20a8b17b89`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T01:38:42Z | bench-windows-investigation-20260916 (`bef5a8d60338`) | unknown | 3 / 3 | 1.1044 | 1.0808–6.4913 | — |

## build / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `349d4d097ce7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:41:21Z | [zeo-388-before-build](reports/5f314d3deb5d67b0ba2622a7ae31f6671d89569ef49206ec60bc7a022dae76ce.json) | unknown | 3 / 3 | 0.8242 | 0.7879–2.2200 | — |
| 2026-11-23T07:26:35Z | [zeo-388-after-build](reports/1e2b7a839f303a99b8eeb3c6a3232601b2696c9e9224e16b798150b15d79e69b.json) | unknown | 3 / 3 | 0.5918 | 0.5854–0.6024 | -28.2% |
| 2026-11-23T07:52:30Z | [zeo-388-after2-build](reports/fafcbd009eb1942ed5e34075d4f9cd8fd9b00b3686688c35f7d234ac99487802.json) | unknown | 3 / 3 | 0.5880 | 0.5857–0.5887 | -0.6% |

## build / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `549b13fa9762`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:46:29Z | history-task-smoke (`79556fbc9334`) | unknown | 1 / 1 | 1.0041 | 1.0041–1.0041 | — |

## build / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `672a7c2633e9`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T01:38:42Z | bench-windows-investigation-20260916 (`bef5a8d60338`) | unknown | 3 / 3 | 1.1312 | 1.0772–1.1899 | — |

## build / iteration / signature

Metric: `edit_to_launch_seconds`. Comparable series: `9a65c6d8d7ae`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T01:38:42Z | bench-windows-investigation-20260916 (`bef5a8d60338`) | unknown | 3 / 3 | 1.1819 | 1.0804–1.1910 | — |

## build / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `0beee4cc2803`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T01:38:42Z | bench-windows-investigation-20260916 (`bef5a8d60338`) | unknown | 3 / 3 | 0.8390 | 0.7589–0.8547 | — |

## build / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `63c75f8b785a`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T06:30:57Z | zeo93-before-cross-revision (`114b2d0d2aaa`) | unknown | 3 / 3 | 0.9926 | 0.9882–1.6166 | — |
| 2026-09-17T06:31:44Z | zeo93-after-cross-revision (`bb007d501edf`) | unknown | 3 / 3 | 0.7045 | 0.7010–0.8167 | -29.0% |
| 2026-09-17T06:34:47Z | zeo93-after-final-cross-revision (`be56f82f4aa0`) | unknown | 3 / 3 | 0.7102 | 0.7099–0.8282 | +0.8% |
| 2026-09-17T13:54:40Z | zeo94-baseline-6963cf8e (`89011839cdef`) | unknown | 3 / 3 | 0.6835 | 0.6669–0.8663 | -3.7% |
| 2026-09-17T14:11:16Z | zeo94-closure-final (`e85626dabee1`) | unknown | 3 / 3 | 0.3307 | 0.3305–0.3491 | -51.6% |
| 2026-09-17T14:14:29Z | zeo94-closure-qualified (`0f66bc614d58`) | unknown | 3 / 3 | 0.3432 | 0.3206–0.3466 | +3.8% |
| 2026-09-17T14:40:23Z | zeo94-closure-repaired (`0181ba078906`) | unknown | 3 / 3 | 0.3731 | 0.3712–0.3821 | +8.7% |
| 2026-09-17T14:48:52Z | zeo94-closure-final-repair (`c8121a706d46`) | unknown | 3 / 3 | 0.3946 | 0.3913–0.3988 | +5.8% |
| 2026-09-17T15:03:26Z | zeo94-closure-lexical-repair (`d28b83cd4618`) | unknown | 3 / 3 | 0.4185 | 0.3721–0.4798 | +6.1% |
| 2026-09-17T15:12:00Z | zeo94-closure-resolution-fallback (`d38c24fc75b8`) | unknown | 3 / 3 | 0.5942 | 0.5933–0.6060 | +42.0% |
| 2026-09-17T15:15:10Z | zeo94-closure-resolution-final (`37a64bfe53f7`) | unknown | 3 / 3 | 0.4269 | 0.4200–0.4385 | -28.2% |
| 2026-09-17T15:26:14Z | zeo94-closure-literal-proof (`230156581e4e`) | unknown | 3 / 3 | 0.5944 | 0.5893–0.5971 | +39.3% |
| 2026-09-17T15:27:33Z | zeo94-closure-diagnostic (`901557562074`) | unknown | 1 / 1 | 0.5862 | 0.5862–0.5862 | -1.4% |
| 2026-09-17T15:28:31Z | zeo94-closure-diagnostic-2 (`eaf84e64a920`) | unknown | 1 / 1 | 0.6081 | 0.6081–0.6081 | +3.7% |
| 2026-09-17T15:38:37Z | zeo94-closure-active-probe (`fb52f02744bc`) | unknown | 1 / 1 | 0.4395 | 0.4395–0.4395 | -27.7% |
| 2026-09-17T15:42:36Z | zeo94-closure-active-final (`3662354d9965`) | unknown | 3 / 3 | 0.3874 | 0.3852–0.3942 | -11.8% |
| 2026-09-17T15:48:58Z | zeo94-closure-active-final-r2 (`fd1fade4c03b`) | unknown | 3 / 3 | 0.4009 | 0.3852–0.4095 | +3.5% |
| 2026-09-17T16:02:06Z | zeo94-site-binding-probe (`ef47838c9f12`) | unknown | 1 / 1 | 0.6522 | 0.6522–0.6522 | +62.7% |
| 2026-09-17T16:03:04Z | zeo94-site-binding-diagnostic (`762fc8a1539a`) | unknown | 1 / 1 | 0.6720 | 0.6720–0.6720 | +3.0% |
| 2026-09-17T16:06:46Z | zeo94-site-binding-green-probe (`e38d6587bf18`) | unknown | 1 / 1 | 0.7078 | 0.7078–0.7078 | +5.3% |
| 2026-09-17T16:15:47Z | zeo94-site-binding-final (`2e1a3451c9a7`) | unknown | 3 / 3 | 0.3815 | 0.3769–0.4967 | -46.1% |
| 2026-09-17T16:27:22Z | zeo94-sixth-probe (`4e194f6a9ab2`) | unknown | 1 / 1 | 0.7334 | 0.7334–0.7334 | +92.2% |
| 2026-09-17T16:38:05Z | zeo94-sixth-green-probe (`e847fcb8c69d`) | unknown | 1 / 1 | 0.3997 | 0.3997–0.3997 | -45.5% |
| 2026-09-17T16:41:56Z | zeo94-sixth-final (`14d565fc2ae5`) | unknown | 3 / 3 | 0.4996 | 0.4063–0.5512 | +25.0% |
| 2026-09-17T17:00:02Z | zeo94-seventh-final (`3365d692e560`) | unknown | 3 / 3 | 0.7853 | 0.7500–0.8973 | +57.2% |
| 2026-09-17T17:03:08Z | zeo94-seventh-final-green (`a2c1d41d7d86`) | unknown | 3 / 3 | 0.4600 | 0.4385–0.4673 | -41.4% |
| 2026-09-17T17:50:01Z | zeo94-transcript-final (`35a2e2a62d4a`) | unknown | 3 / 3 | 0.4373 | 0.4201–0.4581 | -4.9% |
| 2026-09-17T18:02:22Z | zeo94-ninth-final (`e76216fc5902`) | unknown | 3 / 3 | 0.5247 | 0.5127–0.5319 | +20.0% |

## build / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `73cd2bc8bf25`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:41:21Z | [zeo-388-before-build](reports/5f314d3deb5d67b0ba2622a7ae31f6671d89569ef49206ec60bc7a022dae76ce.json) | unknown | 3 / 3 | 0.2309 | 0.2291–0.2430 | — |
| 2026-11-23T07:26:35Z | [zeo-388-after-build](reports/1e2b7a839f303a99b8eeb3c6a3232601b2696c9e9224e16b798150b15d79e69b.json) | unknown | 3 / 3 | 0.1329 | 0.1323–0.1334 | -42.5% |
| 2026-11-23T07:52:30Z | [zeo-388-after2-build](reports/fafcbd009eb1942ed5e34075d4f9cd8fd9b00b3686688c35f7d234ac99487802.json) | unknown | 3 / 3 | 0.1328 | 0.1327–0.1331 | -0.1% |

## build fixture (2 files) / debug / cold

Metric: `edit_to_launch_seconds`. Comparable series: `cf5e94982554`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 6.2004 | 6.2004–6.2004 | — |

## build fixture (2 files) / debug / private

Metric: `edit_to_launch_seconds`. Comparable series: `c8197af826ab`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.6478 | 5.6478–5.6478 | — |

## build fixture (2 files) / debug / signature

Metric: `edit_to_launch_seconds`. Comparable series: `0a425dc040c7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.8810 | 5.8810–5.8810 | — |

## build fixture (2 files) / debug / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `26965f34a6b4`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.3423 | 5.3423–5.3423 | — |

## build fixture (2 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `19c4f7e067a4`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T05:08:02Z | toolchain-validation-windows (`59d135bb492d`) | unknown | 3 / 3 | 1.1508 | 1.1252–1.1536 | — |

## build fixture (2 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `53a1a11c759f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.7915 | 5.7915–5.7915 | — |

## build fixture (2 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `c30a0fdfdd07`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T05:08:02Z | toolchain-validation-windows (`59d135bb492d`) | unknown | 3 / 3 | 1.0560 | 1.0289–1.0933 | — |

## build fixture (2 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `d77831b521fc`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.6287 | 5.6287–5.6287 | — |

## build fixture (2 files) / iteration / signature

Metric: `edit_to_launch_seconds`. Comparable series: `edb0b0480c2d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.8146 | 5.8146–5.8146 | — |

## build fixture (2 files) / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `8be532372f70`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.2594 | 5.2594–5.2594 | — |

## build fixture (2 files) / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `ec99cecd40c8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T05:08:02Z | toolchain-validation-windows (`59d135bb492d`) | unknown | 3 / 3 | 0.7511 | 0.7475–0.7581 | — |

## build fixture (2 files) / shipping / cold

Metric: `edit_to_launch_seconds`. Comparable series: `91fcb90ed0d4`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.6387 | 5.6387–5.6387 | — |

## build fixture (2 files) / shipping / private

Metric: `edit_to_launch_seconds`. Comparable series: `40bd517081e5`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.8508 | 5.8508–5.8508 | — |

## build fixture (2 files) / shipping / signature

Metric: `edit_to_launch_seconds`. Comparable series: `95838bf30d2f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 6.4361 | 6.4361–6.4361 | — |

## build fixture (2 files) / shipping / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `c9e83886a097`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:06:55Z | build-windows (`c1879ce11ad4`) | unknown | 1 / 1 | 5.2381 | 5.2381–5.2381 | — |

## build fixture (201 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `1cc607aa198e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T19:12:37Z | Services private-edit C emission baseline (`588d18aa6c5d`) | 10b5b07 | 1 / 1 | 20.2828 | 20.2828–20.2828 | — |

## build fixture (201 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `51610310ede5`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T19:39:10Z | Checked-unit C emission reuse (`a508404e3a4d`) | unknown | 2 / 2 | 17.4982 | 17.4388–17.5576 | — |

## build fixture (201 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `7e9fa8c6c57c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-25T14:49:13Z | REF-only VM follow-up: zeo104-services-final-edit (`d788b51e23db`) | unknown | 1 / 1 | 29.0366 | 29.0366–29.0366 | — |

## build fixture (241 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `32425eab820d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T18:26:47Z | Simplified integer C emission repeat (`b9a50dac0e44`) | unknown | 2 / 2 | 93.7422 | 92.5045–94.9798 | — |

## build fixture (241 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `90ce1a6329e3`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T18:13:48Z | Simplified integer C emission (`2f21eea531a0`) | unknown | 1 / 1 | 95.0929 | 95.0929–95.0929 | — |

## build fixture (241 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `ae8e9df0441b`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T19:03:16Z | Native cache rename repeat (`db0d8715b09b`) | unknown | 2 / 2 | 88.6819 | 88.3410–89.0228 | — |

## build fixture (241 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `da422cd92c65`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T17:27:18Z | Grouped-unit baseline (`e0bcdba27e3e`) | 7b81b2c87d16 | 1 / 1 | 98.9988 | 98.9988–98.9988 | — |

## build fixture (241 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `fdda90bcd972`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T18:54:24Z | Native cache rename and skip unused links (`06ab788ca29f`) | unknown | 1 / 1 | 88.6767 | 88.6767–88.6767 | — |

## build fixture (241 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `4a91286d20f6`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T17:27:18Z | Grouped-unit baseline (`e0bcdba27e3e`) | 7b81b2c87d16 | 1 / 1 | 12.3506 | 12.3506–12.3506 | — |

## build fixture (241 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `85c91cb6cabb`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T18:13:48Z | Simplified integer C emission (`2f21eea531a0`) | unknown | 1 / 1 | 12.3664 | 12.3664–12.3664 | — |

## build fixture (241 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `ef36f762d3b3`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-25T14:53:01Z | REF-only VM follow-up: zeo104-containers-final-edit (`12ada8ae17ba`) | unknown | 1 / 1 | 12.3810 | 12.3810–12.3810 | — |

## build fixture (241 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `f9198f7cfb17`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T18:54:24Z | Native cache rename and skip unused links (`06ab788ca29f`) | unknown | 1 / 1 | 12.4701 | 12.4701–12.4701 | — |

## build fixture (257 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `93de2e9301ef`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-25T14:47:29Z | REF-only VM follow-up: zeo104-parser-final-edit (`200f5383c817`) | unknown | 1 / 1 | 13.9391 | 13.9391–13.9391 | — |

## build fixture (301 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `2d5e996de23d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-25T14:45:18Z | REF-only VM follow-up: zeo104-vm-final-edit (`3d5c9673755b`) | unknown | 1 / 1 | 15.5926 | 15.5926–15.5926 | — |

## build fixture (5 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `31701246f69f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:52:37Z | services-build-windows (`0c415899ec40`) | unknown | 1 / 1 | 7.5398 | 7.5398–7.5398 | — |

## build fixture (5 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `a2cc1eb70752`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:58:01Z | vm-build-windows (`4e9d524b4e00`) | unknown | 1 / 1 | 7.2663 | 7.2663–7.2663 | — |

## build fixture (5 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `a9da7a16a959`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:14:29Z | parser-build-windows (`024062a28c7a`) | unknown | 1 / 1 | 6.4932 | 6.4932–6.4932 | — |

## build fixture (5 files) / iteration / frame

Metric: `edit_to_launch_seconds`. Comparable series: `2574efa8c60f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:52:37Z | services-build-windows (`0c415899ec40`) | unknown | 1 / 1 | 6.3450 | 6.3450–6.3450 | — |

## build fixture (5 files) / iteration / layout

Metric: `edit_to_launch_seconds`. Comparable series: `c306bbd227fd`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:58:01Z | vm-build-windows (`4e9d524b4e00`) | unknown | 1 / 1 | 6.1467 | 6.1467–6.1467 | — |

## build fixture (5 files) / iteration / permission

Metric: `edit_to_launch_seconds`. Comparable series: `98ddf910ab5b`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:52:37Z | services-build-windows (`0c415899ec40`) | unknown | 1 / 1 | 5.9075 | 5.9075–5.9075 | — |

## build fixture (5 files) / iteration / permission_rejected

Metric: `diagnostic_seconds`. Comparable series: `5860bbc44fc2`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:52:37Z | services-build-windows (`0c415899ec40`) | unknown | 1 / 1 | 0.0603 | 0.0603–0.0603 | — |

## build fixture (5 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `0abe2791affa`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:14:29Z | parser-build-windows (`024062a28c7a`) | unknown | 1 / 1 | 5.7089 | 5.7089–5.7089 | — |

## build fixture (5 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `2a8e56b42246`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:52:37Z | services-build-windows (`0c415899ec40`) | unknown | 1 / 1 | 5.8768 | 5.8768–5.8768 | — |

## build fixture (5 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `94e0ea7c0376`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:58:01Z | vm-build-windows (`4e9d524b4e00`) | unknown | 1 / 1 | 5.9563 | 5.9563–5.9563 | — |

## build fixture (5 files) / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `7e9bbd7fe413`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:58:01Z | vm-build-windows (`4e9d524b4e00`) | unknown | 1 / 1 | 5.8055 | 5.8055–5.8055 | — |

## build fixture (5 files) / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `949295157c72`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:14:29Z | parser-build-windows (`024062a28c7a`) | unknown | 1 / 1 | 5.5546 | 5.5546–5.5546 | — |

## build fixture (5 files) / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `ddbf3775675b`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:52:37Z | services-build-windows (`0c415899ec40`) | unknown | 1 / 1 | 5.5354 | 5.5354–5.5354 | — |

## build fixture (7 files) / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `9dd204ea4d2f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:41:32Z | containers-build-windows (`dbb4766d6ca4`) | unknown | 1 / 1 | 18.8308 | 18.8308–18.8308 | — |

## build fixture (7 files) / iteration / comptime

Metric: `edit_to_launch_seconds`. Comparable series: `d07611eec3d8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:41:32Z | containers-build-windows (`dbb4766d6ca4`) | unknown | 1 / 1 | 8.9671 | 8.9671–8.9671 | — |

## build fixture (7 files) / iteration / generic

Metric: `edit_to_launch_seconds`. Comparable series: `2b4666324b75`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:41:32Z | containers-build-windows (`dbb4766d6ca4`) | unknown | 1 / 1 | 7.2281 | 7.2281–7.2281 | — |

## build fixture (7 files) / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `a54c993a9554`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:41:32Z | containers-build-windows (`dbb4766d6ca4`) | unknown | 1 / 1 | 7.6423 | 7.6423–7.6423 | — |

## build fixture (7 files) / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `c2725236860c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T03:41:32Z | containers-build-windows (`dbb4766d6ca4`) | unknown | 1 / 1 | 6.8837 | 6.8837–6.8837 | — |

## containers / debug / cold

Metric: `compiler_seconds`. Comparable series: `2e107c325485`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 26.5577 | 26.5577–26.5577 | — |

## containers / debug / cold

Metric: `compiler_seconds`. Comparable series: `4cae33aa1e78`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 1 / 1 | 97.9975 | 97.9975–97.9975 | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 45.8673 | 45.8673–45.8673 | -53.2% |

## containers / debug / cold

Metric: `compiler_seconds`. Comparable series: `529e79a1e466`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 26.3907 | 26.3907–26.3907 | — |

## containers / iteration / cold

Metric: `compiler_seconds`. Comparable series: `3da6b777b096`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 112.4136 | 112.4136–112.4136 | — |

## containers / iteration / cold

Metric: `compiler_seconds`. Comparable series: `eb60f34ccc8e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 19.0185 | 19.0185–19.0185 | — |

## containers / iteration / cold

Metric: `compiler_seconds`. Comparable series: `f89ded0267d8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 75.5135 | 75.5135–75.5135 | — |

## containers / iteration / comptime

Metric: `edit_to_launch_seconds`. Comparable series: `845d015e37a9`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 22.1219 | 21.2389–22.5427 | — |

## containers / iteration / comptime

Metric: `edit_to_launch_seconds`. Comparable series: `a1914c393aaa`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 2.2860 | 2.2851–2.2950 | — |

## containers / iteration / comptime

Metric: `edit_to_launch_seconds`. Comparable series: `b2e6c4968b0d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 7.8332 | 7.6843–7.8672 | — |

## containers / iteration / generic

Metric: `edit_to_launch_seconds`. Comparable series: `4ee17fa1f744`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 5.5235 | 5.4611–5.6094 | — |

## containers / iteration / generic

Metric: `edit_to_launch_seconds`. Comparable series: `ce282bafcd79`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 1.5735 | 1.5670–1.6028 | — |

## containers / iteration / generic

Metric: `edit_to_launch_seconds`. Comparable series: `f384ad55544f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 20.8855 | 20.2188–21.4221 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `230b192ed3ae`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T05:29:04Z | zeo92-containers-timed-20260917 (`8c76b894d211`) | unknown | 3 / 3 | 6.6897 | 6.3150–6.8456 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `43f63f6358ed`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 5.4934 | 5.4289–5.5319 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `560e6512ec8c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T20:29:22Z | zeo76-edit-final (`a46387f5b9cf`) | unknown | 1 / 1 | 11.6529 | 11.6529–11.6529 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `719f3e48c685`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T05:45:30Z | verified-hit-containers-timed-20260917 (`ad60e3a3894a`) | unknown | 3 / 3 | 6.1867 | 6.1342–6.2500 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `93086f2f5857`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-18T06:43:01Z | zeo96-containers-prime-diagnosis (`7c52ddbeab74`) | unknown | 0 / 1 | unavailable | unavailable | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `a2ce2f042d83`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-18T04:56:13Z | zeo96-containers-private (`a3a7029de633`) | unknown | 0 / 3 | unavailable | unavailable | — |
| 2026-09-18T05:09:13Z | zeo96-containers-private-v2 (`32d7c6e54e7b`) | unknown | 0 / 3 | unavailable | unavailable | — |
| 2026-09-18T05:50:11Z | zeo96-containers-private-v3 (`4b3533055813`) | unknown | 0 / 3 | unavailable | unavailable | — |
| 2026-09-18T06:10:34Z | zeo96-containers-private-v4 (`92ac671a7076`) | unknown | 0 / 3 | unavailable | unavailable | — |
| 2026-09-18T06:22:13Z | zeo96-containers-private-v5 (`cf77cad1d477`) | unknown | 0 / 3 | unavailable | unavailable | — |
| 2026-09-18T06:51:02Z | zeo96-containers-private-repair-final (`45aaf025f072`) | unknown | 3 / 3 | 12.9324 | 12.6642–14.2683 | — |
| 2026-09-18T06:58:35Z | zeo96-containers-private-repair-final2 (`0434c22f9332`) | unknown | 3 / 3 | 12.4264 | 12.0390–13.0305 | -3.9% |
| 2026-09-18T07:07:05Z | zeo96-containers-semantic-diagnosis2 (`3a695ded934f`) | unknown | 1 / 1 | 12.3941 | 12.3941–12.3941 | -0.3% |
| 2026-09-18T07:10:38Z | zeo96-containers-semantic-diagnosis3 (`a7253622f343`) | unknown | 1 / 1 | 12.3941 | 12.3941–12.3941 | -0.0% |
| 2026-09-18T07:17:27Z | zeo96-containers-semantic-diagnosis4 (`3fdf0294b133`) | unknown | 1 / 1 | 10.3900 | 10.3900–10.3900 | -16.2% |
| 2026-09-18T07:22:35Z | zeo96-containers-private-accepted (`90acabfa2885`) | unknown | 3 / 3 | 10.4908 | 10.4231–10.5824 | +1.0% |
| 2026-09-18T07:36:50Z | zeo96-containers-private-accepted-v2 (`c9d2f0f6c153`) | unknown | 3 / 3 | 10.4042 | 10.3305–10.4955 | -0.8% |
| 2026-09-18T07:54:00Z | zeo96-containers-private-accepted-v3 (`219b9af9b8ba`) | unknown | 3 / 3 | 10.4782 | 10.3847–11.1618 | +0.7% |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `c4c0e852f783`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 20.3383 | 20.2682–21.3837 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `c8e1c0ba4f0c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 1.4481 | 1.4321–1.5141 | — |

## containers / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `ee35839f5542`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T03:58:32Z | zeo91-containers-timed-20260916 (`31549a3d0d73`) | unknown | 3 / 3 | 7.6920 | 7.1447–7.7602 | — |

## containers / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `845d651a7f12`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 2.2278 | 2.1820–2.3448 | — |

## containers / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `a4bd1b81c180`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.3238 | 0.3170–0.3920 | — |

## containers / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `c843860beb7d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.3405 | 0.3117–0.4016 | — |

## containers / iteration / runtime variant 1

Metric: `runtime_seconds`. Comparable series: `397d160b5f05`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.3254 | 0.3200–0.3908 | — |

## containers / iteration / runtime variant 1

Metric: `runtime_seconds`. Comparable series: `abd16b20d0cb`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.3208 | 0.3101–0.4625 | — |

## containers / iteration / runtime variant 1

Metric: `runtime_seconds`. Comparable series: `b024112986cb`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 2.1813 | 2.1507–2.3953 | — |

## containers / iteration / runtime variant 2

Metric: `runtime_seconds`. Comparable series: `1d5a6f648e1c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 2.2873 | 2.2118–2.4152 | — |

## containers / iteration / runtime variant 2

Metric: `runtime_seconds`. Comparable series: `3fc9f05d183e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.3919 | 0.3785–0.4549 | — |

## containers / iteration / runtime variant 2

Metric: `runtime_seconds`. Comparable series: `b8f05e86124f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.3624 | 0.3603–0.3789 | — |

## containers / iteration / runtime variant 3

Metric: `runtime_seconds`. Comparable series: `2d02cad562ef`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.2246 | 0.2231–0.2468 | — |

## containers / iteration / runtime variant 3

Metric: `runtime_seconds`. Comparable series: `bde827838aa7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.3117 | 0.2882–0.3901 | — |

## containers / iteration / runtime variant 3

Metric: `runtime_seconds`. Comparable series: `dfecaa30f593`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 1.9380 | 1.9351–2.0612 | — |

## containers / iteration / runtime variant 4

Metric: `runtime_seconds`. Comparable series: `a2dad2591f7e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.0192 | 0.0190–0.0198 | — |

## containers / iteration / runtime variant 4

Metric: `runtime_seconds`. Comparable series: `e5ef3c8d4862`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.0502 | 0.0494–0.0540 | — |

## containers / iteration / runtime variant 4

Metric: `runtime_seconds`. Comparable series: `f2aeb21dd424`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.9455 | 0.9315–0.9890 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `2679d2bf4f7f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 20.7044 | 18.0235–20.7344 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `28587abef1ef`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T05:45:30Z | verified-hit-containers-timed-20260917 (`ad60e3a3894a`) | unknown | 3 / 3 | 3.6534 | 3.4975–5.2279 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `6c91391b90f3`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T05:29:04Z | zeo92-containers-timed-20260917 (`8c76b894d211`) | unknown | 3 / 3 | 4.3453 | 3.9166–4.5978 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `908807d71d47`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T04:32:01Z | zeo91-containers-untimed-20260916 (`4d5b09289bee`) | unknown | 3 / 3 | 5.0341 | 4.4183–7.6570 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `b94b3f51486a`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.7499 | 0.7145–0.7549 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `c61e2242a44b`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-17T03:58:32Z | zeo91-containers-timed-20260916 (`31549a3d0d73`) | unknown | 3 / 3 | 5.7774 | 4.6864–8.1770 | — |

## containers / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `dfa20bdcb338`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 4.0354 | 3.9259–4.5014 | — |

## containers / shipping / cold

Metric: `compiler_seconds`. Comparable series: `3958f5b52c1c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 115.4784 | 115.4784–115.4784 | — |

## containers / shipping / cold

Metric: `compiler_seconds`. Comparable series: `f33c69dcfcdd`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 17.4495 | 17.4495–17.4495 | — |

## containers / shipping / cold

Metric: `compiler_seconds`. Comparable series: `f91a64b297fa`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 93.9427 | 93.9427–93.9427 | — |

## containers / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `1976360e62c8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 1.5106 | 1.5036–1.5731 | — |

## containers / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `a9cc5dffaae7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.1205 | 0.1140–0.1227 | — |

## containers / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `f3dd5d988087`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.2085 | 0.2070–0.2127 | — |

## containers / shipping / runtime variant 1

Metric: `runtime_seconds`. Comparable series: `01e371fe19d7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 1.5463 | 1.4979–1.5717 | — |

## containers / shipping / runtime variant 1

Metric: `runtime_seconds`. Comparable series: `182b97a5efa7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.2099 | 0.2070–0.2251 | — |

## containers / shipping / runtime variant 1

Metric: `runtime_seconds`. Comparable series: `20af1ec32ad8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.1226 | 0.1143–0.1391 | — |

## containers / shipping / runtime variant 2

Metric: `runtime_seconds`. Comparable series: `1ca57a18e309`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 2.5175 | 2.4873–2.5803 | — |

## containers / shipping / runtime variant 2

Metric: `runtime_seconds`. Comparable series: `a17e49fc8840`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.3178 | 0.3043–0.3353 | — |

## containers / shipping / runtime variant 2

Metric: `runtime_seconds`. Comparable series: `c7abde7763fe`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.2378 | 0.2223–0.2930 | — |

## containers / shipping / runtime variant 3

Metric: `runtime_seconds`. Comparable series: `56ce0b50f8b5`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 1.3586 | 1.3551–1.4092 | — |

## containers / shipping / runtime variant 3

Metric: `runtime_seconds`. Comparable series: `576d66cb04b7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.0927 | 0.0884–0.1071 | — |

## containers / shipping / runtime variant 3

Metric: `runtime_seconds`. Comparable series: `7addc86385db`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.0782 | 0.0774–0.0801 | — |

## containers / shipping / runtime variant 4

Metric: `runtime_seconds`. Comparable series: `1660ab548d53`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.7981 | 0.7898–0.8261 | — |

## containers / shipping / runtime variant 4

Metric: `runtime_seconds`. Comparable series: `521e561fe473`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.0202 | 0.0201–0.0235 | — |

## containers / shipping / runtime variant 4

Metric: `runtime_seconds`. Comparable series: `667e024ee870`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.0339 | 0.0338–0.0411 | — |

## parser / debug / cold

Metric: `compiler_seconds`. Comparable series: `99e7f33640c8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 9.9653 | 9.9653–9.9653 | — |

## parser / debug / cold

Metric: `compiler_seconds`. Comparable series: `ac470bf2417e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 1 / 1 | 28.3428 | 28.3428–28.3428 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 1 / 1 | 14.1221 | 14.1221–14.1221 | -50.2% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 6.5393 | 6.5393–6.5393 | -53.7% |

## parser / debug / cold

Metric: `compiler_seconds`. Comparable series: `ef56c13220e4`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 12.3721 | 12.3721–12.3721 | — |

## parser / iteration / cold

Metric: `compiler_seconds`. Comparable series: `20190d97dafc`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 71.8117 | 71.8117–71.8117 | — |

## parser / iteration / cold

Metric: `compiler_seconds`. Comparable series: `a52bc154740c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 10.3540 | 10.3540–10.3540 | — |

## parser / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `a5410ebd7ecc`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:41:40Z | [zeo-388-before-parser](reports/303d45632569c14647c26cc02f5a45f52e2d9bb6acd797b02f0c3353a46c984e.json) | unknown | 3 / 3 | 78.2391 | 78.0725–78.9851 | — |
| 2026-11-23T07:26:49Z | [zeo-388-after-parser](reports/e1adc9f1782e93f1623c30c012cf9719f54dca51109da89970db2f17cbed0e8e.json) | unknown | 3 / 3 | 72.5218 | 72.0864–72.8689 | -7.3% |
| 2026-11-23T07:52:44Z | [zeo-388-after2-parser](reports/e22c63298bb15204b89314515ed1ac509ab0058ca173a97b30ea0d3ccf681b19.json) | unknown | 3 / 3 | 72.4347 | 72.3269–72.9077 | -0.1% |

## parser / iteration / cold

Metric: `compiler_seconds`. Comparable series: `b94ce11bb7a3`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 1 / 1 | 45.7395 | 45.7395–45.7395 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 1 / 1 | 19.0400 | 19.0400–19.0400 | -58.4% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 9.2014 | 9.2014–9.2014 | -51.7% |

## parser / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `0107707adc0c`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.6588 | 0.6497–0.6616 | — |

## parser / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `214755b20675`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:41:40Z | [zeo-388-before-parser](reports/303d45632569c14647c26cc02f5a45f52e2d9bb6acd797b02f0c3353a46c984e.json) | unknown | 3 / 3 | 4.2676 | 4.2671–4.8726 | — |
| 2026-11-23T07:26:49Z | [zeo-388-after-parser](reports/e1adc9f1782e93f1623c30c012cf9719f54dca51109da89970db2f17cbed0e8e.json) | unknown | 3 / 3 | 1.2145 | 1.2064–1.2217 | -71.5% |
| 2026-11-23T07:52:44Z | [zeo-388-after2-parser](reports/e22c63298bb15204b89314515ed1ac509ab0058ca173a97b30ea0d3ccf681b19.json) | unknown | 3 / 3 | 1.2231 | 1.2121–1.2414 | +0.7% |

## parser / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `98e7656f9220`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T20:44:59Z | zeo76-parser-edit-final (`f8d2cc1a2515`) | unknown | 1 / 1 | 6.1760 | 6.1760–6.1760 | — |

## parser / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `b195229624b0`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 3 / 3 | 7.6193 | 6.9916–7.6593 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 3 / 3 | 2.4987 | 2.4819–2.7028 | -67.2% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 2.4071 | 2.3942–2.4383 | -3.7% |

## parser / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `dea6ad29f4d9`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 2.5747 | 2.5719–2.6200 | — |

## parser / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `1509e092ec8f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.4867 | 0.4798–0.4900 | — |

## parser / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `2a1134a4aaf5`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.2517 | 0.2488–0.2523 | — |

## parser / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `72cf78456730`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 5 / 5 | 0.7101 | 0.6969–0.7620 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 5 / 5 | 0.7759 | 0.7312–0.8152 | +9.3% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.7453 | 0.7132–0.8255 | -3.9% |

## parser / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `3263facb90af`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:41:40Z | [zeo-388-before-parser](reports/303d45632569c14647c26cc02f5a45f52e2d9bb6acd797b02f0c3353a46c984e.json) | unknown | 3 / 3 | 3.3021 | 3.3010–3.3058 | — |
| 2026-11-23T07:26:49Z | [zeo-388-after-parser](reports/e1adc9f1782e93f1623c30c012cf9719f54dca51109da89970db2f17cbed0e8e.json) | unknown | 3 / 3 | 0.4549 | 0.4488–0.4567 | -86.2% |
| 2026-11-23T07:52:44Z | [zeo-388-after2-parser](reports/e22c63298bb15204b89314515ed1ac509ab0058ca173a97b30ea0d3ccf681b19.json) | unknown | 3 / 3 | 0.4609 | 0.4523–0.4616 | +1.3% |

## parser / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `42088fb4778f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 3 / 3 | 4.5145 | 4.4055–5.8043 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 3 / 3 | 2.6004 | 2.2530–3.4606 | -42.4% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 2.3114 | 2.2988–3.5334 | -11.1% |

## parser / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `c38d580d1df6`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 1.7353 | 1.7017–2.8730 | — |

## parser / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `d94bc439d2ad`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.3709 | 0.3668–0.3941 | — |

## parser / shipping / cold

Metric: `compiler_seconds`. Comparable series: `0ba6df597ac4`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 1 / 1 | 39.3821 | 39.3821–39.3821 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 1 / 1 | 23.6817 | 23.6817–23.6817 | -39.9% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 12.3907 | 12.3907–12.3907 | -47.7% |

## parser / shipping / cold

Metric: `compiler_seconds`. Comparable series: `74095e3d4d60`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 70.5531 | 70.5531–70.5531 | — |

## parser / shipping / cold

Metric: `compiler_seconds`. Comparable series: `d02d12054505`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 11.1731 | 11.1731–11.1731 | — |

## parser / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `350532a60412`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.1977 | 0.1910–0.2082 | — |

## parser / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `5972351f175e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.4750 | 0.4709–0.4885 | — |

## parser / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `750573087556`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T13:54:52Z | Response files and independent reflection budgets (partial run) (`0bf0e29f45d7`) | 9b4b6ae | 5 / 5 | 0.7034 | 0.6914–0.7305 | — |
| 2026-09-16T14:11:39Z | MSVC native compilation batches (partial run) (`f357769a62a3`) | 61d2761 | 5 / 5 | 0.7528 | 0.7333–0.7875 | +7.0% |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.7462 | 0.7104–0.8079 | -0.9% |

## services / debug / cold

Metric: `compiler_seconds`. Comparable series: `14956a42f521`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 29.7726 | 29.7726–29.7726 | — |

## services / debug / cold

Metric: `compiler_seconds`. Comparable series: `40e58ff1624f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 1 / 1 | 68.0868 | 68.0868–68.0868 | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 11.4270 | 11.4270–11.4270 | -83.2% |

## services / debug / cold

Metric: `compiler_seconds`. Comparable series: `605682b3dd82`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 10.2731 | 10.2731–10.2731 | — |

## services / iteration / cold

Metric: `compiler_seconds`. Comparable series: `7264376ca0e8`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 19.8205 | 19.8205–19.8205 | — |

## services / iteration / cold

Metric: `edit_to_launch_seconds`. Comparable series: `88b2ff565ff5`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:54:06Z | [zeo-388-before-services](reports/a63dbd363c54a65d8d57b213cc1b12f4f20a77e32361c2e4020c0105e07cb7e3.json) | unknown | 3 / 3 | 44.8097 | 44.1931–46.6605 | — |
| 2026-11-23T07:37:59Z | [zeo-388-after-services](reports/f41922be22424613e162872a4b07e493ccb897171ef6ad9525a203526da8e48d.json) | unknown | 3 / 3 | 41.2871 | 41.0980–41.8135 | -7.9% |
| 2026-11-23T08:03:59Z | [zeo-388-after2-services](reports/17b6bb5d7a9eeee7c734117ef607a04d893d88d479482f501f0e501a8bf894b5.json) | unknown | 3 / 3 | 33.9423 | 33.6967–34.0528 | -17.8% |

## services / iteration / cold

Metric: `compiler_seconds`. Comparable series: `98ed0d12602d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 38.4933 | 38.4933–38.4933 | — |

## services / iteration / cold

Metric: `compiler_seconds`. Comparable series: `b5e9c9989d4e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 11.6141 | 11.6141–11.6141 | — |

## services / iteration / frame

Metric: `edit_to_launch_seconds`. Comparable series: `44add189a76d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 3.4258 | 3.3985–3.6498 | — |

## services / iteration / frame

Metric: `edit_to_launch_seconds`. Comparable series: `bdcff913911a`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 4.6554 | 4.5953–4.7181 | — |

## services / iteration / frame

Metric: `edit_to_launch_seconds`. Comparable series: `f726ef46aabe`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 1.2230 | 1.1882–1.2394 | — |

## services / iteration / permission

Metric: `edit_to_launch_seconds`. Comparable series: `01508d3bca31`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 2.7029 | 2.6617–2.8082 | — |

## services / iteration / permission

Metric: `edit_to_launch_seconds`. Comparable series: `05d967f0b132`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.9237 | 0.8593–0.9347 | — |

## services / iteration / permission

Metric: `edit_to_launch_seconds`. Comparable series: `7192c9c7bbf2`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 2.9061 | 2.7896–2.9176 | — |

## services / iteration / permission_rejected

Metric: `diagnostic_seconds`. Comparable series: `41818ea92d75`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.3338 | 0.3121–0.3356 | — |

## services / iteration / permission_rejected

Metric: `diagnostic_seconds`. Comparable series: `58d269c291ef`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 0.3544 | 0.3448–0.3667 | — |

## services / iteration / permission_rejected

Metric: `diagnostic_seconds`. Comparable series: `aa858af83109`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 0.4824 | 0.4764–0.4854 | — |

## services / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `01c0819b96f6`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T19:48:33Z | zeo97-final-exact (`281387ecb4bc`) | unknown | 1 / 1 | 17.3368 | 17.3368–17.3368 | — |
| 2026-09-23T20:45:57Z | zeo76-services-edit-final (`0ba1ba49aa42`) | unknown | 1 / 1 | 19.5348 | 19.5348–19.5348 | +12.7% |
| 2026-09-23T21:09:07Z | zeo76-services-edit-scoped (`d5762e4b153b`) | unknown | 1 / 1 | 19.7420 | 19.7420–19.7420 | +1.1% |

## services / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `603164897b5f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 3.8076 | 3.7658–3.8216 | — |

## services / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `82b0eb31a300`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 1.1732 | 1.1055–1.1890 | — |

## services / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `870a06ce7daa`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 3.1809 | 3.1289–3.3393 | — |

## services / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `d65eb2b7d66b`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:54:06Z | [zeo-388-before-services](reports/a63dbd363c54a65d8d57b213cc1b12f4f20a77e32361c2e4020c0105e07cb7e3.json) | unknown | 3 / 3 | 8.8093 | 8.8008–9.4870 | — |
| 2026-11-23T07:37:59Z | [zeo-388-after-services](reports/f41922be22424613e162872a4b07e493ccb897171ef6ad9525a203526da8e48d.json) | unknown | 3 / 3 | 7.4682 | 7.3748–7.7021 | -15.2% |
| 2026-11-23T08:03:59Z | [zeo-388-after2-services](reports/17b6bb5d7a9eeee7c734117ef607a04d893d88d479482f501f0e501a8bf894b5.json) | unknown | 3 / 3 | 2.2109 | 2.2085–2.3370 | -70.4% |

## services / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `12186bfa9f61`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.2840 | 0.2620–0.2942 | — |

## services / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `6c943dbcb104`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.2421 | 0.2382–0.2441 | — |

## services / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `bdd9081e256f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.2486 | 0.2455–0.2700 | — |

## services / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `3b9fc59f510d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 2.2460 | 2.1435–2.8137 | — |

## services / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `3f5ac052c3de`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.4488 | 0.4362–0.4621 | — |

## services / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `591d9ea0c3b7`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 2.7423 | 2.6844–4.0694 | — |

## services / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `7486958c6625`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-23T06:54:06Z | [zeo-388-before-services](reports/a63dbd363c54a65d8d57b213cc1b12f4f20a77e32361c2e4020c0105e07cb7e3.json) | unknown | 3 / 3 | 7.4040 | 7.3727–7.4319 | — |
| 2026-11-23T07:37:59Z | [zeo-388-after-services](reports/f41922be22424613e162872a4b07e493ccb897171ef6ad9525a203526da8e48d.json) | unknown | 3 / 3 | 6.1695 | 6.1006–8.7896 | -16.7% |
| 2026-11-23T08:03:59Z | [zeo-388-after2-services](reports/17b6bb5d7a9eeee7c734117ef607a04d893d88d479482f501f0e501a8bf894b5.json) | unknown | 3 / 3 | 0.9218 | 0.9183–0.9336 | -85.1% |

## services / shipping / cold

Metric: `compiler_seconds`. Comparable series: `286ac1a6ffc6`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 14.4020 | 14.4020–14.4020 | — |

## services / shipping / cold

Metric: `compiler_seconds`. Comparable series: `3ada7401ec99`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 21.4131 | 21.4131–21.4131 | — |

## services / shipping / cold

Metric: `compiler_seconds`. Comparable series: `4d36e8de5e75`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 41.3949 | 41.3949–41.3949 | — |

## services / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `405e93907433`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.3308 | 0.3140–0.3545 | — |

## services / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `ac207ff42f54`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.2486 | 0.2460–0.2684 | — |

## services / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `fa6349e7e458`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.2437 | 0.2417–0.2478 | — |

## vm / debug / cold

Metric: `compiler_seconds`. Comparable series: `5264edd154c9`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 11.1926 | 11.1926–11.1926 | — |

## vm / debug / cold

Metric: `compiler_seconds`. Comparable series: `ca6861a44575`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 16.9257 | 16.9257–16.9257 | — |

## vm / debug / cold

Metric: `compiler_seconds`. Comparable series: `ec76bed29ccf`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 10.6622 | 10.6622–10.6622 | — |

## vm / iteration / cold

Metric: `compiler_seconds`. Comparable series: `20e5f054d94b`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 37.8662 | 37.8662–37.8662 | — |

## vm / iteration / cold

Metric: `compiler_seconds`. Comparable series: `c212bad69974`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 15.4132 | 15.4132–15.4132 | — |

## vm / iteration / cold

Metric: `compiler_seconds`. Comparable series: `f5a210c5315d`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 23.3034 | 23.3034–23.3034 | — |

## vm / iteration / layout

Metric: `edit_to_launch_seconds`. Comparable series: `343a011d1d6f`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 4.4222 | 4.3973–4.4236 | — |

## vm / iteration / layout

Metric: `edit_to_launch_seconds`. Comparable series: `a366d0206cb0`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 6.1079 | 5.8302–6.3223 | — |

## vm / iteration / layout

Metric: `edit_to_launch_seconds`. Comparable series: `b915158a8f63`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 1.6186 | 1.5636–1.6291 | — |

## vm / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `5dc3973b1642`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 1.0746 | 1.0087–1.1024 | — |

## vm / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `967ad01ef105`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 5.7468 | 5.4635–6.3286 | — |

## vm / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `a5ee77f6fa57`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-23T20:48:16Z | zeo76-vm-edit-final (`a4e038f8d3da`) | unknown | 1 / 1 | 8.6972 | 8.6972–8.6972 | — |

## vm / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `e9949974070e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-18T05:03:35Z | zeo96-vm-private (`3864f49851d5`) | unknown | 3 / 3 | 8.7327 | 8.2454–8.8926 | — |
| 2026-09-18T05:15:46Z | zeo96-vm-private-v2 (`67f582530ecc`) | unknown | 3 / 3 | 8.5555 | 7.8909–9.1013 | -2.0% |
| 2026-09-18T05:21:03Z | zeo96-vm-private-v3 (`2f54fc08956e`) | unknown | 3 / 3 | 7.7464 | 7.5788–8.3328 | -9.5% |
| 2026-09-18T05:26:12Z | zeo96-vm-private-v4 (`bdfa2afe101f`) | unknown | 3 / 3 | 8.0301 | 7.8424–8.0826 | +3.7% |
| 2026-09-18T05:32:11Z | zeo96-vm-private-v5 (`c1695d1646c4`) | unknown | 3 / 3 | 7.6248 | 7.4519–7.8593 | -5.0% |
| 2026-09-18T05:36:08Z | zeo96-vm-private-v6 (`1c8a5661446a`) | unknown | 3 / 3 | 8.2183 | 8.0478–8.3897 | +7.8% |
| 2026-09-18T05:41:06Z | zeo96-vm-private-profile (`3b7c3c1ee696`) | unknown | 1 / 1 | 9.3775 | 9.3775–9.3775 | +14.1% |
| 2026-09-18T05:46:14Z | zeo96-vm-private-v7 (`c25c362e33c4`) | unknown | 3 / 3 | 7.8849 | 7.7682–8.1184 | -15.9% |
| 2026-09-18T06:07:02Z | zeo96-vm-private-v8 (`2ac2fbd89a9d`) | unknown | 3 / 3 | 7.2648 | 7.2240–7.2940 | -7.9% |
| 2026-09-18T06:18:56Z | zeo96-vm-private-v9 (`90e2d14106ef`) | unknown | 3 / 3 | 7.2866 | 7.1989–7.3561 | +0.3% |
| 2026-09-18T07:27:50Z | zeo96-vm-private-accepted (`0706c577787a`) | unknown | 3 / 3 | 7.5060 | 7.3266–7.6935 | +3.0% |
| 2026-09-18T07:32:06Z | zeo96-vm-private-accepted-v2 (`9ada8f39c3d1`) | unknown | 3 / 3 | 7.3065 | 7.2510–7.3171 | -2.7% |
| 2026-09-18T07:59:10Z | zeo96-vm-private-accepted-v3 (`068c8e6b1edc`) | unknown | 3 / 3 | 7.3652 | 7.1931–7.7119 | +0.8% |

## vm / iteration / private

Metric: `edit_to_launch_seconds`. Comparable series: `fe07a4f3d9eb`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 3.8843 | 3.8522–3.8949 | — |

## vm / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `3aae4993abea`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.0996 | 0.0994–0.1016 | — |

## vm / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `85a9979679db`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.1217 | 0.1163–0.1351 | — |

## vm / iteration / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `a11bf613d9cb`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.1982 | 0.1873–0.2125 | — |

## vm / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `2b492b529d1a`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 3 / 3 | 0.5063 | 0.4962–0.5279 | — |

## vm / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `b5af53a4ab55`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-18T03:42:52Z | zeo95-vm-bench-20260917-2320 (`f1e6125f418c`) | unknown | 3 / 3 | 7.6745 | 7.4440–8.0828 | — |
| 2026-09-18T04:00:26Z | zeo95-vm-bench-repair-20260917-2305 (`f341e5a72053`) | unknown | 3 / 3 | 8.5555 | 8.1130–9.3075 | +11.5% |
| 2026-09-18T04:19:34Z | zeo95-vm-bench-diagnostic-repair-20260917-231900 (`8b1e1aef9863`) | unknown | 3 / 3 | 7.8498 | 7.6867–7.8674 | -8.2% |

## vm / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `ca4c61563519`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 3 / 3 | 2.6790 | 2.6674–3.8232 | — |

## vm / iteration / unchanged

Metric: `edit_to_launch_seconds`. Comparable series: `e7c140a9e5d3`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 3 / 3 | 4.7369 | 4.5450–6.7153 | — |

## vm / shipping / cold

Metric: `compiler_seconds`. Comparable series: `5a49b26cddd0`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T04:11:00Z | acceptance-windows (`32331662a23a`) | unknown | 0 / 1 | unavailable | unavailable | — |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 1 / 1 | 25.4560 | 25.4560–25.4560 | — |

## vm / shipping / cold

Metric: `compiler_seconds`. Comparable series: `61a27208f8da`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 1 / 1 | 35.5554 | 35.5554–35.5554 | — |

## vm / shipping / cold

Metric: `compiler_seconds`. Comparable series: `cd6de337655e`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 1 / 1 | 37.9335 | 37.9335–37.9335 | — |

## vm / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `24c0654fc141`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T06:35:54Z | [zeo-396-acceptance-windows](reports/cd0ac2015c307ea5c3308ab693b518b0dab520af8cc8e600313224450c97fc49.json) | 2237dc3 | 5 / 5 | 0.1014 | 0.1006–0.1021 | — |

## vm / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `7353ebca0ceb`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-11-24T07:13:06Z | [zeo-396-acceptance-linux](reports/67e9504a2beeb27dcdfc0d0d79bb9a032510912f5d680dfb89686af285e91c43.json) | 2237dc3 | 5 / 5 | 0.1099 | 0.1060–0.1125 | — |

## vm / shipping / runtime variant 0

Metric: `runtime_seconds`. Comparable series: `b150f57924f9`.

| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 2026-09-16T14:18:05Z | Atomic buffered cache publication (`9186c0747f3c`) | 7ee802c | 5 / 5 | 0.1830 | 0.1666–0.2133 | — |
