# Mixed C++/float game-loop benchmark

See the [current benchmark procedure](../../docs/game-loop.md).

The [Windows](../named-reports/game-loop-windows.json) and [Linux](../named-reports/game-loop-linux.json) reports cover build latency and frame-loop parity.

## Results (2026-11-24)

All correctness checks, C++ zero-recompile checks, and zero-allocation checks
passed on both Windows (`cl`) and WSL2 Linux ext4 (`cc`).

### Incremental build latency (`iteration` profile, `strict` float mode)

The historical report labels the second interval edit-to-launch. Keep that
field separate from the two-module suite's edit-to-process-creation metric.

| Case | Windows median build (max) | Windows reported edit-to-launch | Linux median build (max) | Linux reported edit-to-launch | Incremental reuse counters (private/sig) |
| --- | --- | --- | --- | --- | --- |
| `cold` | `5.9725s` (`6.5902s`) | `6.5403s` | `3.1968s` (`3.2435s`) | `3.5628s` | Cold build |
| `unchanged` | `0.3823s` (`0.4049s`) | `0.9759s` | `0.5222s` (`0.5228s`) | `0.9422s` | `0` C++ recompiles |
| `private` | `1.0677s` (`1.0853s`) | `1.6459s` | `0.9288s` (`0.9297s`) | `1.3372s` | `c_units_reused=54`, `c_units_emitted=1`, `reused_objects=54`, `compiled_objects=1`, `cpp_adapter_objects_reused=6`, `cpp_source_objects_reused=1` |
| `signature` | `3.0633s` (`3.1359s`) | `3.6599s` | `1.4996s` (`1.5879s`) | `1.9388s` | `c_units_reused=53`, `c_units_emitted=2`, `0` C++ recompiles |

### Frame-step runtime parity (`strict` vs `fast` floating-point mode)

| Host / mode | Iteration median | Shipping median | Iteration / shipping ratio | Speedup vs `strict` iteration |
| --- | --- | --- | --- | --- |
| Windows `strict` | `0.370306s` | `0.370436s` | `0.9996` | baseline |
| Windows `fast` | `0.061385s` | `0.064640s` | `0.9496` | ~`6.0x` faster (`0.3703s` -> `0.0614s`) |
| Linux `strict` | `0.374462s` | `0.354271s` | `1.0570` | baseline |
| Linux `fast` | `0.059375s` | `0.073680s` | `0.8058` | ~`6.3x` faster (`0.3745s` -> `0.0594s`) |
