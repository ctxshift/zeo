# Mixed C++ and floating-point game-loop benchmark

## Workload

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

Every build and runtime execution is checked against a JavaScript `Math.fround` oracle for
exit status (`42`), exact step count (`frames * max(modules, entities)`), zero
frame-loop C++ allocations (`allocs == 0`), finite positive velocity energy
within tolerance (`2e-3` for `strict`, `5e-3` for `fast`), zero unexpected
C++ adapter/source recompiles on incremental Zeo edits, and non-zero C-unit
reuse on private edits.

## Run

Use a native SDK and discoverable libclang on Windows x64 or Linux x64.
On WSL2 use an ext4 output location for comparison with the Linux baseline.

```sh
mise run bench -- --game-loop --output build/game-loop --notes "Describe load, power, and storage"
```

Build samples use iteration, strict floating point and checks on. Every cold
sample has its own empty Zeo cache. Each unchanged, private and signature
sample starts from an independent priming build. Building the vendor archive,
generating the fixture, priming and writing edits are outside timed build work.
The report has both compiler wall time and an interval from after the edit
through executable completion, stored as `edit_to_launch_seconds`. That latter
field includes execution and must be kept separate from the native compilation
suite's edit-to-process-creation metric.

The runtime arm builds separate iteration and shipping executables for strict
and fast floating point, then alternates profile order within each mode.
Compare internal frame-loop time within each profile and float mode. Process
wall time is reported separately. This generated fixture exercises one
specific ECS and C++/archive boundary.


See the [historical measurements](../evidence/observations/game-loop.md).
