# Native specialization reuse

The retained Windows compiler self-build had one external C definition per
specialization. A focused two-consumer build and a generated container
application reproduced that behavior on Windows x64, Linux x64 under WSL2,
and macOS arm64.
No duplicate external body or duplicate prototype within a unit was found in
these inputs. The measurements support leaving specialization identity and C
emission unchanged. The [census procedure](../../docs/build-trace.md#native-specialization-census)
produces the per-definition and per-unit counts.

## Retained compiler build

The Windows x64 iteration build used runtime checks and compiler image SHA-256
`148c34110b14f39f5fba56b315dca9f3505112d10d2520366c01a577ecd1ef4e`.
The census matched all 1,381 retained specialization labels to one owner
each, across 38 generic definitions. Core vector `push`, `reserve`, `len`,
`clear`, `capacity`, `release`, and `release_empty` had 126 instances each.
`get` and `heap` had 125 each, and `get_mut` had 53. There were 3,864
prototypes, one per owner and foreign consumer pair. The 2,483 foreign
consumer pairs shared those external definitions. There were no explicit
inline copies of these specializations.

The observed build index identifies 1,610 logical C units and 139,920,310
C bytes, including 9,857,445 bytes in specialization owner units. Four units
shared one blob, so the generated store held 1,607 unique C blobs and
139,918,714 bytes. The driver trace recorded 141,734,897 bytes over 1,612
generated writes. The 1,814,587-byte difference includes the 187,550-byte
specialization list and 1,627,037 other bytes outside the indexed C units.

The cold build spent 3.972 s in specialization discovery and checking and
60.993 s in C emission. It invoked the C compiler 1,627 times, totaling
822.512 s of exclusive driver phase wall time and 976.125 s of C tool CPU.
The trace provides individual timings for the ten slowest compile attempts.
Those ten attempts were ordinary units, leaving the historical C cost of the
specialization owners unmeasured separately. The unchanged build restored the
frontend, all 1,627 objects and the link, with zero C compile calls.

## Focused edits

The [specialization verification task](../../../docs/development/incremental-compilation.md#specialization-consumers)
used the Windows compiler image SHA-256
`f57795ac7eda99a5dd9c96da8d6686ec1c0da89f444d7c32b795c1befbb7b992`
WSL2 image SHA-256
`30f2b39dd605c9d8f12cd6c6ceb3aceabb76ce776ba8baa43283158616d31afb`,
and Apple Silicon image SHA-256
`c04492bb1e23326fb99599370b0ccb2998c6a19a80a403648585caad3631f10c`.
The fixture produced four `score`, two `relay`, and one `target_mark`
instances. The hosts counted 15 prototypes across seven owners and eight
foreign consumer pairs. An exact instance was called twice within one unit
and again from a second, with one prototype in each unit. The executable
observed a four-byte decrease when the same nominal type's field changed
from 64-bit to 32-bit. Bad comptime, ownership and nominal-type uses produced
the same diagnostics as clean checks. Both target-specific C exports recorded
warm hits in the shared cache and matched the outputs from separate fresh
caches. They selected distinct values for x86-64 and Arm64 Linux without a C
compiler invocation.

| Edit | Specialization object hits | All object hits | C compile attempts |
| --- | ---: | ---: | ---: |
| Cold | 0 of 7 | 0 of 12 | 12 |
| Unchanged | 7 of 7 | 12 of 12 | 0 |
| Unrelated private body | 7 of 7 | 11 of 12 | 1 |
| Generic branch | 4 of 7 | 9 of 12 | 3 |
| Same nominal type, narrower field | 6 of 7 | 10 of 12 | 2 |

The unchanged build also reused the frontend and link. A private edit
regenerated C and only its own source unit's bytes changed. The generic
branch edit changed the three specialization owner digests for constant
argument `3`. The generated C for both consumers and the specialization
with constant argument `6` stayed byte-identical. The layout edit rebuilt the
`Wide` instance and the source unit that constructs it. Every build matched
fresh generated C and executable results.

The opted-in semantic check on Windows and WSL2 reported eight eligible hits
across production and test views when unchanged and four after the private
edit. Generic and layout changes invalidated both definition-cache environments.
The new layout reused the eight eligible validations on the next check.
Diagnostic checks loaded the primed environment and matched `--no-cache`,
including the early rejection of a bad comptime argument before any eligible
body validation. macOS reported semantic reuse as unavailable and matched the
clean check results. No check performed lowering, C emission, native
compilation, or linking.

| Host and input | Check process (s) | Linked build process (s) | C phase wall (s) | C child CPU (s) |
| --- | ---: | ---: | ---: | ---: |
| Windows cold | 0.191 | 3.042 | 0.366 | 1.672 |
| Windows unchanged | 0.160 | 1.634 | 0.000 | 0.000 |
| Windows private edit | 0.168 | 2.236 | 0.064 | 0.078 |
| Windows generic edit | 0.179 | 2.563 | 0.302 | 0.391 |
| Windows layout edit | 0.178 | 2.413 | 0.195 | 0.250 |
| WSL2 cold | 2.015 | 3.601 | 0.000 | 0.466 |
| WSL2 unchanged | 2.142 | 2.426 | 0.000 | 0.000 |
| WSL2 private edit | 2.265 | 2.951 | 0.023 | 0.024 |
| WSL2 generic edit | 2.161 | 3.267 | 0.127 | 0.119 |
| WSL2 layout edit | 2.189 | 3.080 | 0.100 | 0.107 |
| macOS cold | 0.029 | 24.112 | 0.000 | 0.727 |
| macOS unchanged | 0.029 | 4.163 | 0.000 | 0.000 |
| macOS private edit | 0.030 | 6.259 | 0.000 | 0.059 |
| macOS generic edit | 0.031 | 9.641 | 0.061 | 0.185 |
| macOS layout edit | 0.031 | 7.913 | 0.000 | 0.129 |

The generic-edit C times here cover exactly the three affected owners. The
cold rows include ordinary units and compilation can overlap other driver
phases. On WSL2, verifying the retained image identity accounted for 1.974 s
to 2.229 s per semantic check. Clean WSL2 checks took 0.026 s to 0.040 s of
driver wall time. The retained verification outputs include corresponding
fresh check and build times and individual native tool samples.

## Container application

The [container workload](../../docs/containers.md) used two modules with four
fields per record. Each module had two instances of `generic` and one of
`replace`. Eight compiler-generated helpers outside those four generic
definitions also had owner units. All hosts had one external definition per
listed owner, 28 prototypes and 14 foreign consumer pairs. Both the generic
and concrete variants executed with checksum 52. The cold builds compiled
24 objects each and the unchanged builds reused all 24 and the link, with
zero C compile calls.

| Host | C bytes | Owner unit bytes | Check (s) | Cold build (s) | Warm build (s) | Cold C wall / CPU (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | 213,274 | 20,814 | 1.034 | 6.993 | 3.605 | 1.615 / 3.922 |
| WSL2 | 213,841 | 21,192 | 0.226 | 6.002 | 4.824 | 0.201 / 1.120 |
| macOS | 214,156 | 21,402 | 0.220 | 43.132 | 7.600 | 0.001 / 1.429 |

These timings are single observations for work attribution. The compiler
census uses a historical self-build. The focused runs use already qualified
images without rebuilding the compiler.
