# Proposed 0.1 conformance cases

## Status and method

This is an executable-test blueprint authorized by Q78, not an existing passing test suite. Each case needs a minimal fixture, expected diagnostic or result, and a build/profile/target record when a compiler exists. Document inspection validates only internal consistency. It cannot prove soundness, real cache reuse, ABI correctness, or runtime performance.

Negative cases must fail for the stated semantic reason. Positive counterparts prevent rejecting all programs from masquerading as a correct check. Where a source spelling changes during review, preserve the semantic case and update the fixture.

## Ownership and lifetimes

| ID | Fixture | Expected result |
| --- | --- | --- |
| OWN-01 | Allocate, register errdefer, fail population | Exactly one explicit release on the error path |
| OWN-02 | Same function successfully returns owner | Owner transfers; errdefer does not run |
| OWN-03 | Return owner reserved by unconditional defer | Compile-time rejection naming cleanup and conflicting move |
| OWN-04 | Interior move followed by error with active errdefer on old place | Reject the invalid error path |
| OWN-05 | Construct two resource fields; second allocation fails | Release only the first initialized owner |
| OWN-06 | Overwrite live owner; use `_` on an owning payload | Reject undisposed obligations |
| OWN-07 | Fallible consuming close versus retry-close returning owner | Respect both distinct contracts; returned error owner must be handled |
| OWN-08 | Panic with registered defer | Handler invoked; no cleanup-unwinding guarantee |
| BOR-01 | Return borrow from local stack variable | Reject escaping lifetime |
| BOR-02 | Return selected input borrow with named relationship | Accept when caller supplies a sufficient common lifetime |
| BOR-03 | Mutate/free while a shared borrow is used afterward | Reject conflicting access/invalidation |
| BOR-04 | Reborrow mutably; use parent only after last child use | Accept; reject overlapping conflicting use |
| BOR-05 | Same generic call with different lifetime arguments | Distinct checking contexts, same lifetime-erased specialization where other keys match |
| REG-01 | Two disjoint region allocations used together | Accept without serializing all allocation lifetimes as one exclusive arena borrow |
| REG-02 | Reset/end while region view or owner handle remains in use | Reject; valid after borrows and handles resolve |
| REG-03 | File placed in arena; reset without explicit file cleanup/transfer | Reject lost resource obligation |
| REG-04 | Reserve vacant slot, place file, take and close, end region | Accept with explicit cleanup order |

## Static storage and application lifetime

| ID | Fixture | Expected result |
| --- | --- | --- |
| GLOB-01 | Plain static array and supported shared atomic with comptime initializers | Accept without runtime language constructors or release obligations |
| GLOB-02 | Static initializer reads a file or performs runtime allocation | Reject non-comptime initialization |
| GLOB-03 | Raw mutable-static access in safe code; checked atomic access | Reject raw access; accept supported checked operation; unsafe access still obeys aliasing/concurrency contracts |
| GLOB-04 | Place a resource owner in global storage without a lifecycle contract; initialize/use/release in entry-point scope | Reject unaccounted global obligation; accept explicit application lifetime |

## Generics, interfaces, and comptime

| ID | Fixture | Expected result |
| --- | --- | --- |
| GEN-01 | Ordinary generic uses undeclared operation on `T` | Reject at definition checking, even before instantiation |
| GEN-02 | Constrained generic uses a declared associated type/method | Check abstractly; specialize concrete code |
| GEN-03 | Identical specialization requested from two modules | Equivalent canonical key and coordinated reusable artifact |
| GEN-04 | Same type/value arguments but different selected implementation/configuration | No invalid merging of meanings |
| GEN-05 | Local package owns neither interface nor implementing type | Reject; accept a package-owned wrapper implementation |
| GEN-06 | Overlapping implementations, including within owning package | Reject ambiguity |
| DYN-01 | Borrow concrete value as explicit dynamic interface view | No mandatory allocation; preserve underlying borrow |
| DYN-02 | Interface has constant plus dynamic method and static-only generic method | Form view; permit method; reject constant/generic method access through view |
| DYN-03 | Unknown concrete Self in non-receiver parameter/result | Require static-only method or a separately representable API |
| DYN-04 | Dynamic async operation without specified erased storage contract | Reject; accept explicit fixed handle/storage API with valid lifetimes |
| CT-01 | Generator reflects visible fields and constructs type | Check concrete output and cache relevant dependencies |
| CT-02 | External generator tries to reflect private field | Reject unless defining module exposes an authorized schema/generator |
| CT-03 | Same comptime program on differing target widths/layouts | Target-correct results; do not reuse host-layout answer |
| CT-04 | Comptime loop or allocation exceeds configured limit | Diagnostic with evaluation chain; never cache partial success |
| CT-05 | Untracked filesystem/network/native call during comptime | Reject or require declared host build step |

## Async and foreign completion

| ID | Fixture | Expected result |
| --- | --- | --- |
| ASY-01 | Scoped body errors after child begins borrowing buffer | Request cancellation and complete child before helper returns |
| ASY-02 | Child returns owned success during cancellation | Return/explicitly consume that success; never silently drop it |
| ASY-03 | Foreign operation ignores cancellation and still uses buffer | No early reclamation; helper remains pending |
| ASY-04 | Move started/suspended frame | Reject; moving unstarted task permitted when captures permit |
| ASY-05 | Async cleanup in ordinary defer | Reject; explicit awaited shutdown with shield accepted |
| ASY-06 | Body change violates declared cross-thread guarantee | Reject changed implementation, even if frame size is unchanged |
| ASY-07 | No declared guarantee; derived permission changes | Recheck dependent executor/caller; reject incompatible uses |
| ASY-08 | Spawn failure after accepting owning task | Return task/owners or fulfill explicit cleanup contract; no loss |
| ASY-09 | Leak task handle while its frame/borrowed storage is reclaimed | Reject; leak does not erase completion obligation |
| ASY-10 | Cancellation requested before first poll of owner-capturing task | Preserve captures through explicit recovery or execution/cleanup; no implicit destruction |
| FFI-01 | C-layout record and scalar mappings in each supported ABI | Compare sizes, alignment, offsets, calling convention, and round trips |
| FFI-02 | C retains borrowed pointer beyond wrapper return without contract | Safe wrapper rejected/unsound fixture identified; explicit retained-lifetime API required |
| FFI-03 | C++ wrapper translates exception to status/error | No foreign exception crosses native frames |
| FFI-04 | MMIO/unaligned packed access | Respect explicit width/order/alignment contracts; no ordinary invalid reference |

## Numeric cases in every build profile

Implicit panic expectations below assume the default `runtime-checks = true`.
With checks explicitly disabled, valid operands must retain the same results;
invalid implicit operations have undefined behavior and must not be executed
as result-based conformance tests. Explicit numeric alternatives retain their
failure behavior in both modes. Check CLI precedence, emitted-C guard omission,
and native cache invalidation when the setting changes (ADR-0035).

Use runtime inputs as well as constants so constant evaluation does not hide C-lowering defects. Undefined C shifts/divisions must never execute before the language check.

| ID | Input | Expected result |
| --- | --- | --- |
| NUM-01 | `i8` addition `127 + 1`; negation of `-128` | Panic; explicit wrapping/saturation/result alternatives follow their contracts |
| NUM-02 | `-7 / 3`; `-7 % 3` | `-2`; `-1` |
| NUM-03 | `i8(-128) / -1`; `i8(-128) % -1` | Panic for division; zero remainder (notation denotes typed test inputs, not cast syntax) |
| NUM-04 | Any integer divide/remainder by zero | Panic |
| NUM-05 | `i8(-2) << 1`; `i8(64) << 1`; `u8(128) << 1` | `-4`; panic; panic |
| NUM-06 | Explicit wrapping left shift of `u8(128)` by one | Zero |
| NUM-07 | `i8(-3) >> 1`; `u8(253) >> 1` | `-2`; `126` |
| NUM-08 | Negative shift count or count equal to width, including wrapping API | Panic |
| NUM-09 | Operations on i1/u1, non-native i7/u24, and i128/u128 | Logical-width results/checks independent of C storage width |
| NUM-10 | Narrow integer cast of out-of-range value | Typed error; asserted variant panics; truncation only explicitly requested |
| NUM-11 | Floating halfway rounding, smallest subnormal, signed zero | Nearest/ties-even, gradual underflow, preserved specified zero sign |
| NUM-12 | Finite nonzero float divided by zero; zero divided by zero | Signed infinity; NaN |
| NUM-13 | Floating overflow versus integer overflow | Floating infinity under specified rounding; integer panic |
| NUM-14 | Exact conversion of NaN/inexact finite value | Error; no reliance on NaN payload propagation |
| NUM-15 | Rounded float-to-int of NaN/infinity/out-of-range result | Error before an invalid C conversion |
| NUM-16 | Expression where reassociation/FMA changes answer | Ordinary operations retain prescribed behavior; explicit FMA may differ |
| NUM-17 | Contextually typed `const ratio: f32 = 0.1;` | Accept, rounding the exact decimal once with nearest/ties-even |
| NUM-18 | Initialize f32 from an already-typed f64 variable without conversion | Reject; require an explicit exact or rounded conversion |
| NUM-19 | Initialize f32 from finite literal `1e100` | Compile-time rejection rather than implicit infinity |
| NUM-20 | Explicit exact conversion of untyped decimal `0.1` to f32 | Error using the original exact value; do not round before checking exactness |

## Cache, build, and target cases

| ID | Change/action | Expected evidence |
| --- | --- | --- |
| INC-01 | Restart compiler after successful unchanged build | Persistent reuse, not dependence on daemon memory |
| INC-02 | Edit private ordinary body | Rebuild its affected C unit; preserve unobserving caller objects |
| INC-03 | Recheck yields unchanged lowered/generated result | No unnecessary downstream code/object regeneration |
| INC-04 | Edit public layout or caller-sized async frame | Correct allocating/layout-dependent invalidation |
| INC-05 | Change selected generic impl, default, or comptime data | No stale specialization or generated result |
| INC-06 | Rename/add/remove source or generated output | Correct membership/symbol/debug changes; no stale output retained |
| INC-07 | Edit same logical package | Stable logical type identities; changed content fingerprints |
| INC-08 | Change transitive header/compiler/linker/SDK input | Correct object/link separation and invalidation |
| BLD-01 | Cacheable step reads undeclared input or host lacks enforcement | Fail controlled mode, not a false cache-validity claim |
| BLD-02 | Explicit non-cacheable tool emits identical bytes twice | Step reruns; downstream content-based reuse possible |
| BLD-03 | Locked build missing dependency | Explicit fetch requirement; no hidden resolution update |
| BLD-04 | Concurrent equivalent specialization or failed generation | One committed valid artifact; no partial output publication |
| TGT-01 | Select unsupported atomic width or mandatory runtime facility | Diagnostic; no silent global lock/heap/OS insertion |
| TGT-02 | Strict floating behavior without matching hardware | Correct explicitly reported software support, or unsupported diagnostic |
| TGT-03 | C output compiles but has never run on device | Report only demonstrated evidence tier |

## Compiler diagnostics

These cases implement the additional diagnostics requirement of 2026-09-15. Add each case alongside its corresponding language feature; the bootstrap slice covers syntax, names and basic types first.

| ID | Rejected program or action | Expected evidence |
| --- | --- | --- |
| DIAG-01 | Syntax error, unresolved name, or type mismatch | Plain-language cause, exact primary range, actual/expected information and related declaration where relevant; corrected counterpart accepted |
| DIAG-02 | Use after move or conflicting borrow | Label invalid use, earlier move/borrow and relevant later use; explain the violated ownership relationship |
| DIAG-03 | Generic constraint failure or nested comptime failure | Identify failed requirement/operation and bounded invocation-to-definition provenance in user source |
| DIAG-04 | Apply an automatically applicable edit suggestion | Correct ranges, repaired fixture recompiles, and no introduced unsafe operation or silently weakened safety policy; uncertain intent produces tentative advice |
| DIAG-05 | Several independent errors plus dependent invalid expressions | Deterministic independent diagnostics, bounded recovery and suppressed misleading cascades |
| DIAG-06 | UTF-8, tabs, CRLF, multiline and EOF errors; then source edits with cache reuse | Correct current source ranges and snippets; no stale provenance after restart or reuse |
| DIAG-07 | C toolchain failure or internal compiler failure | Honest failure category and tool details; mapped user source when available, original backend context retained, no invented blame |

## Performance gate

Measure the accepted corpus on the recorded workstation with phase timings, artifact counts, specialization counts, output size, and per-workload runtime. Freeze fixtures and statistical treatment before judging results. Include equivalent concrete/static-interface and manual-table/dynamic-interface baselines. No passing result is recorded until those measurements exist; a correct conformance result alone does not satisfy the iteration-time target.
