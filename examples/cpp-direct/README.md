# Direct C++ Import Example (`pcg-cpp`)

Zeo package demonstrating direct `cpp import` without any
handwritten `extern "C"` shim or `[cpp].sources`, wrapping
[`imneme/pcg-cpp` pinned in the vendor manifest](vendor.json) (`MIT` / `Apache-2.0`).

## What this example demonstrates

- **No C wrapper or `[cpp].sources`:** Zeo parses `src/native/pcg_bridge.hpp`
  with `libclang` and compiles only small generated C++ adapter translation
  units with the host C++ compiler.
- **Selective member blocks:** `DoubleStream.create_default`,
  `DoubleStream.create`, and `DoubleStream.create_labeled` select the
  capacity-only, seeded, and fully specified constructor signatures.
  The seeded signature omits the trailing C++ label argument.
  `Channel.next_u32` and `Channel.bounded` select the zero- and one-argument
  overloads of `PcgChannel::operator()`.
- **Concrete template specializations:** `pcg_bridge::SampleStream<double>`,
  `pcg_bridge::SampleStream<int>`, `pcg_bridge::clamp_unit<double>`, and
  `pcg_bridge::clamp_unit<float>`.
- **`constexpr`, enum, and macro constants:** `EngineKind::Pcg32`,
  `EngineKind::Pcg64`, `kDefaultSeed`, `kDefaultStream`, `kUnitScale`, and the
  `PCG_BRIDGE_API_VERSION` and `PCG_BRIDGE_MAX_CAPACITY` macros. The capacity
  limit comes from `[cpp].defines` in `package.toml`.
- **Public scalar field accessors:** Read-only `const` field (`initial_seed`)
  alongside mutable fields (`stream_id`, `draws`) via generated getters/setters.
- **Value records and string views:** `DoubleStream.stats` returns a
  `SampleStats` snapshot by value. Zeo `Text` passes directly to
  `std::string_view` parameters, and the stream copies the label into its
  own storage. `DoubleStream.label_len` reads the byte length of the
  returned view while the stream is borrowed.
- **Exceptions and captured messages:** `noexcept` methods return values
  directly. Throwing calls use `Result` and distinguish
  `std::invalid_argument`, `std::out_of_range`, `std::bad_alloc`, other
  `std::exception` values, and unknown throws. With `capture what;`,
  `DoubleStream.check_protocol_detailed` exposes a copy of the exception
  message. Read the first `message.len` bytes and check `message.truncated`
  for messages longer than 256 bytes.
- **Deterministic destructor cleanup:** `native.destroy(move raw)` runs C++
  `delete` on scope exit (`defer`). The facade shares atomic live-object
  counters across generated adapter translation units and deletes copy and
  move operations on both owners to keep the counts accurate.

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/cpp-direct:fetch
mise run //examples/cpp-direct:test
mise run //examples/cpp-direct:run
```

The build, check, test, and run tasks fetch the pinned native sources and
`zeo-core` dependency automatically.
From this example directory, use `mise run fetch`, `mise run test`, or
`mise run run`. If you invoke Zeo directly, run the fetch task first.

### Manual commands

Run these commands from this example directory with Zeo on your PATH. On
Windows, use an x64 Developer PowerShell for Visual Studio.

`cpp import` requires `libclang` (`LIBCLANG_PATH`) and a host C++17 compiler:

- **Windows PowerShell (x64 MSVC + LLVM libclang):**
  ```powershell
  $env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  zeo build package.toml --target app --timings
  ```
- **Linux / WSL Ubuntu (x64):**
  ```sh
  export LIBCLANG_PATH=/usr/lib/llvm-14/lib
  zeo fmt --check src
  zeo check package.toml --target app
  zeo test package.toml --target app
  zeo run package.toml --target app
  ```
