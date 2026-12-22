# Mixed C++/float game-loop benchmark

The [Windows report](reports/game-loop-windows.json) and
[Linux report](reports/game-loop-linux.json) measure multi-module incremental
rebuild latency and `strict` vs `fast` floating-point iteration throughput on a
game-loop workload combining Zeo code, direct C++17 interop, and a prebuilt
native vendor archive.

## Workload architecture

With default parameters (`--modules 48 --entities 48 --frames 20000`, producing
`54` `.zeo` source files), each sample builds and executes a single executable
package with four interacting layers:

- **Math & ECS modules (`math`, `ecs`):** `Vec3` value math with explicit
  `pub inline fn` methods (`length_sq`, `add_scaled`), `BodyProps` interface,
  `RigidBody` component data, generic `Slot<T>`, and explicit
  `pub inline fn step_body<T: BodyProps>`.
- **Subsystem fan-out (`sim0`..`sim47`):** 48 physics/subsystem modules (`960,000`
  total subsystem steps across `20,000` frames) exercising private-body edits
  (`sim0/update.zeo` tuning constant) and public-signature edits
  (`sim0.step_subsystem` parameter + `app/main.zeo` caller update).
- **Direct C++17 interop (`[cpp]`):** `engine::Broadphase` and inline
  `engine::damp_velocity` imported via `cpp import physics from "physics.hpp"`,
  plus a global `operator new` counter asserting `0` C++ heap allocations
  during the frame loop.
- **Prebuilt static library (`[native-assets.*]`):** Platform-specific C11
  archive (`src/native/windows/vendor_math.lib` under `[native-assets.windows-x64]`
  or `src/native/linux/libvendor_math.a` under `[native-assets.linux-x64]`)
  compiled from `vendor_math.c`.

Every build and runtime execution is checked against a Python `f32` oracle for
exit status (`42`), exact step count (`frames * max(modules, entities)`), zero
frame-loop C++ allocations (`allocs == 0`), finite positive velocity energy
within tolerance (`2e-3` for `strict`, `5e-3` for `fast`), zero unexpected
C++ adapter/source recompiles on incremental Zeo edits, and non-zero C-unit
reuse on private edits.

## Results (2026-11-24, `zeo-396`)

All correctness checks, C++ zero-recompile checks, and zero-allocation checks
passed on both Windows (`cl`) and WSL2 Linux ext4 (`cc`).

### Incremental build latency (`iteration` profile, `strict` float mode)

| Case | Windows median build (max) | Windows edit-to-launch | Linux median build (max) | Linux edit-to-launch | Incremental reuse counters (private/sig) |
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

## Reproduce

On Windows (from repository root via `mise run toolchain`):

```powershell
mise run toolchain -- python scripts/benchmarks/run_benchmark.py --game-loop --compiler target/release/zeoc.exe --output build/game-loop-win --notes "local verification"
```

On Linux:

```bash
python3 scripts/benchmarks/run_benchmark.py --game-loop --compiler target/release/zeoc --output /tmp/game-loop-linux --notes "local verification"
```
